import Foundation
import ImageIO
import VideoToolbox

/// One authenticated viewer. Copy ReplayKit pixels synchronously and keep at
/// most one frame in the encoder / socket, even when the link backs up.
@MainActor
final class BroadcastVideo {
    private struct Format: Equatable {
        let sourceWidth, sourceHeight: Int
        let width, height, fps, bitrate: Int
        let orientation: CGImagePropertyOrientation

        init(_ image: CVPixelBuffer, orientation: CGImagePropertyOrientation, options: HostOptions) {
            sourceWidth = CVPixelBufferGetWidth(image)
            sourceHeight = CVPixelBufferGetHeight(image)
            self.orientation = orientation
            // The viewer's presets describe landscape bounds. Keep those bounds
            // relative to the long edge, including on portrait phones.
            var bounds = options
            let capped = options.width > 0 && options.height > 0
            let long = capped ? min(1920, max(options.width, options.height)) : 1920
            let short = capped ? min(1080, min(options.width, options.height)) : 1080
            (bounds.width, bounds.height) = sourceWidth > sourceHeight ? (long, short) : (short, long)
            (width, height) = bounds.size(width: sourceWidth, height: sourceHeight)
            fps = min(30, options.fps)
            bitrate = min(8_000, options.bitrate)
        }
    }

    var onFailure: ((Error) -> Void)?
    private weak var server: HostServer?
    private var options = HostOptions(["width": "1280", "height": "720"], forceViewOnly: true)
    private var stopped = false
    private var latest: (image: CVPixelBuffer, format: Format, timestamp: UInt64)?
    private var poolSize = CGSize.zero
    private var format: Format?
    private var encoder: HostEncoder?
    private var pool: CVPixelBufferPool?
    private var transfer: VTPixelTransferSession?
    private var busy = false
    private var forceKeyframe = true
    private var lastTimestamp: UInt64 = 0
    private var heartbeat: Task<Void, Never>?
    private var lastPong = DispatchTime.now().uptimeNanoseconds / 1_000_000
    private var rtt: UInt64 = 0
    private var bitrate = 0
    private var bytesSent = 0
    private var congested = false

