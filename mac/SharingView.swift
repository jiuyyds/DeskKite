import AppKit
import SwiftUI

struct SharingControl: View {
    @EnvironmentObject private var store: DeskStore
    @State private var confirm = false

    var body: some View {
        Toggle(isOn: Binding(get: { store.sharing }, set: { enabled in
            if enabled { confirm = true } else { store.stopSharing() }
        })) {
            Label("允许同账号设备控制这台 Mac", systemImage: "rectangle.on.rectangle")
        }
        .toggleStyle(.switch)
        .confirmationDialog("开启远程共享？", isPresented: $confirm, titleVisibility: .visible) {
            Button("开启共享") {
                store.perform("正在开启共享") { try await store.setSharing(true) }
            }
            Button("取消", role: .cancel) {}
        } message: {
            Text("同账号设备可以查看主屏幕。远控时自动同步新复制的文字和图片，仅观看时不同步。授权辅助功能后，对方还可操作键盘和鼠标。")
        }
    }
}

struct HostPermissionSettings: View {
    @Environment(\.openURL) private var openURL
    @State private var granted = Set<HostPermission>()

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            row(.screen, title: "屏幕录制", icon: "rectangle.dashed.badge.record",
                purpose: "允许对方查看主屏幕", action: "授权录屏")
            row(.input, title: "辅助功能", icon: "keyboard",
                purpose: "允许对方操作键盘和鼠标", action: "授权键鼠")
            if granted.count < HostPermission.allCases.count {
                Text("如果系统设置中没有 SteedDesk，点按列表下方的「+」添加当前应用。授权录屏后可能需要重新打开应用。")
                    .font(.caption).foregroundStyle(.secondary)
                Button("在访达中显示当前应用") {
                    NSWorkspace.shared.activateFileViewerSelecting([Bundle.main.bundleURL])
                }.buttonStyle(.link)
            }
        }
        .onAppear(perform: refresh)
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            refresh()
        }
    }

    private func refresh() {
        granted = Set(HostPermission.allCases.filter(\.isGranted))
    }

    private func row(_ permission: HostPermission, title: String, icon: String,
                     purpose: String, action: String) -> some View {
        let allowed = granted.contains(permission)
        return HStack {
            VStack(alignment: .leading, spacing: 4) {
                Label(title, systemImage: icon)
                Text(purpose).font(.caption).foregroundStyle(.secondary)
            }
            Spacer()
            Text(allowed ? "已授权" : "未授权").foregroundStyle(allowed ? Color.green : .secondary)
            Button(allowed ? "管理权限" : action) {
                permission.request()
                refresh()
                openURL(permission.settingsURL)
            }.buttonStyle(.bordered)
        }
    }
}

/// The stop action stays reachable when the SteedDesk window is minimized.
@MainActor
final class SharingNotice: ObservableObject {
    private var panel: NSPanel?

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
                notice.show(nil) {}
                store.stopHost()
            }
    }
}

@MainActor
final class MacDelegate: NSObject, NSApplicationDelegate {
    private var requesting = false

    func applicationDidBecomeActive(_ notification: Notification) {
        guard !requesting else { return }
        requesting = true
        Task { @MainActor in
            defer { requesting = false }
            while NSApp.isActive, let permission = HostPermission.nextLaunchRequest(build: HostPermission.currentBuild) {
                permission.request()
                // The system prompt may take focus asynchronously. Resume on the next activation.
                try? await Task.sleep(for: .milliseconds(750))
            }
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}
