import VideoToolbox
import Foundation
import AppKit

// xcrun swiftc apple/Sources/Viewer/*.swift apple/Tests/ViewerTests.swift -o /tmp/ViewerTests && /tmp/ViewerTests
@main
struct ViewerTests {
    @MainActor
    static func main() async throws {
        try await video()
        try await recognition()
        input()
        textInput()
        commandShortcuts()
        channels()
        lanChannels()
        lanQuality()
        viewOnly()
        mobileSharing()
        print("Viewer tests passed")
    }

    @MainActor
    static func video() async throws {
        // Single 64 × 64 blue IDR frames encoded with libx264 / libx265, no SEI.
        let vectors = [
            "AAAAAWdkAAqs2UQmwEQAAAMABAAAAwAIPEiWWAAAAAFo6+PLIsAAAAFliIQAFf/+7M9+BTcgPIv1lAh0tW5145jTpoV06HSGEhWxQC3qkkzD",
            "AAAAAUABDAH//wFgAAADAJAAAAMAAAMAHpWYCQAAAAFCAQEBYAAAAwCQAAADAAADAB6gIIEFllZpJMrwFoCAAAADAIAAAAMAhAAAAAFEAcFytCJAAAABKAGvE4DlMlH/+Myiv+K7V/BR0AIX4A=="
        ]
        let header = Data([1, 1, 64, 0, 64, 0, 2, 0, 0, 0, 1, 0, 0, 0])
        for (index, vector) in vectors.enumerated() {
            var decoder = ViewerVideo(hevc: index == 1)
            let wire = header + Data(base64Encoded: vector)!
            var delta = wire
            delta[1] = 0
            precondition((try? decoder.sample(delta)) == nil, "Delta before sync")
            precondition((try? decoder.sample(header)) == nil, "Missing payload")
            precondition((try? decoder.sample(header + [0, 0, 1])) == nil, "Truncated NAL")
            precondition((try? decoder.sample(header + [66] + Data(base64Encoded: vector)!)) == nil, "Garbage prefix")
            let sample = try decoder.sample(wire)
            precondition(sample.presentationTimeStamp == CMTime(value: 4_294_967_298, timescale: 1_000_000))
            precondition(sample.formatDescription?.mediaSubType == (index == 0 ? .h264 : .hevc))
            precondition(sample.sampleAttachments[0][.displayImmediately] as? Bool == true)
            let snapshot = await ViewerSnapshot.decode(sample)
            precondition(snapshot?.image.width == 64 && snapshot?.image.height == 64)
            var session: VTDecompressionSession?
            let created = VTDecompressionSessionCreate(allocator: nil, formatDescription: sample.formatDescription!,
                                                       decoderSpecification: nil, imageBufferAttributes: nil,
                                                       outputCallback: nil, decompressionSessionOut: &session)
            precondition(created == noErr)
            defer { VTDecompressionSessionInvalidate(session!) }
            let dimensions: CGSize = await withCheckedContinuation { completion in
                let status = VTDecompressionSessionDecodeFrame(session!, sampleBuffer: sample, flags: [], infoFlagsOut: nil) {
                    status, _, frame, _, _ in
                    precondition(status == noErr && frame != nil)
                    completion.resume(returning: CGSize(width: CVPixelBufferGetWidth(frame!),
                                                       height: CVPixelBufferGetHeight(frame!)))
                }
                precondition(status == noErr)
            }
            precondition(dimensions == CGSize(width: 64, height: 64))
        }
    }

    @MainActor
    static func recognition() async throws {
        let image = NSImage(size: NSSize(width: 720, height: 320))
        image.lockFocus()
        NSColor.white.setFill()
        NSRect(origin: .zero, size: image.size).fill()
        let style: [NSAttributedString.Key: Any] = [.font: NSFont.systemFont(ofSize: 62), .foregroundColor: NSColor.black]
        ("HELLO 12345" as NSString).draw(at: CGPoint(x: 32, y: 207), withAttributes: style)
        ("WORLD 67890" as NSString).draw(at: CGPoint(x: 32, y: 30), withAttributes: style)
        image.unlockFocus()
        let snapshot = ViewerSnapshot(image: image.cgImage(forProposedRect: nil, context: nil, hints: nil)!)
        let all = try await snapshot.recognize(.null)
        let top = try await snapshot.recognize(CGRect(x: 0, y: 0, width: 1, height: 0.5))
        precondition(all.contains("HELLO") && all.contains("WORLD"))
        precondition(top.contains("HELLO") && !top.contains("WORLD"))
    }

