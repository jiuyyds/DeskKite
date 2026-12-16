import AppKit
import Combine

@MainActor
final class MacHost: ObservableObject {
    @Published private(set) var controller: String?
    @Published private(set) var error: String?
    @Published var clipboardEnabled = false {
        didSet { server?.clipboardEnabled = clipboardEnabled }
    }

    private var server: HostServer?
    private var capture: HostCapture?
    var gatewayPort: UInt16 { server?.gatewayPort ?? 0 }
    var streamPort: UInt16 { server?.streamPort ?? 0 }

    func start(address: String, secret: String, hostname: String) async throws {
        stop()
        let server = try HostServer(address: address, secret: secret, hostname: hostname)
        guard CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() else {
            throw HostError("请在「系统设置 → 隐私与安全性 → 屏幕录制」中允许 SteedDesk 录制屏幕，然后重新打开应用。")
        }
        self.server = server
        server.clipboardEnabled = clipboardEnabled
        server.onConnect = { [weak self, weak server] name, options in
            guard let self, let server, self.server === server else { return }
            self.error = nil
            self.controller = name
            let session = HostCapture(server: server, options: options)
            self.capture = session
            session.onFailure = { [weak self, weak session] error in
                guard let self, self.capture === session else { return }
                self.error = error.localizedDescription
                self.server?.disconnect()
            }
            session.start()
        }
        server.onDisconnect = { [weak self] in self?.endSession() }
        server.onFailure = { [weak self, weak server] error in
            guard let self, self.server === server else { return }
            self.stop()
            self.error = error.localizedDescription
        }
        server.onCommand = { [weak self] in self?.capture?.handle($0) }
        server.onInput = { [weak self] in self?.capture?.handleInput($0) }
        do {
            try await server.start()
        } catch {
            if self.server === server { stop() }
            throw error
        }
    }

    private func endSession() {
        capture?.stop()
        capture = nil
        controller = nil
    }

    func stop() {
        server?.stop()
        server = nil
        endSession()
        error = nil
    }
}
