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
        var payload = fields
        payload["action"] = action
        let input = try JSONSerialization.data(withJSONObject: payload)
        return try await withCheckedThrowingContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                let reply = String(decoding: input, as: UTF8.self).withCString { desk_call($0) }
                defer { desk_free(reply) }
                let decoder = JSONDecoder()
                decoder.keyDecodingStrategy = .convertFromSnakeCase
                do {
                    let result = try decoder.decode(Reply<T>.self, from: Data(bytes: reply, count: strlen(reply)))
                    guard let value = result.value else {
                        throw DeskError(result.error ?? "服务返回空数据", status: result.status, code: result.code)
                    }
                    continuation.resume(returning: value)
                } catch is DecodingError {
                    continuation.resume(throwing: DeskError("服务返回的数据格式有误"))
                } catch {
                    continuation.resume(throwing: error)
                }
            }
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

    func isOnline(at now: TimeInterval) -> Bool { now - lastSeenAt <= 90 }

    func canControl(myID: String, now: TimeInterval) -> Bool {
        id != myID && allowRemote && isOnline(at: now) && Self.isMeshAddress(virtualIp ?? "")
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
    let expiresAt: TimeInterval
    let peerName: String?
    let mesh: MeshCredentials
    let peers: [String]

    var isHost: Bool { role == "host" }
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
}

struct PairingEnd: Decodable { let status: String }

enum Quality: String, CaseIterable {
    case auto, ultra, high, balanced, smooth

    var title: String {
        switch self {
        case .auto: return "自动"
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

    func viewerURL(localPort: UInt16, secret: String, name: String, quality: Quality, hevc: Bool) throws -> URL {
        var parts = URLComponents()
        parts.scheme = "ws"
        parts.host = "127.0.0.1"
        parts.port = Int(localPort)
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
        // The Windows query parser uses form encoding and treats a raw '+' as a space.
        parts.percentEncodedQuery = parts.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        guard let url = parts.url else { throw DeskError("无法生成串流地址") }
        return url
    }
}
