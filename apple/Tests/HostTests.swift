import AppKit
import VideoToolbox

/// Run independently of screen and Accessibility permissions. Only binds loopback.
/// xcrun swiftc -target arm64-apple-macos14.0 apple/Viewer/*.swift mac/Host/*.swift apple/Tests/HostTests.swift -o /tmp/HostTests && /tmp/HostTests
@main
struct HostTests {
    @MainActor static func main() async throws {
        launchPermissions()
        permissionStatus()
        restartPrompts()
        try framing()
        try inputAndOptions()
        try cursorVisibility()
        clipboardShortcuts()
        try await encode(hevc: false)
        try await encode(hevc: true)
        try await network()
        print("macOS host tests passed")
    }

    @MainActor static func permissionStatus() {
        let state = HostPermissionState()
        var trusted = false
        var canPost = false
        var checks: [HostPermission] = []
        func refresh() {
            checks.removeAll()
            state.refresh(isGranted: { permission in
                checks.append(permission)
                return permission == .screen || canPost
            }, isTrusted: { trusted })
        }
        refresh()
        precondition(state.statuses[.input] == .denied && state.statuses[.screen] == .granted)
        trusted = true
        refresh()
        precondition(checks == [.input] && state.statuses[.input] == .pending && state.needsRefresh)
        canPost = true
        refresh()
        precondition(checks == [.input] && state.statuses[.input] == .granted && !state.needsRefresh)
        // Reopening the page in this launch must not query either permission again.
        refresh()
        precondition(checks.isEmpty)

        let nextLaunch = HostPermissionState()
        trusted = false
        nextLaunch.refresh(isGranted: { $0 == .input }, isTrusted: { trusted })
        precondition(nextLaunch.statuses[.input] == .granted && nextLaunch.statuses[.screen] == .denied)
        nextLaunch.refresh(isGranted: { permission in
            precondition(permission == .screen)
            return true
        }, isTrusted: { trusted })
        precondition(!nextLaunch.needsRefresh)
    }

    @MainActor static func restartPrompts() {
        let state = HostPermissionState()
        func refresh(trusted: Bool, canPost: Bool = false) {
            state.refresh(isGranted: { $0 == .screen || canPost }, isTrusted: { trusted })
        }

        refresh(trusted: false)
        precondition(!state.takeRestartPrompt())
        refresh(trusted: true)
        precondition(state.takeRestartPrompt())
        refresh(trusted: true)
        precondition(!state.takeRestartPrompt(), "Polling or a second window must not repeat the alert")
        precondition(state.takeRestartPrompt(manual: true), "Later must leave a manual restart option")
        refresh(trusted: false)
        precondition(!state.takeRestartPrompt(manual: true))
        refresh(trusted: true)
        precondition(state.takeRestartPrompt(), "A new grant can require another restart")
        refresh(trusted: true, canPost: true)
        precondition(!state.takeRestartPrompt(manual: true))

        let transient = HostPermissionState()
        transient.refresh(isGranted: { _ in false }, isTrusted: { true })
        precondition(!transient.takeRestartPrompt(), "Let screen recording handle the combined restart")
        transient.refresh(isGranted: { $0 == .input }, isTrusted: { true })
        precondition(!transient.takeRestartPrompt(), "Skip the alert if input access already took effect")
        precondition(transient.takeRestartPrompt(manual: true), "Screen recording can use the same restart action")
    }

    static func launchPermissions() {
        let suite = "SteedDesk.HostTests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }

        func next(_ build: String, granted: Set<HostPermission> = [], trusted: Bool = false) -> HostPermission? {
            HostPermission.nextLaunchRequest(build: build, defaults: defaults,
                                             isGranted: granted.contains, isTrusted: { trusted })
        }

        // Resuming after a system prompt or relaunch must not repeat the first request.
        precondition(HostPermission.allCases == [.input, .screen])
        precondition(next("1.0-1") == .input)
        precondition(next("1.0-1") == nil, "Do not overlap the two authorization dialogs")
        precondition(next("1.0-1", trusted: true) == .screen, "Pending input must not require an early restart")
        precondition(next("1.0-1") == nil)
        precondition(next("1.0-2", granted: [.input]) == .screen)
        precondition(next("1.0-2") == nil)
        precondition(next("1.1-2", granted: [.screen]) == .input)
        precondition(next("1.1-2", granted: [.screen]) == nil)
        precondition(next("1.2-2", granted: [.screen, .input]) == nil)
        precondition(HostPermission.screen.settingsURL.query == "Privacy_ScreenCapture")
        precondition(HostPermission.input.settingsURL.query == "Privacy_Accessibility")
    }

