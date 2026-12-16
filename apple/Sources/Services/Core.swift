import Foundation

struct DeskError: LocalizedError {
    let message: String
    let status: Int?
    let code: String?

    init(_ message: String, status: Int? = nil, code: String? = nil) {
        self.message = message
        self.status = status
        self.code = code
    }

    var errorDescription: String? {
        switch code {
        case "INVALID_REFRESH_TOKEN", "UNAUTHORIZED": return "登录已过期，请重新登录"
        case "INVALID_OTP": return "验证码有误或已过期"
        case "INVALID_CREDENTIALS": return "邮箱或密码有误"
        case "EMAIL_EXISTS": return "邮箱已注册，请直接登录"
        default: return message
        }
    }
}

enum Core {
    private struct Reply<T: Decodable>: Decodable {
        let value: T?
        let error: String?
        let status: Int?
        let code: String?
    }

    static func call<T: Decodable>(_ action: String, _ fields: [String: Any]) async throws -> T {
        let input = try encode(action, fields)
        return try await withCheckedThrowingContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                continuation.resume(with: Result { try invoke(input) })
            }
        }
    }

    /// Only for local operations that never wait for network I/O.
    static func local<T: Decodable>(_ action: String, _ fields: [String: Any]) throws -> T {
        try invoke(encode(action, fields))
    }

    private static func encode(_ action: String, _ fields: [String: Any]) throws -> Data {
        var payload = fields
        payload["action"] = action
        return try JSONSerialization.data(withJSONObject: payload)
    }

    private static func invoke<T: Decodable>(_ input: Data) throws -> T {
        let reply = String(decoding: input, as: UTF8.self).withCString { desk_call($0) }
        defer { desk_free(reply) }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        do {
            let result = try decoder.decode(Reply<T>.self, from: Data(bytes: reply, count: strlen(reply)))
            guard let value = result.value else {
                throw DeskError(result.error ?? "服务返回空数据", status: result.status, code: result.code)
            }
            return value
        } catch is DecodingError {
            throw DeskError("服务返回的数据格式有误")
        }
    }
}

struct Account: Decodable {
    struct User: Decodable {
        let id: String
        let email: String
    }
    let user: User
    let accessToken: String
    let refreshToken: String
    let expiresIn: TimeInterval
}

struct OTP: Decodable {
    let retryAfter: Int
    let devCode: String?
}

struct Device: Decodable, Identifiable {
    let id: String
    let deviceName: String
    let os: String
    let virtualIp: String?
    let allowRemote: Bool
    let lastSeenAt: TimeInterval
    var lanIps: [String]?

    var isIOS: Bool { os.lowercased() == "ios" }
    func isOnline(at now: TimeInterval) -> Bool { now - lastSeenAt <= 90 }

    func canControl(myID: String, now: TimeInterval, lan: LANTarget? = nil) -> Bool {
        guard id != myID, !isIOS else { return false }
        if let peer = lan?.peer { return peer.allowRemote && !peer.busy }
        return allowRemote && isOnline(at: now) &&
            (Self.isMeshAddress(virtualIp ?? "") || lan?.ips.isEmpty == false)
    }

    static func isMeshAddress(_ ip: String) -> Bool {
        let parts = ip.components(separatedBy: ".")
        return ip != "10.144.0.0" && ip != "10.144.255.255"
            && parts.count == 4 && parts[0] == "10" && parts[1] == "144"
            && parts.suffix(2).allSatisfy { UInt8($0).map(String.init) == $0 }
    }
}

struct MeshCredentials: Decodable {
    let networkName: String
    let networkSecret: String
}

struct Bootstrap: Decodable {
    let mesh: MeshCredentials
    let peers: [String]
}

struct Pairing: Decodable {
    let code: String
    let role: String
    let sessionToken: String
    let cidr: String
    let hostIp: String
    var controllerIp: String?
    var hostLanIps: [String]
    let pairingCodeTag: String
    let expiresAt: TimeInterval
    let peerName: String?
    let mesh: MeshCredentials
    let peers: [String]

