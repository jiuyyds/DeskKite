import Foundation
import Network

struct PendingLAN: Decodable, Identifiable, Equatable {
    let requestId: String
    let controllerName: String
    let controllerIp: String
    let expiresAtMs: UInt64
    var id: String { requestId }
}

/// Physical listeners are independent of the loopback sockets forwarded by EasyTier.
/// No mesh peer may submit a LAN approval request through its local TCP forward.
@MainActor
final class LANHost {
    struct Route: Equatable {
        let local: String
        let remote: String
    }

    struct Reply: Decodable {
        let status: String
        let body: String
        let pending: PendingLAN?
    }

    typealias Port = HostServer.Port
    var onAccept: ((NWConnection, Port, Route) -> Void)?
    var onAvailability: ((Bool, String?) -> Void)?
    var onPending: ((PendingLAN?) -> Void)?
    private(set) var deviceID = ""
    private(set) var hostname = ""
    private(set) var pairingTag: String?
    private(set) var discoverable = false

    private let queue = DispatchQueue(label: "SteedDesk.LANHost")
    private let session = UUID().uuidString
    private var sockets = [String: [Port: NWListener]]()
    private var ready = Set<ObjectIdentifier>()
    private var failures = [String: String]()
    private var pending: PendingLAN?
    private(set) var approvedController: String?
    private var expiry: Task<Void, Never>?

    func configure(deviceID: String, addresses: [String], pairingTag: String?, discoverable: Bool, hostname: String) {
        let targets = Set(addresses.filter(ViewerEndpoint.isLANAddress))
        let visible = discoverable && pairingTag == nil
        if self.deviceID != deviceID || self.pairingTag != pairingTag ||
            self.discoverable != visible || !Set(sockets.keys).isSubset(of: targets) {
            revoke()
        }
        self.deviceID = deviceID
        self.hostname = hostname
        self.pairingTag = pairingTag
        self.discoverable = visible

        for address in sockets.keys where !targets.contains(address) { remove(address) }
        failures = failures.filter { targets.contains($0.key) }
        for address in targets where sockets[address] == nil {
            do {
                for port in Port.allCases { try listen(address, port) }
            } catch {
                fail(address, error)
            }
        }
        report()
    }

    func stop() {
        for address in sockets.keys { remove(address) }
        failures.removeAll()
        discoverable = false
        revoke()
        report()
    }

    private func remove(_ address: String) {
        guard let existing = sockets.removeValue(forKey: address) else { return }
        for listener in existing.values {
            ready.remove(ObjectIdentifier(listener))
            listener.cancel()
        }
    }

    private func fail(_ address: String, _ error: Error) {
        if available(address) { revoke() }
        remove(address)
        failures[address] = "无法在 \(address) 开启局域网共享。\(error.localizedDescription)"
        report()
    }

    private func available(_ address: String) -> Bool {
        guard let pair = sockets[address], pair.count == Port.allCases.count else { return false }
        return pair.values.allSatisfy { ready.contains(ObjectIdentifier($0)) }
    }

    private func report() {
        onAvailability?(sockets.keys.contains(where: available), failures.values.first)
    }

    private func listen(_ address: String, _ port: Port) throws {
        guard let ip = IPv4Address(address), let number = NWEndpoint.Port(rawValue: port.rawValue) else {
            throw HostError("局域网地址无效")
        }
        let tcp = NWProtocolTCP.Options()
        tcp.noDelay = true
        let parameters = NWParameters(tls: nil, tcp: tcp)
        parameters.allowLocalEndpointReuse = true
        parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(ip), port: number)
        let listener = try NWListener(using: parameters)
        sockets[address, default: [:]][port] = listener
        listener.stateUpdateHandler = { [weak self, weak listener] state in
            DispatchQueue.main.async { [weak self, weak listener] in
                guard let self, let listener, self.sockets[address]?[port] === listener else { return }
                switch state {
                case .ready:
                    self.ready.insert(ObjectIdentifier(listener))
                    if self.available(address) { self.failures.removeValue(forKey: address) }
                    self.report()
                case .failed(let error), .waiting(let error):
                    self.fail(address, error)
                default: break
                }
            }
        }
        listener.newConnectionHandler = { [weak self, weak listener] connection in
            // The source comes from the accepted socket, never a header or the request JSON.
            guard case .hostPort(.ipv4(let peer), _) = connection.endpoint else {
                connection.cancel()
                return
            }
            let remote = peer.rawValue.map(String.init).joined(separator: ".")
            let permitted: Bool? = try? Core.local("lan_peer", ["ip": remote])
            guard permitted == true else { connection.cancel(); return }
            DispatchQueue.main.async { [weak self, weak listener] in
                guard let self, let listener, self.sockets[address]?[port] === listener,
                      self.available(address), let accept = self.onAccept else {
                    connection.cancel()
                    return
                }
                accept(connection, port, Route(local: address, remote: remote))
            }
        }
        listener.start(queue: queue)
    }

    #if os(macOS)
    private func call<T: Decodable>(_ op: String, _ fields: [String: Any] = [:]) throws -> T {
        var input = fields
        input["op"] = op
        input["host"] = session
        return try Core.local("lan_consent", ["input": input])
    }

    func request(path: String, body: Data, source: String) throws -> Reply {
        guard discoverable, let payload = String(data: body, encoding: .utf8) else {
            throw HostError("无效的控制请求")
        }
        let result: Reply = try call("gateway", [
            "id": UUID().uuidString, "ip": source, "path": path, "body": payload
        ])
        updatePending(result.pending)
        return result
    }

    private func updatePending(_ request: PendingLAN?) {
        guard pending != request else { return }
        expiry?.cancel()
        expiry = nil
        pending = request
        onPending?(request)
        guard let request else { return }
        let deadline = Date(timeIntervalSince1970: Double(request.expiresAtMs) / 1000)
        expiry = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(max(0, deadline.timeIntervalSinceNow))) }
            catch { return }
            if self?.pending == request { self?.updatePending(nil) }
        }
    }

    func respond(_ id: String, approve: Bool) throws {
        guard discoverable, let pending, pending.requestId == id else { return }
        defer { updatePending(nil) }
        var fields: [String: Any] = ["id": id, "hostname": hostname, "device_id": deviceID]
        if approve {
            var random = SystemRandomNumberGenerator()
            fields["secret"] = (0..<24).map { _ in
                String(format: "%02x", UInt8.random(in: .min ... .max, using: &random))
            }.joined()
        }
        let _: Bool = try call("respond", fields)
        if approve { approvedController = pending.controllerName }
    }

    func accepts(_ secret: String, from ip: String) -> Bool {
        guard discoverable, secret.utf8.count == 48 else { return false }
        let result: Bool? = try? call("verify", ["ip": ip, "secret": secret])
        return result == true
    }
    #endif

    func revoke() {
        #if os(macOS)
        let _: Bool? = try? call("reset")
        approvedController = nil
        updatePending(nil)
        #endif
    }
}
