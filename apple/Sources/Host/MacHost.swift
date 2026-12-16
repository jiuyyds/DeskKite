import AppKit
import ApplicationServices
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
                                  isGranted: (Self) -> Bool = { $0.isGranted },
                                  isTrusted: () -> Bool = { AXIsProcessTrusted() }) -> Self? {
        let inputKey = "hostPermissionBuild.\(Self.input.rawValue)"
        let screenKey = "hostPermissionBuild.\(Self.screen.rawValue)"
        let askedInput = defaults.string(forKey: inputKey) == build
        let askedScreen = defaults.string(forKey: screenKey) == build
        guard !askedInput || !askedScreen else { return nil }

        // Let the screen recording prompt restart both permissions, even if PostEvent is still pending.
        if !askedInput { defaults.set(build, forKey: inputKey) }
        if !isGranted(.input) && !isTrusted() {
            return askedInput ? nil : .input
        }
        guard !askedScreen else { return nil }
        defaults.set(build, forKey: screenKey)
        return isGranted(.screen) ? nil : .screen
    }

    @MainActor static func requestOnActivation() {
        while NSApp.isActive, let permission = nextLaunchRequest(build: currentBuild) {
            // A system prompt can return before the user responds. Resume on activation or a status change.
            guard permission.request() else { return }
        }
    }
}

/// Display state for this launch only. Screen capture and input still check live system access.
@MainActor
final class HostPermissionState: ObservableObject {
    enum Status { case denied, pending, granted }

    @Published private(set) var statuses: [HostPermission: Status] = [:]
    var needsRefresh: Bool { HostPermission.allCases.contains { statuses[$0] != .granted } }
    private var offeredRestart = false

    var needsInputRestart: Bool { statuses[.input] == .pending && statuses[.screen] == .granted }

    func takeRestartPrompt(manual: Bool = false) -> Bool {
        if manual && statuses[.screen] == .denied { return true }
        guard needsInputRestart, manual || !offeredRestart else { return false }
        offeredRestart = true
        return true
    }

    func refresh(isGranted: (HostPermission) -> Bool = { $0.isGranted },
                 isTrusted: () -> Bool = { AXIsProcessTrusted() }) {
        var next = statuses
        for permission in HostPermission.allCases where statuses[permission] != .granted {
            if isGranted(permission) {
                next[permission] = .granted
            } else if permission == .input && isTrusted() {
                // Accessibility may be enabled before this process can post events.
                next[permission] = .pending
            } else {
                next[permission] = .denied
            }
        }
        if next[.input] != .pending { offeredRestart = false }
        if statuses != next { statuses = next }
    }
}

@MainActor
final class MacHost: ObservableObject {
    @Published private(set) var controller: String?
    @Published private(set) var error: String?
    @Published private(set) var pendingLAN: PendingLAN?
    @Published private(set) var lanIssue: String?
    @Published private(set) var lanReady = false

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
        server.lan.onPending = { [weak self] request in self?.pendingLAN = request }
        server.lan.onAvailability = { [weak self] ready, issue in
            guard let self else { return }
            if self.lanReady != ready { self.lanReady = ready }
            if self.lanIssue != issue { self.lanIssue = issue }
        }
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

    func configureLAN(deviceID: String, addresses: [String], pairingTag: String?, discoverable: Bool, hostname: String) {
        server?.configureLAN(deviceID: deviceID, addresses: addresses, pairingTag: pairingTag,
                             discoverable: discoverable, hostname: hostname)
    }

    func respondLAN(_ requestID: String, approve: Bool) {
        do { try server?.lan.respond(requestID, approve: approve && controller == nil) }
        catch { lanIssue = error.localizedDescription }
    }

    func stop() {
        server?.stop()
        server = nil
        endSession()
        error = nil
    }
}