    static func cursorVisibility() throws {
        var windows = HostOptions(["controller_os": "Windows", "view_only": "0"])
        precondition(!windows.showsCursor(inputAllowed: true, pointerLocked: false))
        precondition(windows.showsCursor(inputAllowed: false, pointerLocked: false))
        let lock = try JSONDecoder().decode(HostCommand.self, from: Data(#"{"type":"config","pointer_locked":true}"#.utf8))
        precondition(windows.showsCursor(inputAllowed: true, pointerLocked: lock.pointer_locked ?? false))
        let resize = try JSONDecoder().decode(HostCommand.self, from: Data(#"{"type":"config","max_width":1280}"#.utf8))
        windows.update(resize)
        precondition(resize.pointer_locked == nil)
        precondition(!windows.showsCursor(inputAllowed: true, pointerLocked: false))

        let legacy = HostOptions([:], userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        precondition(!legacy.showsCursor(inputAllowed: true, pointerLocked: false))
        for options in [HostOptions([:]), HostOptions(["controller_os": "macos"], userAgent: "Windows NT"),
                        HostOptions(["controller_os": "windows", "view_only": "1"]),
                        HostOptions(["controller_os": "windows", "view_only": "TRUE"])] {
            precondition(options.showsCursor(inputAllowed: true, pointerLocked: false))
        }
    }

    // Exercise the actual VK decoder and event flags without posting local events.
    static func clipboardShortcuts() {
        var keyboard = HostKeyboard()
        func key(_ vk: UInt8, _ down: Bool, windows: Bool = true) -> CGEventFlags? {
            let packet = Data([0x13, vk, 0, down ? 1 : 0, vk == 0xa3 ? 1 : 0])
            let area = CGRect(x: 0, y: 0, width: 640, height: 360)
            guard case .key(let code, let pressed) = HostInputPacket(packet, area: area) else {
                preconditionFailure("unrecognized key packet")
            }
            return keyboard.update(code, down: pressed, windowsController: windows)
        }
        for ctrl: UInt8 in [0xa2, 0xa3] {
            precondition(key(ctrl, true) == .maskControl)
            for letter: UInt8 in [67, 86, 88] {
                precondition(key(letter, true) == .maskCommand)
                precondition(key(letter, true) == .maskCommand)
                precondition(keyboard.modifiers == .maskControl)
                precondition(key(letter, false) == .maskCommand)
                precondition(key(letter, false) == nil)
            }
            precondition(key(65, true) == .maskControl)
            precondition(key(65, false) == .maskControl)
            precondition(key(ctrl, false) == [])
        }
        precondition(key(0xa2, true) == .maskControl)
        precondition(key(67, true) == .maskCommand)
        precondition(key(0xa2, false) == [])
        precondition(key(67, false) == [])
        precondition(keyboard.modifiers.isEmpty)

        // Mac Ctrl+C must retain terminal interrupt behavior. Command+C passes through.
        for (modifier, expected): (UInt8, CGEventFlags) in [(0xa2, .maskControl), (0x5b, .maskCommand)] {
            precondition(key(modifier, true, windows: false) == expected)
            precondition(key(67, true, windows: false) == expected)
            precondition(key(67, false, windows: false) == expected)
            precondition(key(modifier, false, windows: false) == [])
        }
        precondition(key(0xa2, true) == .maskControl)
        precondition(key(0xa0, true) == [.maskShift, .maskControl])
        precondition(key(86, true) == [.maskShift, .maskControl])
        precondition(key(0xa0, false) == .maskControl)
        precondition(key(86, false) == .maskControl)
        precondition(key(88, true) == .maskCommand)
        precondition(keyboard.releaseAll() == [59, 7])
        precondition(keyboard.modifiers.isEmpty && keyboard.releaseAll().isEmpty)
        precondition(key(88, false) == nil)
        precondition(key(88, true) == [] && key(88, false) == [])
    }

    static func inputAndOptions() throws {
        let area = CGRect(x: -800, y: 0, width: 800, height: 600)
        let move = Data([0x10, 0, 0, 0, 0x3f, 0, 0, 0x80, 0x3e])
        precondition(HostInputPacket(move, area: area) == .move(CGPoint(x: -400, y: 150)))
        precondition(HostInputPacket(move, area: area)?.relativePointer == false)
        precondition(HostInputPacket(Data([0x14, 1, 0, 3, 0]), area: area)?.relativePointer == true)
        precondition(HostInputPacket(Data([0x15, 0, 1]), area: area)?.relativePointer == true)
        let invalid = Data([0x10, 0, 0, 0xc0, 0x7f, 0, 0, 0, 0])
        precondition(HostInputPacket(invalid, area: area) == nil)
        precondition(HostInputPacket(Data(move.dropLast()), area: area) == nil)
        let button = Data([0x11, 2, 1, 0, 0, 0x80, 0x3f, 0, 0, 0x80, 0x3f])
        precondition(HostInputPacket(button, area: area) == .button(.right, true, CGPoint(x: -1, y: 599)))
        precondition(HostInputPacket(button, area: area)?.relativePointer == false)
        let key = Data([0x13, 0x0d, 0, 1, 1])
        precondition(HostInputPacket(key, area: area) == .key(76, true))
        let wheel = Data([0x12, 0x88, 0xff, 0x78, 0])
        precondition(HostInputPacket(wheel, area: area) == .wheel(-120, 120))
        precondition(HostInputPacket(wheel, area: area)?.relativePointer == nil)
        precondition(HostInputPacket(key, area: area)?.relativePointer == nil)
        var options = HostOptions(["width": "1920", "height": "1080", "fps": "60"])
        let change = Data(#"{"type":"config","max_width":1280,"max_height":720,"bitrate_kbps":6000}"#.utf8)
        options.update(try JSONDecoder().decode(HostCommand.self, from: change))
        let portrait = options.size(width: 1080, height: 1920)
        precondition(portrait.width == 404 && portrait.height == 720)
        precondition(options.fps == 60 && options.bitrate == 6_000)
        precondition(!options.hevc && HostOptions(["codecs": "h264,HeVc"]).hevc)
    }

    @MainActor static func encode(hevc: Bool) async throws {
        var image: CVPixelBuffer?
        let status = CVPixelBufferCreate(nil, 640, 360, kCVPixelFormatType_32BGRA, nil, &image)
        precondition(status == kCVReturnSuccess)
        CVPixelBufferLockBaseAddress(image!, [])
        memset(CVPixelBufferGetBaseAddress(image!)!, 0, CVPixelBufferGetDataSize(image!))
        CVPixelBufferUnlockBaseAddress(image!, [])
        let encoder = try HostEncoder(width: 640, height: 360, fps: 30, bitrate: 2_000, hevc: hevc)
        var viewer = ViewerVideo(hevc: hevc)
        for time: UInt64 in [1, 33334] {
            let frame: HostEncodedFrame = try await withCheckedThrowingContinuation { continuation in
                encoder.encode(image!, timestamp: time, force: true) { result in
                    continuation.resume(with: result)
                }
            }
            precondition(frame.codec?.hasPrefix(hevc ? "hev1." : "avc1.") == true)
            let packet = frame.packet
            precondition(packet.prefix(6) == Data([1, 1, 0x80, 2, 0x68, 1]))
            precondition(packet[6] == UInt8(truncatingIfNeeded: time) && packet[7] == UInt8(time >> 8))
            precondition(packet[14..<18] == Data([0, 0, 0, 1]))
            if hevc {
                precondition((packet[18] >> 1) & 0x3f == 32)
            } else {
                precondition(packet[18] & 0x1f == 7)
                let pps = packet.range(of: Data([0, 0, 0, 1]), in: 19..<packet.count)!
                precondition(packet[pps.upperBound] & 0x1f == 8)
            }
            let decoded = try viewer.sample(packet)
            precondition(viewer.size == CGSize(width: 640, height: 360))
            precondition(decoded.presentationTimeStamp == CMTime(value: Int64(time), timescale: 1_000_000))
            var decoder: VTDecompressionSession?
            let created = VTDecompressionSessionCreate(allocator: nil, formatDescription: decoded.formatDescription!,
                                                        decoderSpecification: nil, imageBufferAttributes: nil,
                                                        outputCallback: nil, decompressionSessionOut: &decoder)
            precondition(created == noErr)
            defer { VTDecompressionSessionInvalidate(decoder!) }
            let dimensions: CGSize = await withCheckedContinuation { continuation in
                let status = VTDecompressionSessionDecodeFrame(decoder!, sampleBuffer: decoded, flags: [], infoFlagsOut: nil) {
                    status, _, result, _, _ in
                    precondition(status == noErr)
                    continuation.resume(returning: CGSize(width: CVPixelBufferGetWidth(result!),
                                                         height: CVPixelBufferGetHeight(result!)))
                }
                precondition(status == noErr)
            }
            precondition(dimensions == CGSize(width: 640, height: 360))
        }
    }

    static func framing() throws {
        var ws = HostWebSocket()
        let mask: [UInt8] = [1, 2, 3, 4]
        // A fragmented, masked text message with an interleaved ping.
        ws.buffer.append(contentsOf: [0x01, 0x81] + mask + [0x40, 0x89, 0x80] + mask)
        let ping = try ws.next()
        precondition(ping?.opcode == 9 && ping?.payload == Data())
        ws.buffer.append(contentsOf: [0x80, 0x81] + mask)
        let partial = try ws.next()
        precondition(partial == nil)
        ws.buffer.append(0x43)
        let text = try ws.next()
        precondition(text?.opcode == 1 && text?.payload == Data("AB".utf8))
        for malformed: [UInt8] in [[0x81, 0], [0x82, 0xff], [0x09, 0x80], [0x83, 0x80]] {
            var parser = HostWebSocket()
            parser.buffer.append(contentsOf: malformed)
            do {
                _ = try parser.next()
                preconditionFailure("accepted an invalid or oversized client frame")
            } catch {}
        }
        let large = HostWebSocket.encode(opcode: 2, payload: Data(count: 65_536))
        precondition(large.prefix(10) == Data([0x82, 127, 0, 0, 0, 0, 0, 1, 0, 0]))
    }

    @MainActor static func network() async throws {
        let host = MacHost()
        do {
            try await host.start(address: "0.0.0.0", secret: "secret", hostname: "Mac")
            preconditionFailure("accepted wildcard address")
        } catch {}
        host.stop()
        precondition(host.controller == nil && host.gatewayPort == 0 && host.streamPort == 0)
        for (address, secret) in [("0.0.0.0", "abc"), ("8.8.8.8", "abc"), ("10.0.0.1", "abc"), ("127.0.0.1", "")] {
            do {
                _ = try HostServer(address: address, secret: secret, hostname: "Mac")
                preconditionFailure("accepted an unsafe host configuration")
            } catch {}
        }
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        board.setString("private", forType: .string)
        let server = try HostServer(address: "127.0.0.1", secret: "a+b=", hostname: "Mac", pasteboard: board)
        var disconnected = false
        var receivedInput = Data()
        var receivedCommand: String?
        server.onInput = { receivedInput = $0 }
        server.onCommand = { receivedCommand = $0.type }
        server.onConnect = { [weak server] name, options in
            precondition(name == "桌面 A")
            precondition(options.fps == 120 && options.bitrate == 400)
            let target = options.size(width: 2560, height: 1440)
            precondition(target.width == 1280 && target.height == 720)
            server?.sendJSON(["type": "hello"])
        }
        server.onDisconnect = { disconnected = true }
        try await server.start()
        defer { server.stop() }
        precondition(server.gatewayPort > 0 && server.streamPort > 0 && server.gatewayPort != server.streamPort)
        let other = try HostServer(address: "127.0.0.1", secret: "other", hostname: "Other")
        try await other.start()
        precondition(other.gatewayPort != server.gatewayPort && other.streamPort != server.streamPort)
        other.stop()
        let session = URLSession(configuration: .ephemeral)
        defer { session.invalidateAndCancel() }
        func request(_ path: String, _ status: Int, key: String? = nil, body: Data? = nil) async throws -> [String: Any] {
            var req = URLRequest(url: URL(string: "http://127.0.0.1:\(server.gatewayPort)" + path)!, timeoutInterval: 5)
            req.setValue(key, forHTTPHeaderField: "X-FreeDesk-Secret")
            if let body {
                req.httpMethod = "POST"
                req.httpBody = body
            }
            let (data, response) = try await session.data(for: req)
            precondition((response as? HTTPURLResponse)?.statusCode == status, "unexpected HTTP status for \(path)")
            return try JSONSerialization.jsonObject(with: data) as! [String: Any]
        }
        _ = try await request("/probe/ping", 200)
        let probe = try await request("/probe/burst", 200, body: Data(count: 512 * 1024))
        precondition(probe["bytes"] as? Int == 524288)
        _ = try await request("/host/capabilities", 403)
        _ = try await request("/host/capabilities", 403, key: "wrong")
        let caps = try await request("/host/capabilities", 200, key: "a+b=")
        precondition(caps["stream_port"] as? Int == 48191 && caps["hostname"] as? String == "Mac")
        func socket(_ path: String) -> URLSessionWebSocketTask {
            let url = URL(string: "ws://127.0.0.1:\(server.streamPort)/" + path)!
            let task = session.webSocketTask(with: url)
            task.resume()
            return task
        }
        func reject(_ path: String) async {
            let task = socket(path)
            do {
                _ = try await task.receive()
                preconditionFailure("accepted a forbidden WebSocket connection")
            } catch {}
        }
        let path = "stream?secret=a%2Bb%3D&controller=%E6%A1%8C%E9%9D%A2+A&width=1280&height=720&fps=999&bitrate=1"
        let clipPath = "clipboard?secret=a%2Bb%3D"
        let key = Data([0x13, 65, 0, 1, 0])
        precondition(!server.clipboardAllowed)
        await reject(clipPath)
        for flag in ["1", "TRUE"] {
            let viewer = socket(path + "&view_only=" + flag)
            _ = try await viewer.receive()
            try await viewer.send(.data(key))
            // The following command confirms the preceding binary frame was processed.
            try await viewer.send(.string(#"{"type":"request_keyframe"}"#))
            for _ in 0..<50 where receivedCommand == nil {
                try await Task.sleep(for: .milliseconds(20))
            }
            precondition(receivedCommand == "request_keyframe")
            precondition(receivedInput.isEmpty, "view-only session forwarded keyboard input")
            await reject(clipPath)
            precondition(!server.clipboardAllowed)
            server.disconnect()
            receivedCommand = nil
            disconnected = false
        }
        await reject("stream?secret=wrong")
        await reject("terminal?secret=a%2Bb%3D")
        let stream = socket(path)
        guard case .string(let message) = try await stream.receive() else {
            preconditionFailure("missing hello")
        }
        precondition(message.contains("hello"))
        try await stream.send(.data(key))
        try await stream.send(.string(#"{"type":"fallback_h264"}"#))
        for _ in 0..<50 where receivedCommand == nil {
            try await Task.sleep(for: .milliseconds(20))
        }
        precondition(receivedInput == key && receivedCommand == "fallback_h264")
        await reject(path)
        precondition(server.clipboardAllowed)
        await reject("clipboard?secret=wrong")
        let clip = socket(clipPath)
        try await clipboard(clip, board: board)
        await reject(clipPath)
        _ = try await request("/host/disconnect", 403, key: "wrong", body: Data())
        precondition(!disconnected)
        _ = try await request("/host/disconnect", 200, key: "a+b=", body: Data())
        precondition(disconnected)
        do {
            _ = try await clip.receive()
            preconditionFailure("clipboard stayed connected after stream disconnect")
        } catch {}
        stream.cancel(with: .normalClosure, reason: nil)
        await reject(clipPath)
        disconnected = false
        let another = socket(path)
        _ = try await another.receive()
        server.stop()
        precondition(disconnected && server.gatewayPort == 0 && server.streamPort == 0)
        do {
            _ = try await another.receive()
            preconditionFailure("stream stayed connected after local stop")
        } catch {}
        try await server.start()
        _ = try await request("/probe/ping", 200)
    }

    @MainActor static func clipboard(_ socket: URLSessionWebSocketTask, board: NSPasteboard) async throws {
        guard case .string(let hello) = try await socket.receive(), hello.contains("host") else {
            preconditionFailure("host clipboard hello missing")
        }
        try await socket.send(.string(#"{"type":"hello","role":"controller","machine_id":"test-controller"}"#))
        try await socket.send(.string(#"{"type":"text","text":"spoofed","hash":"bad"}"#))
        try await Task.sleep(for: .milliseconds(450))
        precondition(board.string(forType: .string) == "private")

        let text = String(repeating: "a", count: 70_000)
        let hash = ClipboardChannel.hash("text", Data(text.utf8))
        try await socket.send(.string(#"{"type":"text","text":"\#(text)","hash":"\#(hash)"}"#))
        for _ in 0..<50 where board.string(forType: .string) != text {
            try await Task.sleep(for: .milliseconds(40))
        }
        precondition(board.string(forType: .string) == text)
        try await Task.sleep(for: .milliseconds(450))
        board.clearContents()
        board.setString("local change", forType: .string)
        guard case .string(let change) = try await socket.receive(), change.contains("local change") else {
            preconditionFailure("clipboard echoed a remote copy or exposed an earlier copy")
        }
        let png = Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")!
        let tag = ClipboardChannel.hash("img", png)
        try await socket.send(.string(#"{"type":"image_meta","id":"p","width":1,"height":1,"size":\#(png.count),"hash":"\#(tag)"}"#))
        try await socket.send(.data(Data([0x30, 1, 112]) + png))
        for _ in 0..<50 where board.data(forType: .png) == nil {
            try await Task.sleep(for: .milliseconds(40))
        }
        precondition(board.data(forType: .png) == png)
    }
}
