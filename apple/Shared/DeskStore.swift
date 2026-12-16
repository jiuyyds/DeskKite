import SwiftUI
import VideoToolbox

enum Page: String, CaseIterable, Identifiable {
    case devices = "我的设备"
    case pairing = "临时协助"
    case settings = "设置"
    var id: Self { self }
    var icon: String {
        switch self {
        case .devices: return "desktopcomputer"
        case .pairing: return "link"
        case .settings: return "gearshape"
        }
    }
}

struct RemoteSession: Identifiable {
    let id = UUID()
    let name: String
    let url: URL
}

@MainActor
final class DeskStore: ObservableObject {
    @Published var page = Page.devices
    @Published var error: String?
    @Published private(set) var activity: String?
    @Published private(set) var account: Account?
    @Published private(set) var devices: [Device] = []
    @Published private(set) var pairing: Pairing?
    @Published private(set) var peer: String?
    @Published private(set) var remote: RemoteSession?
    @Published private(set) var deviceID = ""
    @Published private(set) var name: String
    @Published private(set) var localIP = ""
    @Published private(set) var networkIssue: String?
    @Published private(set) var sharing = false
    @Published var quality = Quality(rawValue: UserDefaults.standard.string(forKey: "quality") ?? "") ?? .auto {
        didSet { UserDefaults.standard.set(quality.rawValue, forKey: "quality") }
    }

    #if os(macOS)
    let host = MacHost()
    var controlled: Bool { host.controller != nil }
    #else
    var controlled: Bool { false }
    #endif

    private let mesh = DeskMesh.shared
    private var bootstrap: Bootstrap?
    private var refreshDate = Date.distantFuture
    private var remember = false
    private var restoring = true
    private var operation: Task<Void, Never>?
    private var generation = 0
    private var nextHeartbeat = Date.distantPast
    private var refreshTask: Task<Account, Error>?

    init() {
        #if os(macOS)
        let fallback = Host.current().localizedName ?? "Mac"
        #else
        let fallback = UIDevice.current.name
        #endif
        name = UserDefaults.standard.string(forKey: "deviceName") ?? fallback
    }

    func perform(_ title: String, _ work: @escaping @MainActor () async throws -> Void) {
        guard activity == nil else { return }
        error = nil
        activity = title
        generation += 1
        let id = generation
        operation = Task {
            defer {
                if generation == id { activity = nil; operation = nil }
            }
            do { try await work() }
            catch is CancellationError {}
            catch { if generation == id { self.error = error.localizedDescription } }
        }
    }

    func restore() {
        guard restoring else { return }
        restoring = false
        perform("正在恢复登录") {
            guard let token = try Keychain.load() else { return }
            do {
                let session: Account = try await Core.call("refresh", ["token": token])
                try await self.signIn(session, name: self.name, remember: true)
            } catch let failure as DeskError where failure.status == 401 {
                try Keychain.save(nil)
                throw failure
            }
        }
    }

    func signIn(_ session: Account, name: String, remember: Bool) async throws {
        self.remember = remember
        try Keychain.save(remember ? session.refreshToken : nil)
        let key = "device." + session.user.id
        deviceID = UserDefaults.standard.string(forKey: key) ?? UUID().uuidString.lowercased()
        UserDefaults.standard.set(deviceID, forKey: key)
        setName(name)
        account = session
        refreshDate = Date().addingTimeInterval(session.expiresIn - 60)
        page = .devices
        try await register()
    }

    private func setName(_ value: String) {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        name = String(trimmed.prefix(128))
        UserDefaults.standard.set(name, forKey: "deviceName")
    }

    // The server rotates a refresh token on every use. Share the in-flight
    // request with the heartbeat so a user action cannot consume it twice.
    private func accessToken() async throws -> String {
        guard let current = account else { throw DeskError("请先登录") }
        if refreshDate > Date() { return current.accessToken }
        if let refreshTask { return try await refreshTask.value.accessToken }
        let task = Task<Account, Error> {
            let result: Account = try await Core.call("refresh", ["token": current.refreshToken])
            guard self.account?.refreshToken == current.refreshToken else { throw CancellationError() }
            self.account = result
            self.refreshDate = Date().addingTimeInterval(result.expiresIn - 60)
            if self.remember { try Keychain.save(result.refreshToken) }
            return result
        }
        refreshTask = task
        defer { refreshTask = nil }
        do { return try await task.value.accessToken }
        catch let failure as DeskError where failure.status == 401 && account?.refreshToken == current.refreshToken {
            try await signOut(revoke: false)
            throw failure
        }
    }

