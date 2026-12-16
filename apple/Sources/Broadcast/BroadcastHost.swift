import Foundation
import ImageIO
import VideoToolbox

/// The capture owner (ScreenCaptureKit or the ReplayKit extension) owns the
/// entire temporary network. It never shares the app's account mesh or keys.
@MainActor
final class BroadcastHost {
    private let mesh = DeskMesh()
    private let deviceID = UUID().uuidString
    private var server: HostServer?
    private var pair: Pairing?
    private let video = BroadcastVideo()
    private var session: Task<Void, Never>?
    private var watchdog: Task<Void, Never>?
    private var expiresAt = Date.distantFuture
    let revocation = DispatchGroup()
    private var paused = false
    private(set) var state = BroadcastState.starting
    var onChange: ((BroadcastState) -> Void)?

    private func update(_ value: BroadcastState) {
        state = value
        onChange?(value)
    }

    func start(name: String) {
        guard session == nil else { return }
        let hostname = Pairing.screenShareName(name)
        video.onFailure = { [weak self] in self?.stop($0.localizedDescription) }
        session = Task { [weak self, revocation] in
            do {
                let result: Pairing = try await Core.call("create", ["name": hostname])
                guard let self, !Task.isCancelled else {
                    Self.destroy(result, pending: revocation)
                    return
                }
                self.pair = result
                try await self.open(result, name: hostname)
                try await self.monitor(result, name: hostname)
            } catch {
                if !Task.isCancelled { self?.stop(error.localizedDescription) }
            }
        }
        update(.starting)
    }

    private func open(_ pair: Pairing, name: String) async throws {
        expiresAt = Date(timeIntervalSince1970: pair.expiresAt)
        guard pair.isHost, Pairing.normalize(pair.code) != nil, expiresAt > Date(),
              let viewerIP = pair.controllerIp, Device.isMeshAddress(viewerIP) else {
            throw HostError("配对信息无效，请重新共享")
        }
        let server = try HostServer(address: "127.0.0.1", secret: pair.mesh.networkSecret,
                                    hostname: name, viewOnly: true)
        self.server = server
        server.onConnect = { [weak self] viewer, options in self?.connected(viewer, options) }
        server.onCommand = { [weak self] in self?.video.handle($0) }
        server.onFailure = { [weak self] in self?.stop($0.localizedDescription) }
        server.onDisconnect = { [weak self] in self?.stop("对方已断开连接") }
        try await server.start()
        try Task.checkCancellation()
        let addresses: [String] = try Core.local("lan_ips", [:])
        var lanOnly = false
        do {
            try await mesh.start(networkName: pair.mesh.networkName, networkSecret: pair.mesh.networkSecret,
                                 hostname: name, ipv4CIDR: pair.cidr, peers: pair.peers, directOnly: true)
            try Task.checkCancellation()
            guard await mesh.setHosting(true, gatewayPort: server.gatewayPort, streamPort: server.streamPort)
            else { throw HostError("无法开启 P2P 共享端口") }
        } catch {
            try Task.checkCancellation()
            guard !addresses.isEmpty else { throw error }
            lanOnly = true
        }
        try Task.checkCancellation()
        server.configureLAN(deviceID: deviceID, addresses: addresses, pairingTag: pair.pairingCodeTag,
                            discoverable: false, hostname: name)
        update(.waiting(code: pair.code, until: expiresAt, lanOnly: lanOnly))
        // Neither a blocked status request nor a suspended UI may extend access.
        watchdog = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                if Date() >= self.expiresAt { return self.stop("配对码已过期") }
                if case .sharing = self.state, self.server?.streamIsLAN == false,
                   !(await self.mesh.hasDirectRoute(to: viewerIP)) {
                    return self.stop("P2P 直连已断开，屏幕共享已停止")
                }
                try? await Task.sleep(for: .seconds(1))
            }
        }
    }

    private func monitor(_ pair: Pairing, name: String) async throws {
        while !Task.isCancelled {
            do {
                let status: PairingStatus = try await Core.call("status", pair.parameters)
                try Task.checkCancellation()
                guard status.code == pair.code, !["destroyed", "expired"].contains(status.status) else {
                    return stop("临时协助已结束")
                }
            } catch let error as DeskError where error.code == "NETWORK_ERROR" {
                // Temporary API outages do not change the local expiration date.
            }
            try await Task.sleep(for: .seconds(3))
            let ips: [String] = try Core.local("lan_ips", [:])
            server?.configureLAN(deviceID: deviceID, addresses: ips, pairingTag: pair.pairingCodeTag,
                                 discoverable: false, hostname: name)
        }
    }

    private func connected(_ viewer: String, _ options: HostOptions) {
        guard case .waiting = state, let server, options.viewOnly, Date() < expiresAt else {
            return stop("当前共享不可用")
        }
        update(.sharing(viewer: viewer, until: expiresAt, lan: server.streamIsLAN))
        video.connect(server: server, options: options)
    }

    func push(_ sample: CMSampleBuffer, orientation: CGImagePropertyOrientation) {
        guard !paused, Date() < expiresAt, let image = sample.imageBuffer else { return }
        video.push(image, orientation: orientation, timestamp: DispatchTime.now().uptimeNanoseconds / 1_000)
    }

    func pause(_ value: Bool) {
        guard paused != value else { return }
        paused = value
        if paused { video.clearFrame() }
    }

    func stop(_ message: String = "屏幕共享已结束") {
        guard session != nil else { return }
        session?.cancel()
        session = nil
        watchdog?.cancel()
        watchdog = nil
        video.stop()
        server?.onDisconnect = nil
        server?.stop()
        server = nil
        Task { [mesh] in await mesh.stop() }
        if let pair { Self.destroy(pair, pending: revocation) }
        pair = nil
        update(.ended(message))
    }

    private static func destroy(_ pair: Pairing, pending: DispatchGroup) {
        pending.enter()
        Task.detached {
            defer { pending.leave() }
            let _: PairingEnd? = try? await Core.call("destroy", pair.parameters)
        }
    }
}
