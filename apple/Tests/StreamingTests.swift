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
                              "fps":60, "bitrate_kbps":3000, "encoder":"VideoToolbox",
                              "supports_text_input":true])
            server?.sendVideo(video.packet) {}
        }
        viewer.connect()
        for _ in 0..<100 where viewer.videoSize == .zero || !viewer.clipboard.active {
            try await Task.sleep(for: .milliseconds(40))
        }
        precondition(viewer.videoSize == CGSize(width: 640, height: 360))
        precondition(viewer.sourceSize == CGSize(width: 1920, height: 1080))
        precondition(viewer.clipboard.active, "legacy hello did not start clipboard sync")
        viewer.typeText("中文🪁 a\r\nB")
        viewer.chord([8])
        for _ in 0..<100 where received.count < 6 {
            try await Task.sleep(for: .milliseconds(30))
        }
        precondition(received == [
            Data([0x16]) + Data("中文🪁 a".utf8),
            Data([0x13, 13, 0, 1, 0]), Data([0x13, 13, 0, 0, 0]),
            Data([0x16, 66]),
            Data([0x13, 8, 0, 1, 0]), Data([0x13, 8, 0, 0, 0])
        ], "Committed text and editing keys must arrive in order")
        server.disconnect()
        for _ in 0..<100 where viewer.connected {
            try await Task.sleep(for: .milliseconds(30))
        }
        precondition(!viewer.connected)
        try await screenShare(video: video, board: viewerBoard)
        print("Streaming tests passed")
    }

    @MainActor private static func screenShare(video: HostEncodedFrame, board: NSPasteboard) async throws {
        let server = try HostServer(address: "127.0.0.1", secret: "pair-key", hostname: "iPhone", viewOnly: true)
        try await server.start()
        defer { server.stop() }
        server.configureLAN(deviceID: "phone", addresses: [], pairingTag: nil, discoverable: true, hostname: "iPhone")
        precondition(!server.lan.discoverable, "screen sharing must not offer LAN control requests")
        server.configureLAN(deviceID: "phone", addresses: [], pairingTag: "pair-tag", discoverable: false, hostname: "iPhone")

        var commands = [String]()
        server.onInput = { _ in preconditionFailure("screen sharing forwarded input") }
        server.onCommand = { command in
            precondition(command.pointer_locked == nil)
            commands.append(command.type)
        }
        server.onConnect = { [weak server] _, options in
            precondition(options.viewOnly && server?.clipboardAllowed == false)
            server?.sendJSON(["type": "hello", "codec_family": "H.264", "codec": video.codec!,
                              "src_width": 640, "src_height": 360])
            server?.sendVideo(video.packet) {}
        }

        // Bypass the viewer UI and explicitly ask for control with a valid pairing credential.
        let base = "ws://127.0.0.1:\(server.streamPort)"
        let session = URLSession(configuration: .ephemeral)
        defer { session.invalidateAndCancel() }
        let raw = session.webSocketTask(with: URL(string: base + "/stream?secret=pair-key&view_only=0")!)
        raw.resume()
        guard case .string(let hello) = try await raw.receive(),
              let info = try JSONSerialization.jsonObject(with: Data(hello.utf8)) as? [String: Any],
              info["view_only"] as? Bool == true, info["clipboard_enabled"] as? Bool == false,
              case .data(let frame) = try await raw.receive(), frame == video.packet else {
            preconditionFailure("expected read-only hello and video")
        }
        let clipboard = session.webSocketTask(with: URL(string: base + "/clipboard?secret=pair-key")!)
        clipboard.resume()
        do {
            _ = try await clipboard.receive()
            preconditionFailure("screen sharing exposed the clipboard")
        } catch {}
        try await raw.send(.data(Data([0x13, 65, 0, 1, 0])))
        try await raw.send(.string(#"{"type":"set_privacy_screen","enabled":true}"#))
        try await raw.send(.string(#"{"type":"unknown_command"}"#))
        try await raw.send(.string(#"{"type":"config","max_width":720,"pointer_locked":true}"#))
        try await raw.send(.string(#"{"type":"client_stats","decode_queue":1}"#))
        try await raw.send(.string(#"{"type":"request_keyframe"}"#))
        for _ in 0..<100 where commands.last != "request_keyframe" {
            try await Task.sleep(for: .milliseconds(20))
        }
        precondition(commands == ["config", "client_stats", "request_keyframe"])
        server.disconnect()

        // Pairing does not include the platform in the URL. The host's hello must restrict the viewer.
        let viewer = ViewerSession(url: URL(string: base + "/stream?secret=pair-key")!,
                                   clipboard: ViewerClipboard(board: board))
        defer { viewer.stop() }
        viewer.connect()
        for _ in 0..<100 where viewer.videoSize == .zero { try await Task.sleep(for: .milliseconds(40)) }
        precondition(viewer.videoSize == CGSize(width: 640, height: 360))
        precondition(viewer.viewOnly && !viewer.canControl && !viewer.clipboard.waiting)

        let ips: [String] = try Core.local("lan_ips", [:])
        for address in ips + ["127.0.0.1", "10.144.1.1", "8.8.8.8"] {
            let peer: Bool = try Core.local("lan_peer", ["ip": address])
            precondition(!peer, "accepted a local, virtual or public address")
        }
    }
}
