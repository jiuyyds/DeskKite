import AVFoundation
import SwiftUI

@MainActor
final class ViewerSession: ObservableObject {
    let endpoint: ViewerEndpoint?
    let layer = AVSampleBufferDisplayLayer()
    let clipboard: ViewerClipboard
    @Published private(set) var failure: String?
    @Published private(set) var connected = false
    @Published private(set) var videoSize = CGSize.zero
    @Published private(set) var sourceSize = CGSize.zero
    @Published private(set) var privacy = false
    @Published private(set) var features = ViewerFeatures([:])
    @Published private(set) var fps = 0
    @Published private(set) var kbps = 0
    @Published private(set) var rtt = 0
    @Published private(set) var codec = ""
    @Published private(set) var encoder = ""
    @Published var notice: String?
    @Published var snapshot: ViewerSnapshot?
    @Published private(set) var captureID: UUID?
    private var decodingSnapshot = false
    @Published var config: ViewerConfig {
        didSet { socket?.send(config.message) }
    }

    private var socket: ViewerSocket?
    private var timer: Task<Void, Never>?
    private var video = ViewerVideo(hevc: false)
    private var awaitingKeyframe = true
    private var fallbackSent = false
    private var lastKeyRequest = 0.0
    private var frames = 0
    private var congestion = 0
    private var keyboard = ViewerKeyboard()
    private var buttons = Set<UInt8>()
    private var position = CGPoint.zero
    private var lastMove = 0.0

    init(url: URL, clipboard: ViewerClipboard? = nil) {
        self.clipboard = clipboard ?? ViewerClipboard()
        endpoint = ViewerEndpoint(url)
        config = ViewerConfig(url)
        layer.videoGravity = .resizeAspect
        layer.backgroundColor = CGColor(gray: 0, alpha: 1)
    }

