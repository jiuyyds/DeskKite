import AppKit
import SwiftUI

struct SharingControl: View {
    @EnvironmentObject private var store: DeskStore
    @State private var confirm = false

    var body: some View {
        Toggle(isOn: Binding(get: { store.sharing }, set: { enabled in
            if enabled { confirm = true } else { store.stopSharing() }
        })) {
            Label(store.account == nil ? "允许附近设备请求控制这台 Mac" : "允许同账号设备控制这台 Mac",
                  systemImage: "rectangle.on.rectangle")
        }
        .toggleStyle(.switch)
        .confirmationDialog("开启远程共享？", isPresented: $confirm, titleVisibility: .visible) {
            Button("开启共享") {
                store.perform("正在开启共享") { try await store.setSharing(true) }
            }
            Button("取消", role: .cancel) {}
        } message: {
            let access = store.account == nil ? "附近设备需经你同意后才能连接。" :
                (store.lanDiscoverable ? "同账号设备可直接连接。其他局域网设备需经你同意。" : "仅同账号设备可直接连接。")
            Text(access + "对方可查看主屏幕，远控时同步新复制的文字和图片。授权辅助功能后还可操作键鼠。局域网直连使用明文传输，仅在可信网络中开启。")
        }
    }
}

struct HostPermissionSettings: View {
    @Environment(\.openURL) private var openURL
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.appearsActive) private var appearsActive
    @EnvironmentObject private var permissions: HostPermissionState
    @State private var showRestart = false
    @State private var requestedScreen = false

    private var offerRestart: Bool {
        appearsActive && scenePhase == .active && permissions.needsInputRestart
    }

    private var canRestart: Bool {
        permissions.needsInputRestart || (requestedScreen && permissions.statuses[.screen] == .denied)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            row(.input, title: "辅助功能", icon: "keyboard",
                purpose: "允许对方操作键盘和鼠标", action: "授权键鼠")
            row(.screen, title: "屏幕录制", icon: "rectangle.dashed.badge.record",
                purpose: "允许对方查看主屏幕", action: "授权录屏")
            if permissions.statuses[.input] == .pending && !permissions.needsInputRestart {
                Text("辅助功能已授权。请继续授权屏幕录制，最后按系统提示重新打开 SteedDesk。")
                    .font(.caption).foregroundStyle(.secondary)
            }
            if canRestart {
                Button("退出并重新打开…") {
                    showRestart = permissions.takeRestartPrompt(manual: true)
                }.buttonStyle(.link)
            }
            if permissions.statuses.values.contains(.denied) {
                Text("如果系统设置中没有 SteedDesk，点按列表下方的「+」添加当前应用。")
                    .font(.caption).foregroundStyle(.secondary)
                Button("在访达中显示当前应用") {
                    NSWorkspace.shared.activateFileViewerSelecting([Bundle.main.bundleURL])
                }.buttonStyle(.link)
            }
        }
        .task(id: scenePhase) {
            guard scenePhase == .active else { return }
            while permissions.needsRefresh && !Task.isCancelled {
                permissions.refresh()
                guard permissions.needsRefresh else { return }
                do { try await Task.sleep(for: .seconds(1)) } catch { return }
            }
        }
        .task(id: permissions.needsRefresh) {
            guard permissions.needsRefresh else { return }
            let activations = NotificationCenter.default.notifications(named: NSApplication.didBecomeActiveNotification)
            for await _ in activations {
                guard permissions.needsRefresh else { return }
                permissions.refresh()
            }
        }
        .onChange(of: permissions.statuses[.input]) { _, input in
            if input == .granted || input == .pending, permissions.statuses[.screen] == .denied {
                HostPermission.requestOnActivation()
            }
        }
        .task(id: offerRestart) {
            guard offerRestart else { return }
            // Let the system finish applying the grant before offering an app restart.
            do { try await Task.sleep(for: .seconds(1)) } catch { return }
            permissions.refresh()
            if permissions.takeRestartPrompt() { showRestart = true }
        }
        .onChange(of: canRestart) { _, available in
            if !available { showRestart = false }
        }
        .alert("退出并重新打开 SteedDesk？", isPresented: $showRestart) {
            Button("退出并重新打开") {
                permissions.refresh()
                if canRestart { restart() }
            }
            Button("稍后", role: .cancel) {}
        } message: {
            Text("重新打开后，SteedDesk 会重新检查辅助功能和屏幕录制权限。当前远程连接将断开。")
        }
    }

    private func restart() {
        guard let executable = Bundle.main.executableURL, FileManager.default.isExecutableFile(atPath: executable.path) else {
            NSApp.presentError(CocoaError(.fileNoSuchFile))
            return
        }
        let waiter = Process()
        waiter.executableURL = URL(fileURLWithPath: "/bin/sh")
        // Keep the signed bundle intact. Open this path only after this process exits.
        waiter.arguments = ["-c", """
            count=0
            while kill -0 "$1" 2>/dev/null; do
                [ "$count" -lt 100 ] || exit 1
                /bin/sleep 0.1
                count=$((count + 1))
            done
            exec /usr/bin/open -n "$2"
            """, "SteedDesk", String(ProcessInfo.processInfo.processIdentifier), Bundle.main.bundleURL.path]
        do {
            try waiter.run()
            NSApp.terminate(nil)
        } catch {
            NSApp.presentError(error)
        }
    }

    private func row(_ permission: HostPermission, title: String, icon: String,
                     purpose: String, action: String) -> some View {
        let status = permissions.statuses[permission]
        return HStack {
            VStack(alignment: .leading, spacing: 4) {
                Label(title, systemImage: icon)
                Text(purpose).font(.caption).foregroundStyle(.secondary)
            }
            Spacer()
            switch status {
            case .granted: Text("已授权").foregroundStyle(.green)
            case .pending: Text("待生效").foregroundStyle(.orange)
            case .denied: Text("未授权").foregroundStyle(.secondary)
            case nil: Text("检查中…").foregroundStyle(.secondary)
            }
            Button(status == .denied ? action : "管理权限") {
                if status == .denied {
                    if permission == .screen { requestedScreen = true }
                    permission.request()
                    permissions.refresh()
                }
                openURL(permission.settingsURL)
            }.buttonStyle(.bordered)
        }
    }
}

