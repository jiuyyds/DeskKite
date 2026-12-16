import CryptoKit
import Foundation

struct HostError: LocalizedError {
    let errorDescription: String?
    init(_ message: String) { errorDescription = message }
}

// Field names and limits follow core/src/protocol/{control,scale,abr}.rs.
struct HostOptions: Equatable {
    var width = 0
    var height = 0
    var fps = 60
    var bitrate = 10_000
    var automatic = true
    var hevc = false
    let windowsController: Bool
    let viewOnly: Bool

    init(_ query: [String: String], userAgent: String = "", forceViewOnly: Bool = false) {
        // Older Windows viewers connect from WebView2 without controller_os.
        windowsController = query["controller_os"].map { $0.lowercased() == "windows" }
            ?? userAgent.localizedCaseInsensitiveContains("Windows NT")
        viewOnly = forceViewOnly || ["1", "true"].contains(query["view_only"]?.lowercased())
        if let value = query["width"].flatMap(UInt32.init) { width = Int(value) }
        if let value = query["height"].flatMap(UInt32.init) { height = Int(value) }
        if let value = query["fps"].flatMap(UInt32.init) { fps = Int(value) }
        if let value = query["bitrate"].flatMap(UInt32.init) { bitrate = Int(value) }
        automatic = !["0", "false"].contains(query["abr"]?.lowercased())
        hevc = query["codecs"]?.lowercased().split(separator: ",").contains {
            $0.trimmingCharacters(in: .whitespaces) == "hevc"
        } == true
        clamp()
    }

    // WebView2 already draws the local pointer in absolute control mode.
    func showsCursor(inputAllowed: Bool, pointerLocked: Bool) -> Bool {
        !windowsController || viewOnly || !inputAllowed || pointerLocked
    }

    mutating func update(_ command: HostCommand) {
        if let value = command.max_width { width = Int(value) }
        if let value = command.max_height { height = Int(value) }
        if let value = command.fps { fps = Int(value) }
        if let value = command.bitrate_kbps { bitrate = Int(value) }
        if let value = command.auto_abr { automatic = value }
        clamp()
    }

    // Follow core/src/protocol/abr.rs for LAN streams while retaining the
    // existing 16 Mbps ceiling on slower automatic profiles.
    var highBandwidth: Bool { bitrate >= 25_000 }

    func nextBitrate(_ current: Int, congested: Bool) -> Int {
        guard automatic else { return bitrate }
        if highBandwidth {
            return congested ? max(8_000, current * 85 / 100) : min(65_000, current * 118 / 100 + 500)
        }
        return congested ? max(400, current * 72 / 100) : min(max(bitrate, 16_000), current * 112 / 100 + 150)
    }

    private mutating func clamp() {
        if width > 0 { width = min(7680, max(640, width)) }
        if height > 0 { height = min(4320, max(360, height)) }
        fps = min(120, max(10, fps))
        bitrate = min(50_000, max(400, bitrate))
    }

    func size(width w: Int, height h: Int) -> (width: Int, height: Int) {
        let capped = width > 0 && height > 0
        // Keep the H.264 session within the 4K hardware encoder limit.
        let mw = capped ? min(4096, width) : 4096
        let mh = capped ? min(4096, height) : 4096
        let scale = min(1, Double(mw) / Double(w), Double(mh) / Double(h),
                        sqrt((4096.0 * 2160) / (Double(w) * Double(h))))
        func even(_ n: Int) -> Int { max(2, Int((Double(n) * scale).rounded()) & ~1) }
        return (even(w), even(h))
    }
}

struct HostCommand: Decodable {
    let type: String
    let ts_ms: UInt64?
    let decode_queue: UInt32?
    let max_width, max_height, fps, bitrate_kbps: UInt32?
    let auto_abr: Bool?
    private(set) var pointer_locked: Bool?

    // A quality update can also carry cursor state. Keep only the video options for viewers.
    static func decode(_ data: Data, viewOnly: Bool) -> HostCommand? {
        guard var command = try? JSONDecoder().decode(Self.self, from: data) else { return nil }
        if viewOnly {
            switch command.type {
            case "pong", "client_stats", "config", "request_keyframe", "fallback_h264":
                command.pointer_locked = nil
            default: return nil
            }
        }
        return command
    }
}

struct HostRequest {
    let method: String
    let path: String
    let query: [String: String]
    let headers: [String: String]
    let bodyLength: Int

