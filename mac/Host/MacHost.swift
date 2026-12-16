import AppKit
import Combine
import Security

enum HostPermission: String, CaseIterable {
    // Screen recording can require a relaunch, so request keyboard and mouse access first.
    case input = "Privacy_Accessibility"
    case screen = "Privacy_ScreenCapture"

    var isGranted: Bool {
        switch self {
        case .input: return CGPreflightPostEventAccess()
        case .screen: return CGPreflightScreenCaptureAccess()
        }
    }

    @discardableResult
    func request() -> Bool {
        if isGranted { return true }
        switch self {
        case .input: return CGRequestPostEventAccess()
        case .screen: return CGRequestScreenCaptureAccess()
        }
    }

    var settingsURL: URL {
        URL(string: "x-apple.systempreferences:com.apple.preference.security?\(rawValue)")!
    }

    // Local builds can have the same version but a different ad hoc signing identity.
    static let currentBuild: String = {
        let info = Bundle.main.infoDictionary
        let version = info?["CFBundleShortVersionString"] as? String ?? ""
        let number = info?["CFBundleVersion"] as? String ?? ""
        var code: SecStaticCode?
        var signature: CFDictionary?
        guard SecStaticCodeCreateWithPath(Bundle.main.bundleURL as CFURL, [], &code) == errSecSuccess, let code,
              SecCodeCopySigningInformation(code, [], &signature) == errSecSuccess,
              let hash = (signature as? [String: Any])?[kSecCodeInfoUnique as String] as? Data
        else { return "\(version)-\(number)" }
        return "\(version)-\(number)-\(hash.base64EncodedString())"
    }()

    static func nextLaunchRequest(build: String, defaults: UserDefaults = .standard,
                                  isGranted: (Self) -> Bool = { $0.isGranted }) -> Self? {
        for permission in allCases {
            let key = "hostPermissionBuild.\(permission.rawValue)"
            guard defaults.string(forKey: key) != build else { continue }
            // The system dialog may deactivate or restart the app. Never cache permission itself.
            defaults.set(build, forKey: key)
            if !isGranted(permission) { return permission }
        }
        return nil
    }
}

@MainActor
final class MacHost: ObservableObject {
    @Published private(set) var controller: String?
    @Published private(set) var error: String?

    private var server: HostServer?
    private var capture: HostCapture?
    var gatewayPort: UInt16 { server?.gatewayPort ?? 0 }
    var streamPort: UInt16 { server?.streamPort ?? 0 }

    func start(address: String, secret: String, hostname: String) async throws {
        stop()
        let server = try HostServer(address: address, secret: secret, hostname: hostname)
        guard HostPermission.screen.request() else {
            throw HostError("请在「系统设置 → 隐私与安全性 → 录屏与系统录音」中允许 SteedDesk 录制屏幕，然后重新打开应用。")
        }
        self.server = server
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