/// The stop action stays reachable when the SteedDesk window is minimized.
@MainActor
final class SharingNotice: ObservableObject {
    private var panel: NSPanel?
    private var approval: NSPanel?

    func showApproval(_ request: PendingLAN?, respond: @escaping (String, Bool) -> Void) {
        approval?.orderOut(nil)
        approval = nil
        guard let request else { return }
        let deadline = Date(timeIntervalSince1970: Double(request.expiresAtMs) / 1000)
        let content = VStack(alignment: .leading, spacing: 14) {
            Label("局域网控制请求", systemImage: "network").font(.title3.bold())
            VStack(alignment: .leading, spacing: 4) {
                Text(request.controllerName).lineLimit(1).font(.headline)
                Text(request.controllerIp).monospacedDigit().foregroundStyle(.secondary)
            }
            Text("同意后，对方可查看屏幕、操作键鼠并同步剪贴板。请先核对设备名称和地址。")
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Text(timerInterval: Date.distantPast...deadline, countsDown: true)
                    .monospacedDigit().foregroundStyle(.secondary)
                Button("拒绝") { respond(request.requestId, false) }
                Button("同意控制") { respond(request.requestId, true) }
                    .buttonStyle(.borderedProminent)
            }.controlSize(.large)
        }
        .padding(20).frame(width: 390)
        let view = NSHostingView(rootView: content)
        let panel = NSPanel(contentRect: NSRect(origin: .zero, size: view.fittingSize),
                            styleMask: [.titled, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.title = "SteedDesk"
        panel.contentView = view
        panel.level = .floating
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.center()
        panel.orderFrontRegardless()
        approval = panel
    }

    func show(_ name: String?, stop: @escaping () -> Void) {
        panel?.orderOut(nil)
        panel = nil
        guard let name else { return }
        let width: CGFloat = 360
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: width, height: 64),
                            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        let content = HStack(spacing: 12) {
            Image(systemName: "record.circle.fill").foregroundStyle(.red).font(.title2)
            VStack(alignment: .leading, spacing: 3) {
                Text("正在共享主屏幕").font(.headline)
                Text(name).lineLimit(1).foregroundStyle(.secondary)
            }
            Spacer()
            Button("立即断开", action: stop).buttonStyle(.borderedProminent).tint(.red)
        }
        .padding(.horizontal, 16)
        .frame(width: width, height: 64)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16))
        panel.contentView = NSHostingView(rootView: content)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.isMovableByWindowBackground = true
        panel.hidesOnDeactivate = false
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        if let frame = NSScreen.main?.visibleFrame {
            panel.setFrameTopLeftPoint(.init(x: frame.midX - width / 2, y: frame.maxY - 12))
        }
        panel.orderFrontRegardless()
        self.panel = panel
    }
}

struct HostObserver: View {
    @EnvironmentObject private var store: DeskStore
    @ObservedObject var host: MacHost
    @StateObject private var notice = SharingNotice()

    var body: some View {
        Color.clear.frame(width: 0, height: 0)
            .onChange(of: host.pendingLAN) { _, request in
                notice.showApproval(request) { id, approve in host.respondLAN(id, approve: approve) }
            }
            .onChange(of: host.controller) { old, name in
                notice.show(name) { store.stopSharing() }
                if old != nil, name == nil, store.pairing?.isHost == true { store.endPairing() }
            }
            .onChange(of: host.error) { _, error in
                if let error {
                    store.stopSharing()
                    store.error = error
                }
            }
            .onDisappear {
                notice.showApproval(nil) { _, _ in }
                notice.show(nil) {}
                store.stopHost()
            }
    }
}

@MainActor
final class MacDelegate: NSObject, NSApplicationDelegate {
    func applicationDidBecomeActive(_ notification: Notification) {
        HostPermission.requestOnActivation()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}