    private func register() async throws {
        let token = try await accessToken()
        let id = deviceID
        let cidr: String = try await Core.call("address", ["id": id])
        let ip = String(cidr.prefix { $0 != "/" })
        let config: Bootstrap = try await Core.call("bootstrap", ["token": token])
        guard account?.accessToken == token, pairing == nil else { return }
        try await startNetwork(config.mesh, cidr, config.peers)
        let _: Device = try await Core.call("register_device", [
            "token": token, "id": id, "ip": ip, "name": name, "allow": sharing
        ])
        guard account?.accessToken == token, pairing == nil else { return }
        bootstrap = config
        localIP = ip
        nextHeartbeat = Date().addingTimeInterval(30)
        try await refresh()
    }

    private func startNetwork(_ config: MeshCredentials, _ cidr: String, _ peers: [String]) async throws {
        try await mesh.start(networkName: config.networkName, networkSecret: config.networkSecret,
                             hostname: name, ipv4CIDR: cidr, peers: peers)
    }

    func refresh() async throws {
        guard account != nil, pairing == nil else { return }
        guard bootstrap != nil else { return try await register() }
        let token = try await accessToken()
        let rows: [Device] = try await Core.call("devices", ["token": token])
        guard account?.accessToken == token, pairing == nil else { return }
        devices = rows.filter { $0.id != deviceID }.sorted { $0.lastSeenAt > $1.lastSeenAt }
        networkIssue = nil
    }

    func remove(_ device: Device) async throws {
        let _: Bool = try await Core.call("delete", ["token": try await accessToken(), "id": device.id])
        devices.removeAll { $0.id == device.id }
    }

    func update(name value: String) async throws {
        let trimmed = String(value.trimmingCharacters(in: .whitespacesAndNewlines).prefix(128))
        guard !trimmed.isEmpty else { throw DeskError("请输入设备名称") }
        let _: Device = try await Core.call("update", [
            "token": try await accessToken(), "id": deviceID, "name": trimmed, "allow": sharing
        ])
        setName(trimmed)
    }

    func signOut(revoke: Bool = true) async throws {
        let old = account
        let id = deviceID
        stopHost()
        #if os(macOS)
        host.clipboardEnabled = false
        #endif
        remote = nil
        account = nil
        devices = []
        bootstrap = nil
        localIP = ""
        deviceID = ""
        page = .devices
        networkIssue = nil
        await mesh.stop()
        if let old, revoke {
            Task { [name] in
                let _: Device? = try? await Core.call("update", [
                    "token": old.accessToken, "id": id,
                    "name": name, "allow": false
                ])
                let _: Bool? = try? await Core.call("logout", ["token": old.refreshToken])
            }
        }
        try Keychain.save(nil)
    }

    // Foreground only. Skip overlapping operations, ignore late status replies,
    // and enforce the local expiry independently from the next cloud response.
    func poll() async {
        while !Task.isCancelled {
            do {
                if let pair = pairing, activity == nil {
                    try await pollPairing(pair)
                } else if pairing == nil, account != nil, activity == nil, Date() >= nextHeartbeat {
                    nextHeartbeat = Date().addingTimeInterval(30)
                    let token = try await accessToken()
                    if bootstrap != nil {
                        let _: Bool = try await Core.call("heartbeat", [
                            "token": token, "id": deviceID, "ip": localIP
                        ])
                    }
                    if activity == nil, account?.accessToken == token { try await refresh() }
                }
            } catch is CancellationError { if Task.isCancelled { return } }
            catch {
                if account != nil || pairing != nil { networkIssue = error.localizedDescription }
            }
            try? await Task.sleep(for: .seconds(pairing == nil ? 2 : 3))
        }
    }

    private func pollPairing(_ pair: Pairing) async throws {
        do {
            let status: PairingStatus = try await Core.call("status", pair.parameters)
            guard pairing?.sessionToken == pair.sessionToken, status.code == pair.code else { return }
            if status.status == "destroyed" {
                endPairing()
                return
            }
            peer = pair.isHost ? status.controllerName : status.hostName
            networkIssue = nil
        } catch let failure as DeskError where [401, 403, 404].contains(failure.status ?? 0) {
            if pairing?.sessionToken == pair.sessionToken { endPairing() }
        }
    }

    func beginPairing(code: String?) async throws {
        guard !controlled, remote == nil, pairing == nil else { return }
        if sharing { stopHost(); try await update(name: name) }
        let session: Pairing
        if let code {
            guard let clean = Pairing.normalize(code) else { throw DeskError("请输入有效的六位配对码") }
            session = try await Core.call("join", ["code": clean, "name": name])
        } else {
            #if os(macOS)
            session = try await Core.call("create", ["name": name])
            #else
            throw DeskError("此设备仅支持主控")
            #endif
        }
        guard !controlled, !Task.isCancelled else {
            let _: PairingEnd? = try? await Core.call("destroy", session.parameters)
            try Task.checkCancellation()
            throw DeskError("请先断开正在进行的共享")
        }
        stopHost()
        pairing = session
        peer = session.peerName
        page = .pairing
        var joined = false
        do {
            try Task.checkCancellation()
            try await startNetwork(session.mesh, session.cidr, session.peers)
            joined = true
            try Task.checkCancellation()
            #if os(macOS)
            if session.isHost { try await startHost(session.mesh) }
            #endif
            try await pollPairing(session)
            if !session.isHost, pairing != nil { try await connectPairing() }
        } catch {
            if !joined || session.isHost || Task.isCancelled {
                if !Task.isCancelled { self.error = error.localizedDescription }
                endPairing()
            }
            throw error
        }
    }