    static func input() {
        let screen = CGSize(width: 1920, height: 1080)
        let canvas = CGRect(x: 0, y: 0, width: 320, height: 360)
        precondition(ViewerInput.normalized(.init(x: 160, y: 45), in: canvas, video: screen) == nil)
        let point = ViewerInput.normalized(.init(x: 160, y: 135), in: canvas, video: screen)!
        precondition(ViewerInput.button(2, down: true, at: point) == Data([0x11,2,1,0,0,0,63,0,0,128,62]))
        let cropped = ViewerInput.normalized(.init(x: 500, y: 0), in: canvas, video: screen, clamp: true)
        precondition(cropped == CGPoint(x: 1, y: 0))
        precondition(ViewerInput.wheel(x: 120, y: -120) == Data([0x12,120,0,136,255]))
        precondition(ViewerKey(vk: 0x25).packet(down: true) == Data([0x13,37,0,1,1]))
        precondition(ViewerKey.ascii("?")?.vk == 0xbf && ViewerKey.ascii("?")?.shift == true)
        precondition(ViewerKey.ascii("a")?.vk == 65 && ViewerKey.ascii("a")?.shift == false)
        for code in 32...126 { precondition(ViewerKey.ascii(Character(UnicodeScalar(code)!)) != nil) }
        #if os(macOS)
        precondition(ViewerKey.macKeyCode(vk: 0x0d, extended: true) == 76)
        precondition(ViewerKey.macKeyCode(vk: 0x11, extended: false) == 59)
        precondition(ViewerKey.macKeyCodes[0] == 65 && ViewerKey.macKeyCodes[124] == 39)
        #endif
    }

    static func textInput() {
        let keyboard = ViewerKeyboard()
        let prefix = String(repeating: "中", count: 341)
        precondition(keyboard.textPackets(prefix + "🪁\t好") == [
            Data([0x16]) + Data(prefix.utf8), Data([0x16]) + Data("🪁".utf8),
            Data([0x13, 9, 0, 1, 0]), Data([0x13, 9, 0, 0, 0]),
            Data([0x16]) + Data("好".utf8)
        ])
        precondition(keyboard.textPackets("a\u{0}b") == nil)
        precondition(keyboard.textPackets("a\u{7f}") == nil)
        precondition(keyboard.textPackets("") == [])
        precondition(!ViewerFeatures([:]).textInput)
        precondition(ViewerFeatures(["supports_text_input": true]).textInput)
        precondition(!ViewerFeatures(["supports_text_input": true], viewOnly: true).textInput)
    }

    static func commandShortcuts() {
        let windows = ViewerFeatures(["encoder": "Media Foundation"])
        let mac = ViewerFeatures(["platform": "macos"])
        precondition(windows.windowsShortcuts && ViewerFeatures([:]).windowsShortcuts)
        precondition(!mac.windowsShortcuts && !ViewerFeatures(["encoder": "VideoToolbox"]).windowsShortcuts)
        precondition(ViewerFeatures(["platform": "windows", "encoder": "VideoToolbox"]).windowsShortcuts)

        let controlDown = Data([0x13, 0xa2, 0, 1, 0]), controlUp = Data([0x13, 0xa2, 0, 0, 0])
        let leftDown = Data([0x13, 0x5b, 0, 1, 1]), leftUp = Data([0x13, 0x5b, 0, 0, 1])
        let rightDown = Data([0x13, 0x5c, 0, 1, 1]), rightUp = Data([0x13, 0x5c, 0, 0, 1])
        let copyDown = Data([0x13, 67, 0, 1, 0]), copyUp = Data([0x13, 67, 0, 0, 0])
        let c = ViewerKey(vk: 67)
        var keys = ViewerKeyboard()
        for command: UInt16 in [0x5b, 0x5c] {
            precondition(keys.command(command, active: true, windows: true).isEmpty)
            for (code, letter) in [(8, 67), (7, 88), (9, 86), (8, 67)] {
                let key = ViewerKey(vk: ViewerKey.macKeyCodes[UInt16(code)]!)
                let packets = keys.macDown(key, flags: .command, equivalent: code != 7, windows: true)
                precondition(packets == [controlDown, Data([0x13, UInt8(letter), 0, 1, 0]),
                                         Data([0x13, UInt8(letter), 0, 0, 0]), controlUp])
                precondition(keys.key(key, down: false).isEmpty)
            }
            precondition(keys.command(command, active: false, windows: true).isEmpty)
            precondition(keys.releaseAll().isEmpty)
        }
        // Preserve native Mac shortcuts, standalone Win, modified shortcuts and Win+R.
        precondition(keys.command(0x5c, active: true, windows: false) == [rightDown])
        precondition(keys.macDown(c, flags: .command, equivalent: true, windows: false) == [copyDown, copyUp])
        precondition(keys.command(0x5c, active: false, windows: false) == [rightUp])
        precondition(keys.command(0x5b, active: true, windows: true).isEmpty)
        precondition(keys.command(0x5b, active: false, windows: true) == [leftDown, leftUp])
        precondition(keys.command(0x5b, active: true, windows: true).isEmpty)
        let shifted = keys.macDown(c, flags: [.command, .shift], equivalent: true, windows: true)
        precondition(shifted == [leftDown, copyDown, copyUp])
        precondition(keys.command(0x5b, active: false, windows: true) == [leftUp])
        precondition(keys.command(0x5c, active: true, windows: true).isEmpty)
        let r = ViewerKey(vk: 82)
        precondition(keys.macDown(r, flags: .command, equivalent: false, windows: true) == [rightDown, Data([19,82,0,1,0])])
        precondition(keys.key(r, down: false) == [Data([19,82,0,0,0])])
        precondition(keys.releaseAll() == [rightUp])
        precondition(keys.command(0x5b, active: true, windows: true).isEmpty)
        precondition(keys.releaseAll().isEmpty)
        precondition(keys.command(0x5b, active: false, windows: true).isEmpty)
    }

