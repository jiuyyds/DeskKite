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
    var requiresApproval = false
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
    @Published private(set) var lan = LANState.empty
    @Published private(set) var scanningLAN = false
    @Published private(set) var waitingLAN = false
    @Published var preferLAN = UserDefaults.standard.object(forKey: "preferLAN") as? Bool ?? true {
        didSet { UserDefaults.standard.set(preferLAN, forKey: "preferLAN") }
    }
    var directRoutes: LANState? { preferLAN ? lan : nil }
    @Published var lanDiscoverable = UserDefaults.standard.object(forKey: "lanDiscoverable") as? Bool ?? true {
        didSet {
            UserDefaults.standard.set(lanDiscoverable, forKey: "lanDiscoverable")
            #if os(macOS)
            configureLANHost()
            #endif
        }
    }
    private let guestID = UUID().uuidString.lowercased()
    private var lanID: String { deviceID.isEmpty ? guestID : deviceID }
    private var visibleOnLAN: Bool { pairing == nil && (account == nil || lanDiscoverable) }
    @Published var quality = Quality(rawValue: UserDefaults.standard.string(forKey: "quality") ?? "") ?? .auto {
        didSet { UserDefaults.standard.set(quality.rawValue, forKey: "quality") }
    }

    #if os(macOS)
    let host = MacHost()
    @Published private(set) var controlled = false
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
    private var needsSharingSync = false
    private var meshIssue: String?
    private var refreshTask: Task<Account, Error>?

    init() {
        #if os(macOS)
        let fallback = Host.current().localizedName ?? "Mac"
        #else
        let fallback = UIDevice.current.name
        #endif
        name = UserDefaults.standard.string(forKey: "deviceName") ?? fallback
        #if os(macOS)
        host.$controller.map { $0 != nil }.assign(to: &$controlled)
        #endif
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
        stopHost()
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

    private func startNetwork(_ config: MeshCredentials, _ cidr: String, _ peers: [String],
                              directOnly: Bool = false) async throws {
        meshIssue = nil
        do {
            try await mesh.start(networkName: config.networkName, networkSecret: config.networkSecret,
                                 hostname: name, ipv4CIDR: cidr, peers: peers, directOnly: directOnly)
        } catch {
            guard !lan.localIps.isEmpty, preferLAN || pairing?.isHost == true else { throw error }
            meshIssue = "虚拟网络未启动，当前仅支持局域网直连"
        }
        networkIssue = meshIssue
    }

    func refresh() async throws {
        guard account != nil, pairing == nil else { return }
        guard bootstrap != nil else { return try await register() }
        let token = try await accessToken()
        let rows: [Device] = try await Core.call("devices", ["token": token])
        guard account?.accessToken == token, pairing == nil else { return }
        devices = rows.filter { $0.id != deviceID }.sorted { $0.lastSeenAt > $1.lastSeenAt }
        networkIssue = meshIssue
    }

    func remove(_ device: Device) async throws {
        let _: Bool = try await Core.call("delete", ["token": try await accessToken(), "id": device.id])
        devices.removeAll { $0.id == device.id }
    }

    func update(name value: String) async throws {
        let trimmed = String(value.trimmingCharacters(in: .whitespacesAndNewlines).prefix(128))
        guard !trimmed.isEmpty else { throw DeskError("请输入设备名称") }
        let id = deviceID
        let allow = sharing
        let _: Device = try await Core.call("update", [
            "token": try await accessToken(), "id": id, "name": trimmed, "allow": allow
        ])
        guard id == deviceID else { return }
        needsSharingSync = sharing != allow
        setName(trimmed)
        #if os(macOS)
        configureLANHost()
        #endif
    }

    func signOut(revoke: Bool = true) async throws {
        let old = account
        let id = deviceID
        stopHost()
        remote = nil
        account = nil
        needsSharingSync = false
        meshIssue = nil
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
                        if needsSharingSync, activity == nil, account?.accessToken == token, pairing == nil {
                            try await update(name: name)
                        }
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
            if !pair.isHost { pairing?.hostLanIps = status.hostLanIps }
            networkIssue = meshIssue
        } catch let failure as DeskError where [401, 403, 404].contains(failure.status ?? 0) {
            if pairing?.sessionToken == pair.sessionToken { endPairing() }
        }
    }

    func beginPairing(code: String?) async throws {
        guard !controlled, remote == nil, pairing == nil else { return }
        if sharing {
            stopHost()
            if account != nil { try await update(name: name) }
        }
        let session: Pairing
        if let code {
            guard let clean = Pairing.normalize(code) else { throw DeskError("请输入有效的六位配对码") }
            session = try await Core.call("join", ["code": clean, "name": name])
        } else {
            #if os(macOS)
            session = try await Core.call("create", ["name": name])
            #else
            throw DeskError("请从「共享本机屏幕」发起系统广播")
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
            try await startNetwork(session.mesh, session.cidr, session.peers, directOnly: session.screenShare)
            joined = true
            try Task.checkCancellation()
            #if os(macOS)
            if session.isHost { try await startHost(session.mesh) }
            #endif
            do { try await pollPairing(session) }
            catch let error as DeskError where error.code == "NETWORK_ERROR" &&
                (session.isHost || directRoutes?.target(for: session).ips.isEmpty == false) {
                networkIssue = error.localizedDescription
            }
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
        try await connect(ip: pair.hostIp, name: pair.peerName ?? "远程设备",
                          secret: pair.mesh.networkSecret, target: directRoutes?.target(for: pair),
                          viewOnly: pair.screenShare)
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

    // Discovery must keep ticking during cloud timeouts and while waiting for approval.
    func pollLAN() async {
        defer {
            let _: Bool? = try? Core.local("lan_stop", [:])
            lan = .empty
            scanningLAN = false
        }
        var scanned = false
        while !Task.isCancelled {
            if account != nil || page == .pairing || sharing {
                let id = lanID
                let scan = scanningLAN && !scanned
                var config: [String: Any] = [
                    "device_id": id, "name": name, "busy": controlled || remote != nil,
                    "allow_remote": false, "discoverable": visibleOnLAN, "scan": scan
                ]
                if pairing == nil { config["user_id"] = account?.user.id }
                if pairing?.isHost == true { config["pairing_code"] = pairing?.code }
                #if os(macOS)
                config["allow_remote"] = sharing && host.lanReady
                #endif
                do {
                    let snapshot: LANState = try await Core.call("lan_tick", ["config": config])
                    guard !Task.isCancelled else { return }
                    if id == lanID, snapshot != lan {
                        lan = snapshot
                        #if os(macOS)
                        configureLANHost()
                        #endif
                    }
                } catch { lan.issue = error.localizedDescription }
                if scanned { scanningLAN = false }
                scanned = scan
            } else if lan != .empty {
                let _: Bool? = try? Core.local("lan_stop", [:])
                lan = .empty
                scanningLAN = false
            }
            try? await Task.sleep(for: .seconds(1))
        }
    }

    func scanLAN() {
        scanningLAN = true
        #if os(macOS)
        configureLANHost()
        #endif
    }

    func cancelLAN() {
        guard waitingLAN else { return }
        operation?.cancel()
    }

    private func prepareController() throws {
        guard !controlled, remote == nil, pairing == nil else { throw DeskError("请先断开正在进行的共享") }
        if sharing { stopHost() }
    }

    func requestLAN(_ request: LANInvitation, viewOnly: Bool) async throws {
        guard request.peer?.busy != true, request.peer?.allowRemote != false,
              !lan.localIps.contains(request.ip) else { throw DeskError("当前设备不可连接") }
        try prepareController()
        waitingLAN = true
        defer { waitingLAN = false }
        let grant = try await request.request(name: name, deviceID: lanID)
        try Task.checkCancellation()
        let target = LANTarget(peer: request.peer, cloud: [request.ip], local: lan.localIps, deviceID: grant.deviceID)
        try await connect(ip: nil, name: grant.hostName, secret: grant.secret, target: target,
                          viewOnly: viewOnly, requiresApproval: true)
    }

    func connect(_ device: Device, viewOnly: Bool = false) async throws {
        let target = directRoutes?.target(for: device)
        guard let bootstrap, device.canControl(myID: deviceID, now: Date().timeIntervalSince1970, lan: target) else {
            throw DeskError("设备暂不可控，请刷新列表")
        }
        try prepareController()
        try await connect(ip: device.virtualIp, name: device.deviceName,
                          secret: bootstrap.mesh.networkSecret, target: target, viewOnly: viewOnly)
    }

    private func connect(ip: String?, name title: String, secret: String, target: LANTarget?,
                         viewOnly: Bool = false, requiresApproval: Bool = false) async throws {
        guard !controlled, remote == nil else { throw DeskError("当前设备不可连接") }
        try Task.checkCancellation()
        let hevc = VTIsHardwareDecodeSupported(kCMVideoCodecType_HEVC)
        let direct = try await target?.prepare(secret: secret, quality: quality)
        try Task.checkCancellation()
        if let direct {
            let url = try direct.viewerURL(secret: secret, name: name, quality: quality, hevc: hevc, viewOnly: viewOnly)
            remote = RemoteSession(name: title, url: url, requiresApproval: requiresApproval)
            return
        }
        guard let ip, Device.isMeshAddress(ip), ip != localIP else {
            throw DeskError("局域网直连不可用，请确认对方已开启共享并处于同一网络")
        }
        do {
            var ports = try await mesh.forward(to: ip)
            if pairing?.screenShare == true && !ports.direct {
                throw DeskError("无法建立 P2P 直连，屏幕共享不使用中继")
            }
            let mode: Quality = quality == .lan ? .auto : quality
            let plan: StreamPlan = try await Core.call("prepare", [
                "port": ports.gateway, "secret": secret, "quality": mode.rawValue, "direct": ports.direct
            ])
            try Task.checkCancellation()
            if plan.streamPort != 48191 {
                ports = try await mesh.forward(to: ip, streamPort: plan.streamPort)
            }
            try Task.checkCancellation()
            let url = try plan.viewerURL(localPort: ports.stream, secret: secret, name: name,
                                         quality: mode, hevc: hevc, viewOnly: viewOnly)
            remote = RemoteSession(name: title, url: url)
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
        if sharing, account != nil, pairing == nil {
            needsSharingSync = true
            nextHeartbeat = .distantPast
        }
        if sharing { Task { await mesh.setHosting(false) } }
        #endif
        sharing = false
    }

    #if os(macOS)
    private func configureLANHost() {
        guard sharing else { return }
        host.configureLAN(deviceID: lanID, addresses: lan.localIps, pairingTag: pairing?.pairingCodeTag,
                          discoverable: visibleOnLAN, hostname: name)
    }

    private func startHost(_ config: MeshCredentials?) async throws {
        // Guest sharing has no account or mesh credentials. Only an approved LAN grant is usable.
        try await host.start(address: "127.0.0.1", secret: config?.networkSecret ?? UUID().uuidString, hostname: name)
        if config != nil, !(await mesh.setHosting(true, gatewayPort: host.gatewayPort, streamPort: host.streamPort)) {
            guard !lan.localIps.isEmpty else {
                host.stop()
                throw DeskError("无法开启共享端口")
            }
            meshIssue = "虚拟网络共享不可用，当前仅支持局域网共享"
            networkIssue = meshIssue
        }
        sharing = true
        configureLANHost()
        if Task.isCancelled { stopHost(); throw CancellationError() }
    }

    func setSharing(_ enabled: Bool) async throws {
        guard pairing == nil, remote == nil else { return }
        if enabled {
            guard account == nil || bootstrap != nil else { throw DeskError("尚未加入账号网络") }
            try await startHost(bootstrap?.mesh)
        } else { stopHost() }
        guard account != nil else { return }
        do { try await update(name: name) }
        catch let error as DeskError where error.code == "NETWORK_ERROR" && sharing && host.lanReady {
            needsSharingSync = true
            networkIssue = "局域网共享已开启，网络恢复后将重试同步共享状态"
        }
        catch { stopHost(); throw error }
    }

    func stopSharing() {
        if pairing != nil { return endPairing() }
        stopHost()
        guard account != nil else { return }
        perform("正在关闭共享") { try await self.update(name: self.name) }
    }
    #endif
}
