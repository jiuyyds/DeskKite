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
            Text("登录同一账号的设备可以查看你的主屏幕。若已授权辅助功能，还可操作键盘和鼠标。关闭共享、连接其他设备或退出应用会停止共享。")
        }
    }
}

struct HostPreferences: View {
    @ObservedObject var host: MacHost
    @Environment(\.openURL) private var openURL
    @State private var hasInput = CGPreflightPostEventAccess()

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Label(hasInput ? "已允许键鼠操作" : "未授权辅助功能，仅共享画面",
                      systemImage: hasInput ? "checkmark.shield" : "eye")
                Spacer()
                Button(hasInput ? "管理权限" : "授权键鼠") {
                    if !hasInput { hasInput = CGRequestPostEventAccess() }
                    if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
                        openURL(url)
                    }
                }
            }
            Toggle("共享剪贴板", isOn: $host.clipboardEnabled)
            Text("双方开启后，新复制的文字和图片会自动同步。任一端关闭共享或断开连接即可停止。")
                .font(.caption).foregroundStyle(.secondary)
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            hasInput = CGPreflightPostEventAccess()
        }
    }
}

/// The stop action stays reachable when the DeskKite window is minimized.
@MainActor
final class SharingNotice: ObservableObject {
    private var panel: NSPanel?

    func show(_ name: String?, host: MacHost, stop: @escaping () -> Void) {
        panel?.orderOut(nil)
        panel = nil
        guard let name else { return }
        let width: CGFloat = 480
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: width, height: 64),
                            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        let content = HStack(spacing: 12) {
            Image(systemName: "record.circle.fill").foregroundStyle(.red).font(.title2)
            VStack(alignment: .leading, spacing: 3) {
                Text("正在共享主屏幕").font(.headline)
                Text(name).lineLimit(1).foregroundStyle(.secondary)
            }
            Spacer()
            HostClipboardToggle(host: host)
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

private struct HostClipboardToggle: View {
    @ObservedObject var host: MacHost

    var body: some View {
        Toggle("共享剪贴板", isOn: $host.clipboardEnabled)
            .toggleStyle(.switch).fixedSize()
            .help("允许双方同步新复制的文字和图片")
    }
}

struct HostObserver: View {
    @EnvironmentObject private var store: DeskStore
    @ObservedObject var host: MacHost
    @StateObject private var notice = SharingNotice()

    var body: some View {
        Color.clear.frame(width: 0, height: 0)
            .onChange(of: host.controller) { old, name in
                notice.show(name, host: host) { store.stopSharing() }
                if old != nil, name == nil, store.pairing?.isHost == true { store.endPairing() }
            }
            .onChange(of: host.error) { _, error in
                if let error {
                    store.stopSharing()
                    store.error = error
                }
            }
            .onDisappear {
                notice.show(nil, host: host) {}
                store.stopHost()
            }
    }
}

class MacDelegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}
