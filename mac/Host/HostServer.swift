import AppKit
import CryptoKit
import Foundation
import Network

/// The two listeners and all connection state are serialized on the main queue.
/// No listener exists until the local user enables hosting.
@MainActor
final class HostServer {
    // Only EasyTier advertises these ports. The internal sockets use separate,
    // ephemeral loopback ports so reconnects never depend on TCP TIME_WAIT.
    private enum Port: UInt16, CaseIterable {
        case gateway = 48190
        case stream = 48191
    }

    @MainActor private final class Peer {
        let connection: NWConnection
        let port: Port
        let started = ProcessInfo.processInfo.systemUptime
        var request: HostRequest?
        var socket = HostWebSocket()
        var viewOnly = false
        var pendingSends = 0
        var pendingBytes = 0
        var clipboard: ClipboardChannel?

        init(_ connection: NWConnection, port: Port) {
            self.connection = connection
            self.port = port
        }
    }

    var onConnect: ((String, HostOptions) -> Void)?
    var onDisconnect: (() -> Void)?
    var onCommand: ((HostCommand) -> Void)?
    var onInput: ((Data) -> Void)?
    var onFailure: ((Error) -> Void)?
    private(set) var gatewayPort: UInt16 = 0
    private(set) var streamPort: UInt16 = 0
    var clipboardEnabled = false {
        didSet {
            guard clipboardEnabled != oldValue else { return }
            if !clipboardEnabled, let clipboard { close(clipboard) }
            sendJSON(["type": "clipboard_state", "enabled": clipboardAllowed])
        }
    }
    var clipboardAllowed: Bool { clipboardEnabled && stream?.viewOnly == false }

    private let digest: SHA256.Digest
    private let hostname: String
    private let pasteboard: NSPasteboard?
    private var listeners = [NWListener]()
    private var peers = [ObjectIdentifier: Peer]()
    private var stream: Peer?
    private var clipboard: Peer?
    private var startup: CheckedContinuation<Void, Error>?

