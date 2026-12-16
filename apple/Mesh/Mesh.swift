import Foundation

actor DeskMesh {
    static let shared = DeskMesh()

    private struct Configuration: Encodable, Equatable {
        let networkName: String
        let networkSecret: String
        let hostname: String
        let ipv4CIDR: String
        let peers: [String]
    }

    private enum MeshError: LocalizedError {
        case startup, inactive, forward, unreachable

        var errorDescription: String? {
            switch self {
            case .startup: return "无法启动 EasyTier，请检查组网设置。"
            case .inactive: return "尚未加入虚拟网络。"
            case .forward: return "无法建立本地连接，请检查目标虚拟地址和端口。"
            case .unreachable: return "未找到目标设备的虚拟网络路由，请确认设备在线。"
            }
        }
    }

    private var configuration: Configuration?
    private var handle: OpaquePointer?
    private var generation = 0

    private init() {}

    func start(networkName: String, networkSecret: String, hostname: String,
               ipv4CIDR: String, peers: [String]) throws {
        let config = Configuration(networkName: networkName, networkSecret: networkSecret,
                                   hostname: hostname, ipv4CIDR: ipv4CIDR, peers: peers)
        guard configuration != config else { return }
        let json = String(decoding: try JSONEncoder().encode(config), as: UTF8.self)
        stop()
        guard let handle = json.withCString({ dk_mesh_start($0) }) else { throw MeshError.startup }
        self.handle = handle
        configuration = config
    }

    func stop() {
        generation &+= 1
        if let handle { dk_mesh_stop(handle) }
        handle = nil
        configuration = nil
    }

    func closeForwards() {
        generation &+= 1
        if let handle { dk_mesh_close_forwards(handle) }
    }

    #if os(macOS)
    @discardableResult
    func setHosting(_ enabled: Bool, gatewayPort: UInt16 = 48190, streamPort: UInt16 = 48191) -> Bool {
        guard let handle else { return !enabled }
        return dk_mesh_set_hosting(handle, enabled ? 1 : 0, gatewayPort, streamPort) == 1
    }
    #endif

    func forward(to ipv4: String, streamPort: UInt16 = 48191) async throws -> (gateway: UInt16, stream: UInt16, direct: Bool) {
        guard !ipv4.utf8.contains(0) else { throw MeshError.forward }
        let current = generation
        let deadline = ContinuousClock.now + .seconds(8)
        while true {
            try Task.checkCancellation()
            // A sign-out or a change of network can happen during the sleep below.
            guard generation == current, let handle else { throw MeshError.inactive }
            var ports = DKMeshPorts()
            let status = ipv4.withCString { dk_mesh_forward(handle, $0, streamPort, &ports) }
            switch status {
            case 1, 2: return (ports.gateway, ports.stream, status == 2)
            case 0:
                guard ContinuousClock.now < deadline else { throw MeshError.unreachable }
                try await Task.sleep(for: .milliseconds(200))
            default: throw MeshError.forward
            }
        }
    }
}