    func connect() {
        guard socket == nil else { return }
        guard let endpoint else { failure = "串流地址无效，请重新连接"; return }
        failure = nil
        config = ViewerConfig(endpoint.url(.stream))
        let channel = ViewerSocket(endpoint, .stream)
        socket = channel
        channel.open { [weak self] message in
            switch message {
            case .string(let text): self?.control(text)
            case .data(let data): self?.frame(data)
            @unknown default: break
            }
        } disconnected: { [weak self] in
            self?.stop("与远端的连接已断开")
        }
        timer = Task { [weak self] in
            var ticks = 0
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(1)) } catch { return }
                ticks += 1
                guard let self else { return }
                if self.videoSize == .zero, ticks >= 20 {
                    self.stop("未能收到画面，请确认远端已授权屏幕录制并允许连接")
                    return
                }
                guard self.connected else { continue }
                self.fps = self.frames
                self.frames = 0
                channel.send(["type": "client_stats", "decode_queue": self.congestion, "recv_fps": self.fps])
                self.congestion = 0
                if self.layer.sampleBufferRenderer.status == .failed {
                    self.recover(decodeError: true)
                } else if self.awaitingKeyframe {
                    self.requestKeyframe()
                }
            }
        }
    }

    func stop(_ reason: String? = nil) {
        timer?.cancel()
        timer = nil
        releaseInput()
        clipboard.endSession()
        socket?.close()
        socket = nil
        layer.sampleBufferRenderer.flush(removingDisplayedImage: true)
        video = ViewerVideo(hevc: false)
        awaitingKeyframe = true
        fallbackSent = false
        lastKeyRequest = 0
        congestion = 0
        notice = nil
        snapshot = nil
        captureID = nil
        decodingSnapshot = false
        connected = false
        privacy = false
        videoSize = .zero
        sourceSize = .zero
        frames = 0
        fps = 0
        kbps = 0
        rtt = 0
        encoder = ""
        codec = ""
        failure = reason
    }

    private func control(_ text: String) {
        guard text.utf8.count <= 65536,
              let info = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any] else { return }
        switch info["type"] as? String {
        case "hello":
            features = ViewerFeatures(info)
            let family = info["codec_family"] as? String
            let name = info["codec"] as? String ?? ""
            let hevc = family == "HEVC" || name.hasPrefix("hev1") || name.hasPrefix("hvc1")
            if hevc != video.hevc {
                layer.sampleBufferRenderer.flush()
                video = ViewerVideo(hevc: hevc)
                awaitingKeyframe = true
            }
            codec = hevc ? "HEVC" : "H.264"
            encoder = info["encoder"] as? String ?? ""
            if let w = info["src_width"] as? Int, let h = info["src_height"] as? Int,
               (1...65535).contains(w), (1...65535).contains(h) {
                sourceSize = CGSize(width: w, height: h)
            }
            if let enabled = info["clipboard_enabled"] as? Bool {
                clipboard.updateHostPermission(enabled)
            }
            #if os(macOS)
            // Encoder changes may send hello again. Open only once per stream.
            if !connected, let endpoint { clipboard.open(endpoint) }
            #endif
            connected = true
        case "clipboard_state":
            if connected, let enabled = info["enabled"] as? Bool {
                clipboard.updateHostPermission(enabled)
            }
        case "ping":
            if let ts = info["ts_ms"] as? UInt64 { socket?.send(["type": "pong", "ts_ms": ts]) }
        case "telemetry":
            kbps = info["actual_kbps"] as? Int ?? kbps
            rtt = info["rtt_ms"] as? Int ?? rtt
            encoder = info["encoder"] as? String ?? encoder
        case "privacy_screen_state":
            privacy = info["active"] as? Bool == true
            notice = info["reason"] as? String == "error" ? "远端无法启用隐私屏" : (privacy ? "隐私屏已开启" : "隐私屏已关闭")
        case "error":
            stop("远端无法提供画面，请检查配对状态、控制权限和编码设置")
        default: break
        }
    }

    private func frame(_ bytes: Data) {
        guard connected, bytes.count > 14, bytes.first == 1 else { return }
        let isKey = bytes[bytes.startIndex + 1] & 1 == 1
        guard isKey || !awaitingKeyframe else { requestKeyframe(); return }
        let renderer = layer.sampleBufferRenderer
        if renderer.status == .failed || renderer.requiresFlushToResumeDecoding {
            recover(decodeError: true)
            return
        }
        if !renderer.isReadyForMoreMediaData {
            congestion += 1
            if congestion > 8 { recover(decodeError: false); return }
        }
        do {
            let sample = try video.sample(bytes)
            renderer.enqueue(sample)
            if isKey, let id = captureID, !decodingSnapshot {
                decodingSnapshot = true
                Task { [weak self] in
                    let frame = await ViewerSnapshot.decode(sample)
                    guard let self, self.captureID == id else { return }
                    self.captureID = nil
                    self.decodingSnapshot = false
                    self.snapshot = frame
                    self.notice = frame == nil ? "无法读取画面，请重试" : nil
                }
            }
            frames += 1
            awaitingKeyframe = false
            if videoSize != video.size { videoSize = video.size }
        } catch {
            recover(decodeError: isKey)
        }
    }

    func recover(decodeError: Bool) {
        guard connected else { return }
        layer.sampleBufferRenderer.flush()
        awaitingKeyframe = true
        if decodeError && video.hevc && !fallbackSent {
            fallbackSent = true
            socket?.send(["type": "fallback_h264"])
            notice = "当前画面无法解码，正在切换到 H.264"
        } else {
            requestKeyframe()
        }
    }

    func requestKeyframe() {
        let now = CACurrentMediaTime()
        guard now - lastKeyRequest >= 0.5 else { return }
        lastKeyRequest = now
        socket?.send(["type": "request_keyframe"])
    }

    func captureText() {
        guard connected, captureID == nil else { return }
        releaseInput()
        if #available(macOS 14.4, iOS 17.4, *),
           let pixels = layer.sampleBufferRenderer.displayedPixelBuffer(),
           let frame = ViewerSnapshot.capture(pixels) {
            snapshot = frame
            return
        }
        let id = UUID()
        captureID = id
        notice = "正在读取远端画面…"
        socket?.send(["type": "request_keyframe"])
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(5))
            guard let self, self.captureID == id else { return }
            self.captureID = nil
            self.decodingSnapshot = false
            self.notice = "未收到画面，请重试"
        }
    }

    func togglePrivacy() {
        socket?.send(["type": "set_privacy_screen", "enabled": !privacy])
    }

    func key(_ key: ViewerKey, down: Bool) {
        guard connected else { return }
        sendKeys(keyboard.key(key, down: down))
    }

    private func sendKeys(_ packets: [Data]) {
        for packet in packets { socket?.send(packet) }
    }

    #if os(macOS)
    func isDown(_ key: ViewerKey) -> Bool { keyboard.isDown(key) }

    func commandChanged(_ vk: UInt16, active: Bool) {
        guard connected else { return }
        sendKeys(keyboard.command(vk, active: active, windows: features.windowsShortcuts))
    }

    func macDown(_ key: ViewerKey, flags: NSEvent.ModifierFlags, equivalent: Bool) {
        guard connected else { return }
        sendKeys(keyboard.macDown(key, flags: flags, equivalent: equivalent, windows: features.windowsShortcuts))
    }
    #endif

    func chord(_ values: [UInt16]) {
        guard connected else { return }
        sendKeys(keyboard.chord(values))
    }

    func typeASCII(_ text: String) {
        guard text.count <= 256 else { notice = "长文本请通过剪贴板发送"; return }
        let codes = text.compactMap(ViewerKey.ascii)
        guard codes.count == text.count else { notice = "非英文文字请通过剪贴板发送"; return }
        for code in codes { chord(code.shift ? [0xa0, code.vk] : [code.vk]) }
    }

    func move(_ point: CGPoint) {
        guard connected else { return }
        position = point
        let now = CACurrentMediaTime()
        guard now - lastMove >= 0.008 else { return }
        lastMove = now
        socket?.send(ViewerInput.move(to: point))
    }

    func button(_ button: UInt8, down: Bool, at point: CGPoint) {
        guard connected else { return }
        if down { buttons.insert(button) }
        else if buttons.remove(button) == nil { return }
        #if os(macOS)
        if down { sendKeys(keyboard.forwardCommands()) }
        #endif
        position = point
        socket?.send(ViewerInput.button(button, down: down, at: point))
    }

    func scroll(x: Int, y: Int) {
        guard connected, x != 0 || y != 0 else { return }
        #if os(macOS)
        sendKeys(keyboard.forwardCommands())
        #endif
        socket?.send(ViewerInput.wheel(x: x, y: y))
    }

    func releaseInput() {
        sendKeys(keyboard.releaseAll())
        for button in buttons { socket?.send(ViewerInput.button(button, down: false, at: position)) }
        buttons.removeAll()
    }
}
