import Foundation

struct LANPeer: Decodable, Identifiable, Equatable {
    let deviceId: String
    let deviceName: String
    let os: String
    let lanIp: String
    let gatewayPort: UInt16
    let allowRemote: Bool
    let busy: Bool
    let sameAccount: Bool
    let discoverable: Bool
    let pairingCodeTag: String?

    var id: String { deviceId }
    var title: String { deviceName.isEmpty ? lanIp : deviceName }
}

struct LANState: Decodable, Equatable {
    var localIps: [String]
    var peers: [LANPeer]
    var issue: String?

    static let empty = LANState(localIps: [], peers: [])

    func nearby(excluding devices: [Device]) -> [LANPeer] {
        let known = Set(devices.map(\.id))
        return peers.filter { $0.discoverable && !$0.sameAccount && !known.contains($0.id) }
    }

    func target(for device: Device) -> LANTarget {
        let peer = peers.first { $0.sameAccount && $0.deviceId == device.id && $0.pairingCodeTag == nil }
        return LANTarget(peer: peer, cloud: device.lanIps ?? [], local: localIps, deviceID: device.id)
    }

    func target(for pairing: Pairing) -> LANTarget {
        let peer = peers.first { $0.pairingCodeTag == pairing.pairingCodeTag }
        return LANTarget(peer: peer, cloud: pairing.hostLanIps, local: localIps, pairingCode: pairing.code)
    }
}

struct LANTarget {
    let peer: LANPeer?
    let ips: [String]
    let deviceID: String?
    let pairingCode: String?
    var gatewayPort: UInt16 { peer?.gatewayPort ?? 48190 }

    init(peer: LANPeer?, cloud: [String], local: [String], deviceID: String? = nil, pairingCode: String? = nil) {
        self.peer = peer
        self.deviceID = deviceID
        self.pairingCode = pairingCode
        var seen = Set(local)
        ips = ([peer?.lanIp].compactMap { $0 } + cloud).filter {
            ViewerEndpoint.isLANAddress($0) && seen.insert($0).inserted
        }
    }

    /// The bridge rechecks physical network membership before probing any candidate.
    func prepare(secret: String, quality: Quality) async throws -> StreamPlan? {
        guard !ips.isEmpty else { return nil }
        struct Probe: Decodable {
            let reachable: Bool
            let plan: StreamPlan?
        }
        var input: [String: Any] = ["ips": ips, "port": gatewayPort, "secret": secret, "quality": quality.rawValue]
        input["device_id"] = deviceID
        input["pairing_code"] = pairingCode
        let result: Probe = try await Core.call("prepare_lan", input)
        guard result.reachable else { return nil }
        guard let plan = result.plan, let ip = plan.targetIp, ips.contains(ip), plan.route == "lan" else {
            throw DeskError("局域网目标与请求不符")
        }
        return plan
    }
}

struct LANInvitation {
    struct Grant {
        let deviceID: String
        let hostName: String
        let secret: String
    }

    private struct Submission: Decodable {
        let requestId: String
        let expiresInMs: Int
    }

    private struct Decision: Decodable {
        let status: String
        let deviceId: String?
        let sessionSecret: String?
        let hostName: String?
        let reason: String?
    }

    let peer: LANPeer?
    let ip: String
    var title: String { peer?.title ?? ip }

    func request(name: String, deviceID: String) async throws -> Grant {
        let port = peer?.gatewayPort ?? 48190
        let submission: Submission = try await Core.call("lan_request", [
            "ip": ip, "port": port, "name": name, "device_id": deviceID
        ])
        let fields: [String: Any] = ["ip": ip, "port": port, "request_id": submission.requestId]
        let deadline = ContinuousClock.now + .milliseconds(min(45_000, submission.expiresInMs))
        do {
            while ContinuousClock.now < deadline {
                try await Task.sleep(for: .milliseconds(800))
                let decision: Decision = try await Core.call("lan_poll", fields)
                try Task.checkCancellation()
                switch decision.status {
                case "pending": continue
                case "approved":
                    guard let id = decision.deviceId, !id.isEmpty, peer == nil || peer?.deviceId == id,
                          let secret = decision.sessionSecret, !secret.isEmpty else {
                        throw DeskError("局域网授权信息与请求不符")
                    }
                    return Grant(deviceID: id, hostName: decision.hostName ?? title, secret: secret)
                case "rejected": throw DeskError(decision.reason ?? "对方已拒绝请求")
                default: throw DeskError("局域网请求已过期")
                }
            }
            throw DeskError("等待对方确认超时")
        } catch {
            let _: Bool? = try? await Core.call("lan_cancel", fields)
            if Task.isCancelled { throw CancellationError() }
            throw error
        }
    }
}
