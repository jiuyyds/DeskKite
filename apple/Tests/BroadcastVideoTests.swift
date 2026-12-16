import ImageIO
import VideoToolbox

/// Exercise the broadcast encoder through the real WebSocket and Annex B decoder.
@main
struct BroadcastVideoTests {
    @MainActor static func main() async throws {
        let server = try HostServer(address: "127.0.0.1", secret: "test", hostname: "iPad")
        try await server.start()
        defer { server.stop() }
        let url = URL(string: "ws://127.0.0.1:\(server.streamPort)/stream?secret=test&codecs=hevc&view_only=1")!
        let socket = ViewerSocket(ViewerEndpoint(url)!, .stream)!
        defer { socket.close() }
        let video = BroadcastVideo()
        var connected = false
        var failure: Error?
        video.onFailure = { failure = $0 }
        var buffer: CVPixelBuffer?
        let result = CVPixelBufferCreate(nil, 720, 1280, kCVPixelFormatType_32BGRA, nil, &buffer)
        guard result == noErr, let image = buffer else { preconditionFailure() }
        // The screen can be static when the user enters the six-digit code.
        video.push(image, orientation: .left, timestamp: 50_000)
        video.clearFrame()
        video.push(image, orientation: .up, timestamp: 100_000)
        server.onConnect = { [weak server] _, options in
            guard let server else { return }
            video.connect(server: server, options: options)
            connected = true
        }

        var headers = [[String: Any]]()
        var frames = [Data]()
        socket.open { message in
            switch message {
            case .string(let text):
                let json = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any]
                if let json, json["type"] as? String == "hello" { headers.append(json) }
            case .data(let frame):
                precondition(!headers.isEmpty, "hello must precede the first frame")
                frames.append(frame)
            @unknown default: break
            }
        } disconnected: {}

        func wait(_ ready: () -> Bool) async throws {
            for _ in 0..<200 where !ready() {
                if let failure { throw failure }
                try await Task.sleep(for: .milliseconds(20))
            }
            precondition(ready(), "Timed out waiting for broadcast")
        }
        var decoder = ViewerVideo(hevc: false)
        try await wait { connected && frames.count == 1 }
        let hello = headers[0]
        precondition(hello["platform"] as? String == "ios" && hello["orientation"] as? Int == 1)
        precondition(hello["view_only"] as? Bool == true && hello["codec_family"] as? String == "H.264")
        for flag in ["clipboard_enabled", "supports_terminal", "supports_privacy_screen", "supports_text_input"] {
            precondition(hello[flag] as? Bool == false)
        }
        _ = try decoder.sample(frames[0])
        precondition(decoder.size == CGSize(width: 720, height: 1280))

        // Some devices rotate only the metadata while continuing to deliver portrait buffers.
        video.push(image, orientation: .right, timestamp: 200_000)
        try await wait { frames.count == 2 }
        precondition(headers.last?["orientation"] as? Int == 6 && frames[1][1] & 1 == 1)
        _ = try decoder.sample(frames[1])

        let config = #"{"type":"config","max_width":640,"max_height":360,"fps":20,"bitrate_kbps":1200}"#
        video.handle(try JSONDecoder().decode(HostCommand.self, from: Data(config.utf8)))
        video.push(image, orientation: .right, timestamp: 300_000)
        try await wait { frames.count == 3 }
        precondition(headers.last?["fps"] as? Int == 20 && headers.last?["bitrate_kbps"] as? Int == 1200)
        _ = try decoder.sample(frames[2])
        precondition(decoder.size == CGSize(width: 360, height: 640))

        video.push(image, orientation: .right, timestamp: 300_001)
        let refresh = #"{"type":"request_keyframe"}"#
        video.handle(try JSONDecoder().decode(HostCommand.self, from: Data(refresh.utf8)))
        video.push(image, orientation: .right, timestamp: 400_000)
        try await wait { frames.count == 4 }
        let sample = try decoder.sample(frames[3])
        precondition(frames[3][1] & 1 == 1 && sample.presentationTimeStamp.value == 400_000)

        video.requestKeyframe()
        try await wait { frames.count == 5 }
        precondition(frames[4][1] & 1 == 1)
        video.clearFrame()
        video.requestKeyframe()
        try await Task.sleep(for: .milliseconds(1100))
        precondition(frames.count == 5, "Resent a frame after capture was paused")
        video.stop()
        video.push(image, orientation: .left, timestamp: 500_000)
        try await Task.sleep(for: .milliseconds(100))
        precondition(frames.count == 5 && failure == nil)
        print("Broadcast video tests passed")
    }
}
