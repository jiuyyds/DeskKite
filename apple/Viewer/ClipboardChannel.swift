import CryptoKit
import ImageIO
import UniformTypeIdentifiers
#if os(macOS)
import AppKit
#else
import Foundation
#endif

/// Common /clipboard protocol for both desktop roles and the manual iOS viewer.
/// The caller owns the authenticated socket and must stop this channel with it.
@MainActor
final class ClipboardChannel {
    enum Role: String { case host, controller }

    enum Item {
        case text(String)
        case png(Data)

        var title: String {
            switch self {
            case .text: "文字"
            case .png: "图片"
            }
        }
    }

    nonisolated static let textLimit = 4 * 1024 * 1024
    nonisolated static let imageLimit = 20 * 1024 * 1024
    private let role: Role
    private let machine = UUID().uuidString
    private let send: (UInt8, Data) -> Void
    private var started = false
    private var pending: (id: String, hash: String, size: Int, width: Int, height: Int)?
    private(set) var active = false
    var onReady: (() -> Void)?
    var onItem: ((Item) -> Void)?
    #if os(macOS)
    // Assigned only when this end has opted in to automatic synchronization.
    var board: NSPasteboard?
    var onIssue: ((String) -> Void)?
    private var monitor: Task<Void, Never>?
    private var changeCount = 0
    #endif

    init(role: Role, send: @escaping (UInt8, Data) -> Void) {
        self.role = role
        self.send = send
    }

    func start() {
        guard !started else { return }
        started = true
        json(["type": "hello", "role": role.rawValue, "machine_id": machine])
    }

    func stop() {
        started = false
        active = false
        pending = nil
        #if os(macOS)
        monitor?.cancel()
        monitor = nil
        #endif
    }

    private func json(_ message: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: message) else { return }
        send(1, data)
    }

    func receive(_ opcode: UInt8, _ data: Data) {
        guard started else { return }
        if opcode == 2 {
            if active { receivePNG(data) }
            return
        }
        guard opcode == 1,
              let message = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let type = message["type"] as? String else { return }
        if !active {
            guard type == "hello", message["role"] as? String == (role == .host ? "controller" : "host"),
                  let id = message["machine_id"] as? String, !id.isEmpty, id != machine else { return }
            active = true
            #if os(macOS)
            if let board {
                // Only publish changes made after both endpoints accepted the channel.
                changeCount = board.changeCount
                monitor = Task { [weak self] in
                    while !Task.isCancelled {
                        do { try await Task.sleep(for: .milliseconds(100)) } catch { return }
                        guard let self, self.active else { return }
                        self.publishChanges()
                    }
                }
            }
            #endif
            onReady?()
            return
        }

        pending = nil
        guard let hash = message["hash"] as? String, hash.utf8.count == 64 else { return }
        switch type {
        case "text":
            guard let text = message["text"] as? String, !text.isEmpty, !text.utf8.contains(0),
                  text.utf8.count <= Self.textLimit,
                  Self.hash("text", Data(text.utf8)) == hash else { return }
            deliver(.text(text))
        case "image_meta":
            guard let id = message["id"] as? String, (1...255).contains(id.utf8.count),
                  let size = message["size"] as? Int, (1...Self.imageLimit).contains(size),
                  let width = message["width"] as? Int, let height = message["height"] as? Int,
                  Self.validSize(width, height) else { return }
            pending = (id, hash, size, width, height)
        default: break
        }
    }

    private func receivePNG(_ data: Data) {
        guard let pending else { return }
        self.pending = nil
        let offset = 2 + pending.id.utf8.count
        guard data.count == offset + pending.size, data.first == 0x30,
              data[data.startIndex + 1] == pending.id.utf8.count,
              data.dropFirst(2).prefix(offset - 2).elementsEqual(pending.id.utf8) else { return }
        let png = Data(data.dropFirst(offset))
        guard Self.hash("img", png) == pending.hash,
              let size = Self.dimensions(png), size == (pending.width, pending.height) else { return }
        deliver(.png(png))
    }

    private func deliver(_ item: Item) {
        #if os(macOS)
        if let board {
            let success = Self.write(item, to: board)
            // Suppress exactly our own write. A later copy of identical data is intentional.
            changeCount = board.changeCount
            if !success { onIssue?("无法写入本机剪贴板"); return }
        }
        #endif
        onItem?(item)
    }

    @discardableResult
    func publish(_ item: Item) -> Bool {
        guard active else { return false }
        switch item {
        case .text(let text):
            guard !text.isEmpty, text.utf8.count <= Self.textLimit, !text.utf8.contains(0) else { return false }
            json(["type": "text", "hash": Self.hash("text", Data(text.utf8)), "text": text])
        case .png(let png):
            guard let (w, h) = Self.dimensions(png) else { return false }
            let id = UUID().uuidString
            json(["type": "image_meta", "id": id, "hash": Self.hash("img", png),
                  "width": w, "height": h, "size": png.count])
            send(2, Data([0x30, UInt8(id.utf8.count)]) + Data(id.utf8) + png)
        }
        return true
    }

    nonisolated static func hash(_ tag: String, _ bytes: Data) -> String {
        var hash = SHA256()
        hash.update(data: Data((tag + ":").utf8))
        hash.update(data: bytes)
        return hash.finalize().map { String(format: "%02x", $0) }.joined()
    }

    nonisolated private static func validSize(_ w: Int, _ h: Int) -> Bool {
        (1...16384).contains(w) && (1...16384).contains(h) && w * h <= 40_000_000
    }

    nonisolated static func dimensions(_ data: Data) -> (Int, Int)? {
        guard data.count <= imageLimit, let source = CGImageSourceCreateWithData(data as CFData, nil),
              CGImageSourceGetType(source) == UTType.png.identifier as CFString,
              let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let w = info[kCGImagePropertyPixelWidth] as? Int, let h = info[kCGImagePropertyPixelHeight] as? Int,
              validSize(w, h) else { return nil }
        return (w, h)
    }

    #if os(macOS)
    private static let excluded: [NSPasteboard.PasteboardType] = [
        .fileURL, .init("org.nspasteboard.ConcealedType"), .init("org.nspasteboard.TransientType"),
        .init("org.nspasteboard.AutoGeneratedType")
    ]

    @discardableResult
    func publishChanges(force: Bool = false) -> Bool {
        guard active, let board, force || board.changeCount != changeCount else { return false }
        changeCount = board.changeCount
        guard let item = Self.read(board), changeCount == board.changeCount else { return false }
        return publish(item)
    }

    static func read(_ board: NSPasteboard) -> Item? {
        guard board.availableType(from: excluded) == nil else { return nil }
        if let png = board.data(forType: .png) { return .png(png) }
        // Screenshot and image editors commonly publish TIFF alone or with a source URL.
        if let tiff = board.data(forType: .tiff), tiff.count <= 160 * 1024 * 1024,
           let image = NSBitmapImageRep(data: tiff), validSize(image.pixelsWide, image.pixelsHigh),
           let png = image.representation(using: .png, properties: [:]) { return .png(png) }
        if let text = board.string(forType: .string) { return .text(text) }
        return nil
    }

    static func write(_ item: Item, to board: NSPasteboard) -> Bool {
        board.clearContents()
        switch item {
        case .text(let text): return board.setString(text, forType: .string)
        case .png(let png): return board.setData(png, forType: .png)
        }
    }
    #endif
}