    func connectPairing() async throws {
        guard let pair = pairing, !pair.isHost else { return }
        if Date().timeIntervalSince1970 >= pair.expiresAt { return endPairing() }
        try await connect(ip: pair.hostIp, name: pair.peerName ?? "远程设备", mesh: pair.mesh)
    }

    func endPairing() {
        guard let old = pairing else { return }
        generation += 1
        operation?.cancel()
        stopHost()
        remote = nil
        pairing = nil
        peer = nil
        networkIssue = nil
        let preceding = operation
        activity = "正在退出临时协助"
        operation = Task {
            async let deletion: PairingEnd? = try? Core.call("destroy", old.parameters)
            await mesh.stop()
            await preceding?.value
            if let bootstrap {
                do {
                    try await startNetwork(bootstrap.mesh, localIP + "/16", bootstrap.peers)
                } catch { self.bootstrap = nil; networkIssue = error.localizedDescription }
            }
            if await deletion == nil { error = "本机已断开，服务端未确认配对码销毁" }
            nextHeartbeat = .distantPast
            activity = nil
            operation = nil
        }
    }

    func connect(_ device: Device) async throws {
        guard !controlled else { throw DeskError("请先断开正在进行的共享") }
        guard let bootstrap, pairing == nil, let ip = device.virtualIp,
              device.canControl(myID: deviceID, now: Date().timeIntervalSince1970) else {
            throw DeskError("设备暂不可控，请刷新列表")
        }
        if sharing { stopHost(); try await update(name: name) }
        try await connect(ip: ip, name: device.deviceName, mesh: bootstrap.mesh)
    }

    private func connect(ip: String, name target: String, mesh config: MeshCredentials) async throws {
        guard !controlled, remote == nil, Device.isMeshAddress(ip), ip != localIP else {
            throw DeskError("当前设备不可连接")
        }
        stopHost()
        do {
            var ports = try await mesh.forward(to: ip)
            let plan: StreamPlan = try await Core.call("prepare", [
                "port": ports.gateway, "secret": config.networkSecret, "quality": quality.rawValue,
                "direct": ports.direct
            ])
            try Task.checkCancellation()
            if plan.streamPort != 48191 {
                ports = try await mesh.forward(to: ip, streamPort: plan.streamPort)
            }
            try Task.checkCancellation()
            let url = try plan.viewerURL(localPort: ports.stream, secret: config.networkSecret,
                                         name: name, quality: quality,
                                         hevc: VTIsHardwareDecodeSupported(kCMVideoCodecType_HEVC))
            remote = RemoteSession(name: target, url: url)
        } catch {
            await mesh.closeForwards()
            throw error
        }
    }

    func disconnect() {
        if pairing != nil { return endPairing() }
        remote = nil
        perform("正在断开") { await self.mesh.closeForwards() }
    }

    #if os(iOS)
    func background() {
        if pairing != nil { endPairing() }
        else if remote != nil { disconnect() }
        else { operation?.cancel() }
        nextHeartbeat = .distantPast
    }
    #endif

    func stopHost() {
        #if os(macOS)
        host.stop()
        if sharing { Task { await mesh.setHosting(false) } }
        #endif
        sharing = false
    }

    #if os(macOS)
    private func startHost(_ config: MeshCredentials) async throws {
        try await host.start(address: "127.0.0.1", secret: config.networkSecret, hostname: name)
        guard await mesh.setHosting(true, gatewayPort: host.gatewayPort, streamPort: host.streamPort) else {
            host.stop()
            throw DeskError("无法开启共享端口")
        }
        sharing = true
        if Task.isCancelled { stopHost(); throw CancellationError() }
    }

    func setSharing(_ enabled: Bool) async throws {
        guard pairing == nil, remote == nil else { return }
        if enabled {
            guard let bootstrap else { throw DeskError("尚未加入账号网络") }
            try await startHost(bootstrap.mesh)
        } else { stopHost() }
        do { try await update(name: name) }
        catch { stopHost(); throw error }
    }

    func stopSharing() {
        if pairing != nil { return endPairing() }
        stopHost()
        perform("正在关闭共享") { try await self.update(name: self.name) }
    }
    #endif
}
