import AppKit
import ScreenCaptureKit

/// One authenticated session. ScreenCaptureKit delivers on the main queue and
/// VideoToolbox compresses asynchronously. Only two frames may be in flight.
@MainActor
final class HostCapture: NSObject, SCStreamOutput, SCStreamDelegate {
    var onFailure: ((Error) -> Void)?
    private let server: HostServer
    private let input = HostInput()
    private let displayID = CGMainDisplayID()
    private var stream: SCStream?
    private var encoder: HostEncoder?
    private var sourceWidth = 0
    private var sourceHeight = 0
    private var requested: HostOptions
    private var applied: HostOptions?
    private var pointerLocked = false
    private var cursorInVideo = true
    private var wantsCursor: Bool {
        requested.showsCursor(inputAllowed: CGPreflightPostEventAccess(), pointerLocked: pointerLocked)
    }
    private var updating = false
    private var active = false
    private var heartbeat: Task<Void, Never>?

    private var latest: CVPixelBuffer?
    private var dirty = false
    private var forceKeyframe = true
    private var sentHello = false
    private var inFlight = 0
    private var timestamp: UInt64 = 0
    private var lastPong = DispatchTime.now().uptimeNanoseconds / 1_000_000
    private var rtt: UInt64 = 0
    private var bytesSent = 0
    private var framesSent = 0
    private var bitrate: Int
    private var congested = false
    private var cleanSeconds = 0

    init(server: HostServer, options: HostOptions) {
        self.server = server
        requested = options
        bitrate = options.bitrate
    }