    func connect(server: HostServer, options: HostOptions) {
        guard !stopped, self.server == nil, options.viewOnly else { return }
        self.server = server
        self.options = options
        lastPong = DispatchTime.now().uptimeNanoseconds / 1_000_000
        heartbeat = Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(1)) } catch { return }
                guard let self else { return }
                self.tick()
            }
        }
        // A static display may have no further capture callbacks after pairing.
        if let latest {
            push(latest.image, orientation: latest.format.orientation, timestamp: latest.timestamp)
        }
    }

    func stop() {
        stopped = true
        clearFrame()
        heartbeat?.cancel()
        heartbeat = nil
        encoder = nil
        pool = nil
        if let transfer { VTPixelTransferSessionInvalidate(transfer) }
        transfer = nil
    }

    func clearFrame() {
        latest = nil
        format = nil
        requestKeyframe()
    }

    func requestKeyframe() { forceKeyframe = true }

    func handle(_ command: HostCommand) {
        guard heartbeat != nil else { return }
        switch command.type {
        case "request_keyframe", "fallback_h264": requestKeyframe()
        case "config": options.update(command)
        case "client_stats":
            if (command.decode_queue ?? 0) >= 2 { congested = true }
        case "pong":
            let now = DispatchTime.now().uptimeNanoseconds / 1_000_000
            if let sent = command.ts_ms, sent <= now, now - sent < 15_000 {
                lastPong = now
                rtt = now - sent
            }
        default: break
        }
    }

    private func tick() {
        guard let server else { return stop() }
        let now = DispatchTime.now().uptimeNanoseconds / 1_000_000
        guard now - lastPong < 15_000 else { return server.disconnect() }
        server.sendJSON(["type": "ping", "ts_ms": now])
        if !busy, let latest, forceKeyframe || latest.timestamp > lastTimestamp {
            submit(latest.image, next: latest.format, timestamp: latest.timestamp)
        }
        guard let encoder, let format else { return }
        server.sendJSON(["type": "telemetry", "actual_kbps": bytesSent * 8 / 1000, "rtt_ms": rtt])
        if options.automatic && (congested || bytesSent > 0) {
            let next = min(format.bitrate, options.nextBitrate(bitrate, congested: congested))
            if next != bitrate {
                bitrate = next
                encoder.setBitrate(next)
            }
        }
        bytesSent = 0
        congested = false
    }

    func push(_ image: CVPixelBuffer, orientation: CGImagePropertyOrientation, timestamp: UInt64) {
        guard !stopped, timestamp <= Int64.max else { return }
        let next = Format(image, orientation: orientation, options: options)
        // Keep only the newest owned frame. This also preserves a final still
        // change when the previous frame was in flight or rate limited.
        latest = nil
        do {
            let copy = try copyPixels(image, size: CGSize(width: next.width, height: next.height))
            latest = (copy, next, timestamp)
            guard server != nil else { return }
            let interval = UInt64(1_000_000 / next.fps)
            if next == format, !forceKeyframe, timestamp < lastTimestamp + interval { return }
            guard !busy else { congested = true; return }
            submit(copy, next: next, timestamp: timestamp)
        } catch { fail(error) }
    }

    private func submit(_ copy: CVPixelBuffer, next: Format, timestamp: UInt64) {
        let changed = next != format
        do {
            if changed { try configure(next) }
            guard let encoder else { return }
            busy = true
            lastTimestamp = max(lastTimestamp + 1, timestamp)
            let force = forceKeyframe || changed
            forceKeyframe = false
            encoder.encode(copy, timestamp: lastTimestamp, force: force) { [weak self] result in
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.heartbeat != nil else { return }
                    // A pause invalidates even a frame already in the encoder.
                    guard self.format != nil else { self.busy = false; return }
                    switch result {
                    case .failure(let error): self.fail(error)
                    case .success(let frame): self.send(frame, announce: changed)
                    }
                }
            }
        } catch { fail(error) }
    }

    private func fail(_ error: Error) {
        stop()
        onFailure?(error)
    }

    private func configure(_ next: Format) throws {
        bitrate = next.bitrate
        if encoder?.width != next.width || encoder?.height != next.height || format?.fps != next.fps {
            // Release the previous hardware session before opening its replacement.
            encoder = nil
            encoder = try HostEncoder(width: next.width, height: next.height, fps: next.fps,
                                      bitrate: bitrate, hevc: false)
        } else {
            encoder?.setBitrate(bitrate)
        }
        format = next
    }

    private func copyPixels(_ image: CVPixelBuffer, size: CGSize) throws -> CVPixelBuffer {
        if poolSize != size {
            pool = nil
            let attributes: [CFString: Any] = [
                kCVPixelBufferWidthKey: Int(size.width), kCVPixelBufferHeightKey: Int(size.height),
                kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                kCVPixelBufferIOSurfacePropertiesKey: [:]
            ]
            guard CVPixelBufferPoolCreate(nil, nil, attributes as CFDictionary, &pool) == kCVReturnSuccess else {
                throw HostError("无法创建屏幕共享视频缓冲区")
            }
            poolSize = size
        }
        if transfer == nil { VTPixelTransferSessionCreate(allocator: nil, pixelTransferSessionOut: &transfer) }
        var buffer: CVPixelBuffer?
        guard let transfer, let pool,
              CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer) == kCVReturnSuccess, let buffer,
              VTPixelTransferSessionTransferImage(transfer, from: image, to: buffer) == noErr else {
            throw HostError("无法转换屏幕共享画面")
        }
        return buffer
    }

    private func send(_ frame: HostEncodedFrame, announce: Bool) {
        guard let server else { return stop() }
        if announce {
            guard let format, let codec = frame.codec else { return fail(HostError("没有收到屏幕共享关键帧")) }
            // EXIF describes how to display the unrotated video. Avoid another
            // full-size rotation buffer in the upload extension.
            server.sendJSON([
                "type": "hello", "platform": "ios", "view_only": true, "orientation": format.orientation.rawValue,
                "src_width": format.sourceWidth, "src_height": format.sourceHeight,
                "width": format.width, "height": format.height, "fps": format.fps,
                "bitrate_kbps": bitrate, "encoder": "VideoToolbox", "codec": codec, "codec_family": "H.264",
                "clipboard_enabled": false, "supports_text_input": false, "supports_terminal": false,
                "supports_privacy_screen": false
            ])
        }
        bytesSent += frame.packet.count
        server.sendVideo(frame.packet) { [weak self] in self?.busy = false }
    }
}