    init(_ head: Data) throws {
        let invalid = HostError("无效的 HTTP 请求")
        let lines = String(decoding: head, as: UTF8.self).components(separatedBy: "\r\n")
        let parts = lines[0].split(separator: " ")
        guard parts.count == 3, parts[2] == "HTTP/1.1", parts[1].hasPrefix("/") else { throw invalid }
        method = String(parts[0])
        let target = parts[1].split(separator: "?", maxSplits: 1)
        path = String(target[0])
        var values = [String: String]()
        if target.count == 2 {
            for item in target[1].split(separator: "&") {
                let pair = item.split(separator: "=", maxSplits: 1)
                if pair.count == 2 {
                    let encoded = pair[1].replacingOccurrences(of: "+", with: " ")
                    values[String(pair[0])] = encoded.removingPercentEncoding
                }
            }
        }
        query = values
        var fields = [String: String]()
        for line in lines.dropFirst() {
            guard let separator = line.firstIndex(of: ":") else { throw invalid }
            let name = line[..<separator].lowercased()
            let value = line[line.index(after: separator)...].trimmingCharacters(in: .whitespaces)
            if fields[name] != nil && ["content-length", "x-freedesk-secret", "sec-websocket-key"].contains(name) {
                throw invalid
            }
            fields[name] = value
        }
        // Only the bandwidth probe needs a large body on the unauthenticated gateway.
        let limit = path == "/probe/burst" && method == "POST" ? 4 * 1024 * 1024 : 4096
        guard fields["transfer-encoding"] == nil, let length = Int(fields["content-length"] ?? "0"),
              (0...limit).contains(length) else { throw invalid }
        headers = fields
        bodyLength = length
    }

    var upgrade: Data? {
        guard method == "GET", ["/stream", "/clipboard"].contains(path), bodyLength == 0,
              headers["upgrade"]?.lowercased() == "websocket",
              headers["connection"]?.lowercased().split(separator: ",").contains(where: {
                  $0.trimmingCharacters(in: .whitespaces) == "upgrade"
              }) == true,
              headers["sec-websocket-version"] == "13",
              let key = headers["sec-websocket-key"], Data(base64Encoded: key)?.count == 16 else { return nil }
        // RFC 6455 requires SHA-1 for Sec-WebSocket-Accept. Authentication is checked separately.
        let nonce = Data((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").utf8)
        let accept = Data(Insecure.SHA1.hash(data: nonce)).base64EncodedString()
        return Data(("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
                     "Sec-WebSocket-Accept: \(accept)\r\n\r\n").utf8)
    }
}

/// NWProtocolWebSocket hides the request URI, which carries the SteedDesk session key.
/// Only the separate, authenticated clipboard may raise the small default frame limit.
struct HostWebSocket {
    var buffer = Data()
    var limit = 16_384
    private var fragment = Data()
    private var initialOpcode: UInt8?

    mutating func next() throws -> (opcode: UInt8, payload: Data)? {
        let invalid = HostError("无效的 WebSocket 帧")
        while buffer.count >= 2 {
            let i = buffer.startIndex
            let first = buffer[i], second = buffer[i + 1]
            let final = first & 0x80 != 0
            let opcode = first & 0x0f
            guard first & 0x70 == 0, second & 0x80 != 0,
                  [0, 1, 2, 8, 9, 10].contains(opcode),
                  opcode < 8 || final else { throw invalid }
            var header = 2
            var length = Int(second & 0x7f)
            guard opcode < 8 || length <= 125 else { throw invalid }
            if length == 126 {
                guard buffer.count >= 4 else { return nil }
                length = Int(buffer[i + 2]) << 8 | Int(buffer[i + 3])
                guard length >= 126 else { throw invalid }
                header += 2
            } else if length == 127 {
                guard limit > 65535 else { throw invalid }
                guard buffer.count >= 10 else { return nil }
                let size = buffer.withUnsafeBytes { UInt64(bigEndian: $0.loadUnaligned(fromByteOffset: 2, as: UInt64.self)) }
                guard size > 65535, size <= UInt64(limit) else { throw invalid }
                length = Int(size)
                header += 8
            }
            guard fragment.count + length <= limit else { throw invalid }
            let start = i + header + 4
            guard buffer.endIndex >= start + length else { return nil }
            var payload = Data(buffer[start..<(start + length)])
            let mask = Array(buffer[(i + header)..<start])
            payload.withUnsafeMutableBytes { (bytes: UnsafeMutableRawBufferPointer) in
                for n in 0..<length { bytes[n] ^= mask[n % 4] }
            }
            buffer.removeFirst(header + 4 + length)
            if opcode >= 8 { return (opcode, payload) }
            guard (opcode == 0) == (initialOpcode != nil) else { throw invalid }
            if final, opcode != 0 { return (opcode, payload) }
            if opcode != 0 { initialOpcode = opcode }
            fragment.append(payload)
            if final {
                defer { fragment = Data(); initialOpcode = nil }
                return (initialOpcode!, fragment)
            }
        }
        return nil
    }

    static func encode(opcode: UInt8, payload: Data) -> Data {
        var frame = Data(capacity: payload.count + 10)
        frame.append(0x80 | opcode)
        if payload.count < 126 {
            frame.append(UInt8(payload.count))
        } else if payload.count <= 65535 {
            frame.append(126)
            withUnsafeBytes(of: UInt16(payload.count).bigEndian) { frame.append(contentsOf: $0) }
        } else {
            frame.append(127)
            withUnsafeBytes(of: UInt64(payload.count).bigEndian) { frame.append(contentsOf: $0) }
        }
        frame.append(payload)
        return frame
    }
}