    init(address: String, secret: String, hostname: String, pasteboard: NSPasteboard? = nil) throws {
        guard address == "127.0.0.1" else {
            throw HostError("共享服务只能绑定本机回环地址")
        }
        guard !secret.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw HostError("共享密钥不能为空")
        }
        self.digest = SHA256.hash(data: Data(secret.utf8))
        self.hostname = hostname
        self.pasteboard = pasteboard
    }

    private func authorized(_ key: String?) -> Bool {
        guard let key, !key.isEmpty else { return false }
        return SHA256.hash(data: Data(key.utf8)) == digest
    }

    func start() async throws {
        do {
            for port in Port.allCases {
                let tcp = NWProtocolTCP.Options()
                tcp.noDelay = true
                let parameters = NWParameters(tls: nil, tcp: tcp)
                parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
                let listener = try NWListener(using: parameters)
                listeners.append(listener)
                listener.newConnectionHandler = { [weak self] connection in
                    DispatchQueue.main.async { [weak self] in
                        guard let self, self.listeners.count == Port.allCases.count, self.startup == nil else {
                            connection.cancel()
                            return
                        }
                        self.accept(connection, port: port)
                    }
                }
                try await withCheckedThrowingContinuation { continuation in
                    startup = continuation
                    listener.stateUpdateHandler = { [weak self, weak listener] state in
                        DispatchQueue.main.async { [weak self, weak listener] in
                            guard let self, self.listeners.contains(where: { $0 === listener }) else { return }
                            switch state {
                            case .ready:
                                if listener === self.listeners.last {
                                    self.startup?.resume()
                                    self.startup = nil
                                }
                            case .failed(let error), .waiting(let error):
                                if let startup = self.startup {
                                    self.startup = nil
                                    startup.resume(throwing: error)
                                } else {
                                    self.stop()
                                    self.onFailure?(error)
                                }
                            default: break
                            }
                        }
                    }
                    listener.start(queue: .main)
                }
                guard listeners.last === listener else { throw CancellationError() }
                try Task.checkCancellation()
                guard let assigned = listener.port?.rawValue, assigned > 0 else {
                    throw HostError("系统未分配共享端口")
                }
                switch port {
                case .gateway: gatewayPort = assigned
                case .stream: streamPort = assigned
                }
            }
        } catch {
            stop()
            throw error
        }
    }

    func stop() {
        startup?.resume(throwing: CancellationError())
        startup = nil
        listeners.forEach { $0.cancel() }
        listeners.removeAll()
        gatewayPort = 0
        streamPort = 0
        for peer in peers.values { close(peer) }
    }

    func disconnect() {
        if let stream { close(stream) }
    }

    private func close(_ peer: Peer) {
        guard peers.removeValue(forKey: ObjectIdentifier(peer)) != nil else { return }
        peer.connection.forceCancel()
        if peer === clipboard {
            peer.clipboard?.stop()
            clipboard = nil
        }
        if peer === stream {
            if let clipboard { close(clipboard) }
            stream = nil
            onDisconnect?()
        }
    }

    private func accept(_ connection: NWConnection, port: Port) {
        guard peers.count < 16, case .hostPort(.ipv4(let ip), _) = connection.endpoint,
              ip == .loopback else {
            connection.cancel()
            return
        }
        let peer = Peer(connection, port: port)
        peers[ObjectIdentifier(peer)] = peer
        connection.start(queue: .main)
        receive(peer)
        DispatchQueue.main.asyncAfter(deadline: .now() + 6) { [weak self, weak peer] in
            guard let self, let peer, peer !== self.stream, peer.clipboard?.active != true else { return }
            self.close(peer)
        }
    }

    private func receive(_ peer: Peer) {
        peer.connection.receive(minimumIncompleteLength: 1, maximumLength: 32_768) {
            [weak self, weak peer] data, _, done, error in
            DispatchQueue.main.async { [weak self, weak peer] in
                guard let self, let peer, self.peers[ObjectIdentifier(peer)] != nil else { return }
                guard let data, !data.isEmpty, error == nil else { return self.close(peer) }
                do {
                    peer.socket.buffer.append(data)
                    if peer !== self.stream && peer !== self.clipboard {
                        try self.handshake(peer)
                        if peer !== self.stream, peer !== self.clipboard, peer.pendingSends > 0 { return }
                    }
                    try self.handleFrames(peer)
                    if done { self.close(peer) }
                    else if self.peers[ObjectIdentifier(peer)] != nil { self.receive(peer) }
                } catch {
                    self.close(peer)
                }
            }
        }
    }

    private func handshake(_ peer: Peer) throws {
        if peer.request == nil {
            let buffer = peer.socket.buffer
            guard let end = buffer.range(of: Data("\r\n\r\n".utf8)) else {
                if buffer.count >= 16_384 { throw HostError("请求头过长") }
                return
            }
            guard end.lowerBound < 16_384 else { throw HostError("请求头过长") }
            peer.request = try HostRequest(Data(buffer[..<end.lowerBound]))
            peer.socket.buffer.removeFirst(end.upperBound)
        }
        guard let request = peer.request, peer.socket.buffer.count >= request.bodyLength else { return }
        if peer.port == .gateway {
            gateway(peer, request)
            return
        }
        guard let response = request.upgrade else { return reply(peer, "400 Bad Request") }
        guard authorized(request.query["secret"]) else { return reply(peer, "403 Forbidden") }
        if request.path == "/clipboard" {
            guard clipboardAllowed, let stream, clipboard == nil,
                  case .hostPort(let host, _) = peer.connection.endpoint,
                  case .hostPort(let active, _) = stream.connection.endpoint,
                  host == active else { return reply(peer, "403 Forbidden") }
            clipboard = peer
            peer.request = nil
            peer.socket.limit = ClipboardChannel.imageLimit + 1024
            send(response, to: peer)
            let channel = ClipboardChannel(role: .host) { [weak self, weak peer] opcode, data in
                guard let self, let peer, self.clipboard === peer else { return }
                self.send(HostWebSocket.encode(opcode: opcode, payload: data), to: peer)
            }
            channel.board = pasteboard ?? .general
            peer.clipboard = channel
            channel.start()
            return
        }
        guard stream == nil else { return reply(peer, "409 Conflict") }
        peer.viewOnly = ["1", "true"].contains(request.query["view_only"]?.lowercased())
        stream = peer
        peer.request = nil
        send(response, to: peer)
        let raw = request.query["controller"] ?? ""
        let name = raw.components(separatedBy: .controlCharacters).joined().trimmingCharacters(in: .whitespaces)
        let options = HostOptions(request.query, userAgent: request.headers["user-agent"] ?? "")
        onConnect?(name.isEmpty ? "远程控制端" : String(name.prefix(64)), options)
    }

    private func gateway(_ peer: Peer, _ request: HostRequest) {
        let route = (request.method, request.path)
        // prepare_native_stream measures the link before sending credentials.
        if route == ("GET", "/probe/ping") {
            return reply(peer, "200 OK", ["ok": true])
        }
        if route == ("POST", "/probe/burst") {
            let elapsed = max(0.001, ProcessInfo.processInfo.systemUptime - peer.started)
            return reply(peer, "200 OK", [
                "ok": true, "bytes": request.bodyLength, "elapsed_ms": elapsed * 1000,
                "throughput_mbps": Double(request.bodyLength) * 8 / elapsed / 1_000_000
            ])
        }
        guard authorized(request.headers["x-freedesk-secret"]) else { return reply(peer, "403 Forbidden") }
        switch route {
        case ("GET", "/host/capabilities"):
            reply(peer, "200 OK", [
                "allow_remote": stream == nil, "hostname": hostname, "native_stream_online": true,
                "stream_port": Port.stream.rawValue, "encoder_hint": "VideoToolbox",
                "recommended_app": "Desktop", "used_virtual_display": false
            ])
        case ("POST", "/host/disconnect"):
            disconnect()
            reply(peer, "200 OK", ["ok": true])
        case ("POST", "/host/session-start"):
            // A notification does not authorize capture. Only a verified upgrade can do so.
            reply(peer, "200 OK", ["ok": true])
        default:
            reply(peer, "404 Not Found")
        }
    }

    private func reply(_ peer: Peer, _ status: String, _ json: [String: Any] = ["ok": false]) {
        guard let body = try? JSONSerialization.data(withJSONObject: json) else { return close(peer) }
        let head = "HTTP/1.1 \(status)\r\nContent-Type: application/json\r\nContent-Length: \(body.count)\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n"
        send(Data(head.utf8) + body, to: peer) { [weak self, weak peer] in
            if let peer { self?.close(peer) }
        }
    }

    private func handleFrames(_ peer: Peer) throws {
        while stream === peer || clipboard === peer, let frame = try peer.socket.next() {
            if let channel = peer.clipboard, frame.opcode == 1 || frame.opcode == 2 {
                channel.receive(frame.opcode, frame.payload)
                continue
            }
            switch frame.opcode {
            case 1:
                if let command = try? JSONDecoder().decode(HostCommand.self, from: frame.payload) {
                    onCommand?(command)
                }
            case 2:
                if !peer.viewOnly { onInput?(frame.payload) }
            case 8:
                close(peer)
            case 9:
                send(HostWebSocket.encode(opcode: 10, payload: frame.payload), to: peer)
            default: break
            }
        }
    }

    func sendJSON(_ message: [String: Any]) {
        guard let stream, let data = try? JSONSerialization.data(withJSONObject: message) else { return }
        send(HostWebSocket.encode(opcode: 1, payload: data), to: stream)
    }

    func sendVideo(_ data: Data, completion: @escaping @MainActor @Sendable () -> Void) {
        guard let stream else { return }
        send(HostWebSocket.encode(opcode: 2, payload: data), to: stream, completion: completion)
    }

    private func send(_ data: Data, to peer: Peer, completion: (@MainActor @Sendable () -> Void)? = nil) {
        let length = data.count
        guard peer.pendingSends < 32, peer.pendingBytes + length <= 32 * 1024 * 1024 else { return close(peer) }
        peer.pendingSends += 1
        peer.pendingBytes += length
        peer.connection.send(content: data, completion: .contentProcessed { [weak self, weak peer] error in
            DispatchQueue.main.async { [weak self, weak peer] in
                guard let self, let peer else { return }
                peer.pendingSends -= 1
                peer.pendingBytes -= length
                if error != nil { self.close(peer) } else { completion?() }
            }
        })
    }
}
