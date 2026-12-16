import UIKit
import UniformTypeIdentifiers

/// Run in a foreground iOS test app. Never touch the device's general pasteboard.
@MainActor
enum IOSClipboardTests {
    static func run() async throws {
        let board = UIPasteboard.withUniqueName()
        defer { UIPasteboard.remove(withName: board.name) }
        board.string = "连接前"
        var sent = [(UInt8, Data)]()
        let channel = ClipboardChannel(role: .controller) { sent.append(($0, $1)) }
        channel.board = board
        channel.start()
        defer { channel.stop() }
        board.string = "握手前"
        let host = ClipboardChannel(role: .host) { channel.receive($0, $1) }
        host.start()
        defer { host.stop() }
        host.receive(sent[0].0, sent[0].1)
        try await Task.sleep(for: .milliseconds(300))
        precondition(channel.active && sent.count == 1, "Shared a pre-existing copy")

        board.string = "来自手机 🪁"
        try await wait { sent.count >= 2 }
        let message = try JSONSerialization.jsonObject(with: sent[1].1) as? [String: String]
        precondition(message?["text"] == "来自手机 🪁")
        precondition(host.publish(.text("来自电脑")))
        precondition(board.string == "来自电脑")
        try await Task.sleep(for: .milliseconds(300))
        precondition(sent.count == 2, "Echoed remote text")
        board.string = "来自电脑"
        try await wait { sent.count >= 3 }

        let png = Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")!
        board.setData(png, forPasteboardType: UTType.png.identifier)
        try await wait { sent.count >= 5 }
        var size: (Int, Int)?
        host.onItem = { item in
            if case .png(let bytes) = item { size = ClipboardChannel.dimensions(bytes) }
        }
        for (opcode, bytes) in sent[3...] { host.receive(opcode, bytes) }
        precondition(size?.0 == 1 && size?.1 == 1)
        board.string = "替换图片"
        precondition(host.publish(.png(png)))
        precondition(board.data(forPasteboardType: UTType.png.identifier) == png)
        try await Task.sleep(for: .milliseconds(300))
        precondition(sent.count == 5, "Echoed remote image")

        channel.stop()
        board.string = "已断开"
        precondition(host.publish(.text("迟到的消息")))
        try await Task.sleep(for: .milliseconds(300))
        precondition(sent.count == 5 && board.string == "已断开")
    }

    private static func wait(_ done: () -> Bool) async throws {
        for _ in 0..<60 {
            if done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        preconditionFailure("Local change was not published")
    }
}
