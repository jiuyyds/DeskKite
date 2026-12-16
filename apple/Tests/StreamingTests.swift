import AVFoundation
import AppKit

/// Runs the Apple host and viewer on loopback. No screen capture, physical
/// keyboard events, API account, or user pasteboard are used.
@main
struct StreamingTests {
    @MainActor static func main() async throws {
        let secret = "test+authentication&key="
        let hostBoard = NSPasteboard.withUniqueName()
        let viewerBoard = NSPasteboard.withUniqueName()
        defer { hostBoard.releaseGlobally(); viewerBoard.releaseGlobally() }
        let server = try HostServer(address: "127.0.0.1", secret: secret, hostname: "测试 Mac", pasteboard: hostBoard)
        try await server.start()
        defer { server.stop() }

        let plan: StreamPlan = try await Core.call("prepare", [
            "port": server.gatewayPort, "secret": secret, "quality": "balanced", "direct": true
        ])
        precondition(plan.tier.height == 1080 && plan.streamPort == 48191)

        let url = try plan.viewerURL(localPort: server.streamPort, secret: secret,
                                     name: "桌面 + 1", quality: .balanced, hevc: false)
        let viewer = ViewerSession(url: url, clipboard: ViewerClipboard(board: viewerBoard))
        viewer.layer.frame = CGRect(x: 0, y: 0, width: 640, height: 360)
        defer { viewer.stop() }
        var buffer: CVPixelBuffer?
        let status = CVPixelBufferCreate(nil, 640, 360, kCVPixelFormatType_32BGRA, nil, &buffer)
        precondition(status == noErr)
        let encoder = try HostEncoder(width: 640, height: 360, fps: 60, bitrate: 3000, hevc: false)
        let video: HostEncodedFrame = try await withCheckedThrowingContinuation { result in
            encoder.encode(buffer!, timestamp: 100, force: true) { result.resume(with: $0) }
        }

        var received: [Data] = []
        server.onInput = { received.append($0) }
        server.onConnect = { [weak server] name, options in
            precondition(name == "桌面 + 1")
            precondition(options.bitrate == 3000 && !options.hevc)
            server?.sendJSON(["type":"hello", "codec_family":"H.264", "codec":video.codec!,
                              "src_width":1920, "src_height":1080, "width":640, "height":360,
                              "fps":60, "bitrate_kbps":3000, "encoder":"VideoToolbox"])
            server?.sendVideo(video.packet) {}
        }
        viewer.connect()
        for _ in 0..<100 where viewer.videoSize == .zero || !viewer.clipboard.active {
            try await Task.sleep(for: .milliseconds(40))
        }
        precondition(viewer.videoSize == CGSize(width: 640, height: 360))
        precondition(viewer.sourceSize == CGSize(width: 1920, height: 1080))
        precondition(viewer.clipboard.active, "legacy hello did not start clipboard sync")
        viewer.chord([0x0d])
        for _ in 0..<100 where received.count < 2 {
            try await Task.sleep(for: .milliseconds(30))
        }
        precondition(received == [Data([0x13, 13, 0, 1, 0]), Data([0x13, 13, 0, 0, 0])])
        server.disconnect()
        for _ in 0..<100 where viewer.connected {
            try await Task.sleep(for: .milliseconds(30))
        }
        precondition(!viewer.connected)
        print("Streaming tests passed")
    }
}