    var isHost: Bool { role == "host" }
    // The pairing API only conveys a host name, not a capability list. This
    // hint can restrict an older desktop connection, never grant control.
    // The broadcast host always enforces view-only and direct-only itself.
    private static let screenPrefix = "iOS 屏幕共享 · "
    static func screenShareName(_ name: String) -> String {
        String((screenPrefix + name).prefix(128))
    }
    static func isScreenShare(_ name: String?) -> Bool { name?.hasPrefix(screenPrefix) == true }
    var screenShare: Bool { !isHost && Self.isScreenShare(peerName) }
    var ip: String { String(cidr.prefix { $0 != "/" }) }
    var parameters: [String: String] { ["code": code, "token": sessionToken, "ip": ip] }

    static func normalize(_ text: String) -> String? {
        let raw = text.filter { !$0.isWhitespace }
        guard raw.count == 6, raw.allSatisfy(\.isASCII) else { return nil }
        let code = raw.uppercased()
        return code.allSatisfy { "23456789ABCDEFGHJKLMNPQRSTUVWXYZ".contains($0) } ? code : nil
    }
}

struct PairingStatus: Decodable {
    let status: String
    let code: String
    let hostName: String
    let controllerName: String?
    let hostLanIps: [String]
}

struct PairingEnd: Decodable { let status: String }

enum Quality: String, CaseIterable {
    case auto, lan, ultra, high, balanced, smooth

    var title: String {
        switch self {
        case .auto: return "自动"
        case .lan: return "局域网超清 · 35 Mbps"
        case .ultra: return "原画 · 60 fps"
        case .high: return "高清 · 60 fps"
        case .balanced: return "均衡 · 1080p"
        case .smooth: return "流畅 · 720p"
        }
    }
}

struct StreamPlan: Decodable {
    struct Tier: Decodable {
        let width: Int
        let height: Int
        let fps: Int
        let bitrateKbps: Int
    }
    let streamPort: UInt16
    let tier: Tier
    var route: String?
    var targetIp: String?
    var rttMs: Double?

    func viewerURL(localPort: UInt16? = nil, secret: String, name: String, quality: Quality,
                   hevc: Bool, viewOnly: Bool = false) throws -> URL {
        var parts = URLComponents()
        parts.scheme = "ws"
        if route == "lan", let targetIp, ViewerEndpoint.isLANAddress(targetIp), streamPort > 0, localPort == nil {
            parts.host = targetIp
            parts.port = Int(streamPort)
        } else if route != "lan", targetIp == nil, let localPort, localPort > 0 {
            parts.host = "127.0.0.1"
            parts.port = Int(localPort)
        } else {
            throw DeskError("串流地址与连接方式不符")
        }
        parts.path = "/stream"
        parts.queryItems = [
            .init(name: "secret", value: secret),
            .init(name: "controller", value: name),
            .init(name: "width", value: String(tier.width)),
            .init(name: "height", value: String(tier.height)),
            .init(name: "fps", value: String(tier.fps)),
            .init(name: "bitrate", value: String(tier.bitrateKbps)),
            .init(name: "codecs", value: hevc ? "hevc,h264" : "h264"),
            .init(name: "abr", value: quality == .auto ? "1" : "0")
        ]
        if let route { parts.queryItems?.append(.init(name: "route", value: route)) }
        if let rttMs { parts.queryItems?.append(.init(name: "rtt_ms", value: String(rttMs))) }
        if viewOnly { parts.queryItems?.append(.init(name: "view_only", value: "1")) }
        // The Windows query parser uses form encoding and treats a raw '+' as a space.
        parts.percentEncodedQuery = parts.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        guard let url = parts.url else { throw DeskError("无法生成串流地址") }
        return url
    }
}