    static func channels() {
        let url = URL(string: "ws://127.0.0.1:10912/stream?secret=a%2Bb%26x&controller=user&fps=45&bitrate=8000")!
        let endpoint = ViewerEndpoint(url)!
        precondition(endpoint.url(.clipboard).absoluteString == "ws://127.0.0.1:10912/clipboard?secret=a%2Bb%26x")
        precondition(endpoint.url(.terminal).absoluteString == "ws://127.0.0.1:10912/terminal?secret=a%2Bb%26x")
        precondition(ViewerEndpoint(URL(string: "ws://127.0.0.1:1/stream?controller=foo")!) == nil)
        precondition(ViewerEndpoint(URL(string: "ws://foo@127.0.0.1:1/stream?secret=1")!) == nil)
        precondition(ViewerEndpoint(URL(string: "https://127.0.0.1:1/stream?secret=1")!) == nil)
        precondition(ViewerEndpoint(URL(string: "ws://192.0.2.11:1/stream?secret=1")!) == nil)
        precondition(ViewerEndpoint(URL(string: "ws://127.0.0.1:1/stream?secret=1&secret=2")!) == nil)
        let legacy = ViewerFeatures([:])
        precondition(legacy.terminal && legacy.privacyScreen)
        let limited = ViewerFeatures(["supports_terminal": false, "supports_privacy_screen": false])
        precondition(!limited.terminal && !limited.privacyScreen)
        var config = ViewerConfig(url)
        let auto = config.message
        precondition(auto["user_res_locked"] as? Bool == false && auto["fps"] as? Int == 45)
        config.resolution = .init(width: 1280, height: 720)
        config.quality = .smooth
        let manual = config.message
        precondition(manual["max_width"] as? Int == 1280 && manual["max_height"] as? Int == 720)
        precondition(manual["auto_abr"] as? Bool == false && manual["user_res_locked"] as? Bool == true)
        precondition(manual["fps"] as? Int == 30 && manual["bitrate_kbps"] as? Int == 1200)
        precondition(ClipboardChannel.hash("text", Data("abc".utf8)) ==
            "4ca8ae4f353a7a779caa4e3f1e0b0c86d1c79fda8d9ef05999e6f7dc071e76d7")
    }

    static func lanChannels() {
        for host in ["192.168.1.3", "10.0.0.7", "172.16.0.1", "172.31.255.1"] {
            let base = "ws://\(host):48191"
            let stream = URL(string: base + "/stream?secret=a%2Bb%26x&route=lan&rtt_ms=1.25&controller=Desktop")!
            guard let endpoint = ViewerEndpoint(stream) else { preconditionFailure("Rejected LAN peer \(host)") }
            precondition(endpoint.isLAN && endpoint.measuredRTT == 1.25)
            precondition(endpoint.url(.stream) == stream)
            precondition(endpoint.url(.clipboard).absoluteString == base + "/clipboard?secret=a%2Bb%26x")
            precondition(endpoint.url(.terminal).absoluteString == base + "/terminal?secret=a%2Bb%26x")
        }
        for host in ["10.144.1.2", "172.15.1.3", "172.32.1.3", "169.254.0.1", "100.64.1.2", "8.8.8.8",
                     "127.0.0.2", "192.168.1.3.example.com", "192.168.01.3", "192.168.1.256", "10.2",
                     "192%2E168.1.3", "[::ffff:192.168.1.3]", "somebody@192.168.0.1"] {
            precondition(ViewerEndpoint(URL(string: "ws://\(host):48191/stream?secret=x&route=lan")!) == nil, host)
        }
        for query in ["secret=x", "secret=x&route=p2p", "secret=x&route=relay", "secret=x&route=lan&route=relay",
                      "route=lan", "route=lan&secret=", "route=lan&secret=x&%73ecret=y", "secret=x&route=lan#test"] {
            precondition(ViewerEndpoint(URL(string: "ws://192.168.0.2:48191/stream?\(query)")!) == nil, query)
        }
        for route in ["p2p", "relay"] {
            let peer = ViewerEndpoint(URL(string: "ws://127.0.0.1:1111/stream?secret=x&route=\(route)&rtt_ms=NaN")!)
            precondition(peer?.isLAN == false && peer?.measuredRTT == nil)
        }
    }