    func start() {
        active = true
        Task {
            guard active else { return }
            do {
                let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
                guard active else { return }
                guard let display = content.displays.first(where: { $0.displayID == displayID }) else {
                    throw HostError("未找到主显示器")
                }
                let mode = CGDisplayCopyDisplayMode(displayID)
                sourceWidth = mode?.pixelWidth ?? display.width
                sourceHeight = mode?.pixelHeight ?? display.height
                let filter = SCContentFilter(display: display, excludingWindows: [])
                let stream = SCStream(filter: filter, configuration: try configure(), delegate: self)
                self.stream = stream
                try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: .main)
                updating = true
                try await stream.startCapture()
                guard active else {
                    try? await stream.stopCapture()
                    return
                }
                updating = false
                updateIfNeeded()
            } catch {
                if active { onFailure?(error) }
            }
        }
        heartbeat = Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(1)) } catch { return }
                guard let self, self.active else { return }
                self.tick()
            }
        }
    }

    func stop() {
        active = false
        heartbeat?.cancel()
        heartbeat = nil
        input.releaseAll()
        if let stream {
            try? stream.removeStreamOutput(self, type: .screen)
            stream.stopCapture { _ in }
        }
        stream = nil
        latest = nil
        encoder = nil
    }

    private func configure() throws -> SCStreamConfiguration {
        let size = requested.size(width: sourceWidth, height: sourceHeight)
        let config = SCStreamConfiguration()
        config.width = size.width
        config.height = size.height
        config.minimumFrameInterval = CMTime(value: 1, timescale: Int32(requested.fps))
        config.queueDepth = 5
        config.showsCursor = wantsCursor
        config.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        config.capturesAudio = false
        cursorInVideo = config.showsCursor
        // A pointer lock or permission change only affects screen capture.
        // Keep the encoder and input session running across these transitions.
        guard requested != applied else { return config }
        bitrate = requested.bitrate
        do {
            encoder = try HostEncoder(width: size.width, height: size.height, fps: requested.fps,
                                      bitrate: bitrate, hevc: requested.hevc)
        } catch where requested.hevc {
            requested.hevc = false
            return try configure()
        }
        if let latest, CVPixelBufferGetWidth(latest) != size.width || CVPixelBufferGetHeight(latest) != size.height {
            self.latest = nil
        }
        applied = requested
        inFlight = 0
        sentHello = false
        forceKeyframe = true
        return config
    }

    private func updateIfNeeded() {
        guard active, !updating, let stream, requested != applied || wantsCursor != cursorInVideo else { return }
        updating = true
        Task {
            guard active else { return }
            do {
                let previousCursor = cursorInVideo
                try await stream.updateConfiguration(configure())
                guard active else { return }
                if sentHello, previousCursor != cursorInVideo {
                    server.sendJSON(["type": "cursor_state", "cursor_in_video": cursorInVideo])
                }
                updating = false
                submit()
                updateIfNeeded()
            } catch {
                if active { onFailure?(error) }
            }
        }
    }

    func handleInput(_ data: Data) {
        guard active, sentHello, CGDisplayIsActive(displayID) != 0 else { return }
        let area = CGDisplayBounds(displayID)
        guard let packet = HostInputPacket(data, area: area) else { return }
        if requested.windowsController, let locked = packet.relativePointer, locked != pointerLocked {
            pointerLocked = locked
            updateIfNeeded()
        }
        input.receive(packet, area: area, windowsController: requested.windowsController)
    }

    func handle(_ command: HostCommand) {
        guard active else { return }
        switch command.type {
        case "fallback_h264" where requested.hevc:
            requested.hevc = false
            updateIfNeeded()
        case "request_keyframe", "fallback_h264":
            forceKeyframe = true
            submit()
        case "config":
            if let locked = command.pointer_locked { pointerLocked = locked }
            requested.update(command)
            updateIfNeeded()
        case "pong":
            let now = DispatchTime.now().uptimeNanoseconds / 1_000_000
            if let sent = command.ts_ms, sent <= now, now - sent < 15_000 {
                lastPong = now
                rtt = now - sent
            }
        case "client_stats":
            if (command.decode_queue ?? 0) >= (requested.highBandwidth ? 4 : 2) { congested = true }
        case "set_privacy_screen":
            server.sendJSON(["type": "privacy_screen_state", "active": false,
                             "reason": "error", "message": "macOS 主机不支持隐私屏"])
        default: break
        }
    }

    private func tick() {
        let now = DispatchTime.now().uptimeNanoseconds / 1_000_000
        guard now - lastPong < 15_000 else {
            return server.disconnect()
        }
        server.sendJSON(["type": "ping", "ts_ms": now])
        // Accessibility access can be granted or revoked during a session.
        if requested.windowsController && !requested.viewOnly { updateIfNeeded() }
        guard let encoder, let applied else { return }
        server.sendJSON([
            "type": "telemetry", "target_kbps": bitrate, "actual_kbps": bytesSent * 8 / 1000,
            "rtt_ms": rtt, "codec": encoder.family, "encoder": "VideoToolbox", "fps": framesSent
        ])
        if applied.automatic {
            let previous = bitrate
            if congested {
                cleanSeconds = 0
                bitrate = applied.nextBitrate(bitrate, congested: true)
            } else if framesSent > 0 {
                cleanSeconds += 1
                if cleanSeconds >= 2 {
                    cleanSeconds = 0
                    bitrate = applied.nextBitrate(bitrate, congested: false)
                }
            }
            if bitrate != previous { encoder.setBitrate(bitrate) }
        }
        bytesSent = 0
        framesSent = 0
        congested = false
    }

    nonisolated func stream(_ stream: SCStream, didStopWithError error: Error) {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.active else { return }
            self.onFailure?(error)
        }
    }

    nonisolated func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer,
                            of type: SCStreamOutputType) {
        // The queue is fixed in addStreamOutput(_:type:sampleHandlerQueue:).
        MainActor.assumeIsolated {
            guard active, type == .screen, let encoder, sample.isValid,
                  let info = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
                  let status = info.first?[.status] as? Int, status == SCFrameStatus.complete.rawValue,
                  let image = sample.imageBuffer, CVPixelBufferGetWidth(image) == encoder.width,
                  CVPixelBufferGetHeight(image) == encoder.height else { return }
            latest = image
            dirty = true
            if inFlight >= 2 { congested = true }
            submit()
        }
    }

    private func submit() {
        guard active, let encoder, let latest, inFlight < 2, dirty || forceKeyframe else { return }
        inFlight += 1
        dirty = false
        let force = forceKeyframe
        forceKeyframe = false
        timestamp = max(timestamp + 1, DispatchTime.now().uptimeNanoseconds / 1_000)
        encoder.encode(latest, timestamp: timestamp, force: force) { [weak self, weak encoder] result in
            DispatchQueue.main.async { [weak self, weak encoder] in
                guard let self, self.active, let encoder, self.encoder === encoder else { return }
                switch result {
                case .failure where encoder.hevc:
                    self.requested.hevc = false
                    self.updateIfNeeded()
                case .failure(let error): self.onFailure?(error)
                case .success(let frame): self.send(frame, encoder: encoder)
                }
            }
        }
    }

    private func send(_ frame: HostEncodedFrame, encoder: HostEncoder) {
        if !sentHello, let codec = frame.codec, let applied {
            server.sendJSON([
                "type": "hello", "platform": "macos", "clipboard_enabled": server.clipboardAllowed,
                "cursor_in_video": cursorInVideo, "supports_text_input": !requested.viewOnly,
                "width": encoder.width, "height": encoder.height,
                "src_width": sourceWidth, "src_height": sourceHeight, "fps": applied.fps,
                "bitrate_kbps": bitrate, "encoder": "VideoToolbox", "codec": codec,
                "codec_family": encoder.family, "supports_terminal": false, "supports_privacy_screen": false
            ])
            sentHello = true
        }
        bytesSent += frame.packet.count
        framesSent += 1
        server.sendVideo(frame.packet) { [weak self, weak encoder] in
            guard let self, self.active, let encoder, self.encoder === encoder else { return }
            self.inFlight -= 1
            self.submit()
        }
    }
}