    static func lanQuality() {
        let base = "ws://192.168.2.3:48191/stream?secret=x&route=lan"
        var config = ViewerConfig(URL(string: base)!)
        precondition(config.message["auto_abr"] as? Bool == true && config.message["fps"] as? Int == 60)
        precondition(config.message["bitrate_kbps"] as? Int == 35_000)
        let manual = ViewerConfig(URL(string: base + "&bitrate=35000&fps=60&abr=0")!)
        precondition(manual.message["bitrate_kbps"] as? Int == 35_000)
        precondition(manual.message["auto_abr"] as? Bool == false)
        config = ViewerConfig(URL(string: base + "&bitrate=6000&abr=1")!)
        config.resolution = CGSize(width: 1280, height: 720)
        config.quality = manual.quality
        precondition(config.message["max_width"] as? Int == 0 && config.message["max_height"] as? Int == 0)
        precondition(config.message["fps"] as? Int == 60 && config.message["bitrate_kbps"] as? Int == 35_000)
        config.quality = .automatic
        precondition(config.message["auto_abr"] as? Bool == true && config.message["bitrate_kbps"] as? Int == 6000)
    }

    @MainActor
    static func mobileSharing() {
        let stream = URL(string: "ws://127.0.0.1:48191/stream?secret=x&route=p2p")!
        let viewer = ViewerSession(url: stream)
        viewer.layoutVideo(in: CGRect(x: 10, y: 30, width: 640, height: 360))
        viewer.receiveControl(#"{"type":"hello","platform":"ios","orientation":6,"clipboard_enabled":true}"#)
        precondition(viewer.layer.bounds.size == CGSize(width: 360, height: 640))
        precondition(viewer.layer.position == CGPoint(x: 330, y: 210))
        precondition(viewer.layer.affineTransform().b == 1)
        precondition(viewer.connected && viewer.viewOnly && !viewer.canControl, "iOS must be read-only")
        precondition(!viewer.clipboard.waiting && !viewer.clipboard.active)
        precondition(ViewerSocket(viewer.endpoint!, .clipboard) == nil)
        viewer.receiveControl(#"{"type":"hello","view_only":false,"supports_terminal":true,"supports_text_input":true}"#)
        precondition(!viewer.canControl && !viewer.features.terminal && !viewer.features.textInput)
        viewer.stop()
        let generic = ViewerSession(url: stream)
        generic.receiveControl(#"{"type":"hello","view_only":true}"#)
        precondition(generic.viewOnly && !generic.canControl)
        generic.stop()
    }

    @MainActor
    static func viewOnly() {
        let stream = URL(string: "ws://192.168.2.3:48191/stream?secret=x&route=lan&view_only=1&rtt_ms=1.25")!
        let viewer = ViewerSession(url: stream)
        precondition(viewer.endpoint?.viewOnly == true)
        precondition(!viewer.features.terminal && !viewer.features.privacyScreen)
        precondition(viewer.rtt == 1.25)
        viewer.receiveControl(#"{"type":"hello","supports_terminal":true,"supports_privacy_screen":true,"clipboard_enabled":true}"#)
        precondition(viewer.connected && !viewer.features.terminal && !viewer.features.privacyScreen)
        precondition(!viewer.clipboard.waiting && !viewer.clipboard.active)
        precondition(ViewerSocket(viewer.endpoint!, .terminal) == nil && ViewerSocket(viewer.endpoint!, .clipboard) == nil)
        let key = ViewerKey(vk: 67)
        viewer.key(key, down: true)
        precondition(!viewer.isDown(key))
        viewer.macDown(key, flags: [], equivalent: false)
        precondition(!viewer.isDown(key))
        viewer.typeText("文字")
        viewer.receiveControl(#"{"type":"privacy_screen_state","active":true}"#)
        precondition(!viewer.privacy)
        precondition(viewer.notice == nil)
        viewer.receiveControl(#"{"type":"telemetry","rtt_ms":2}"#)
        precondition(viewer.rtt == 2)
        viewer.stop()
        precondition(viewer.rtt == 1.25)
    }
}
