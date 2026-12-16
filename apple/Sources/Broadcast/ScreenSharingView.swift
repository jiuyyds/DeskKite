import ReplayKit
import SwiftUI

/// The picker has its own system confirmation. Removing this sheet also
/// revokes the invitation, even if the extension is still creating a code.
struct ScreenSharingView: View {
    let name: String
    @Environment(\.dismiss) private var dismiss
    @State private var state: BroadcastState?
    @State private var stopCapture: (() -> Void)?

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 22) {
                    Image(systemName: "rectangle.on.rectangle")
                        .font(.system(size: 42)).foregroundStyle(.tint).accessibilityHidden(true)
                    switch state {
                    case nil:
                        Text("邀请一台设备观看").font(.title2.bold())
                        Text("在系统中确认共享后，会生成六位配对码。请对方在「临时协助」输入此码。")
                        Text("对方只能看屏幕，无法控制本机。切换到其他 App 后仍会共享，请留意通知和敏感信息。")
                            .foregroundStyle(.secondary)
                        captureButton
                        Text("优先局域网直连，跨网只用 P2P。局域网画面为明文，请使用可信网络。")
                            .font(.footnote).foregroundStyle(.secondary)
                    case .starting:
                        ProgressView("正在准备屏幕共享…")
                        endButton
                    case let .waiting(code, until, lanOnly):
                        Text("等待对方输入配对码").font(.headline)
                        Text(code).font(.system(size: 44, weight: .bold, design: .monospaced))
                            .tracking(4).minimumScaleFactor(0.6).lineLimit(1).textSelection(.enabled)
                        Text("请只把配对码告诉信任的人，连接后对方即可观看。")
                        if lanOnly { Text("当前仅可在同一局域网连接").foregroundStyle(.orange) }
                        remaining(until)
                        endButton
                    case let .sharing(viewer, until, lan):
                        Text("正在与 \(viewer) 共享屏幕").font(.title2.bold())
                        Label(lan ? "局域网直连 · 仅观看" : "P2P 直连 · 仅观看", systemImage: "eye")
                            .foregroundStyle(.green)
                        remaining(until)
                        endButton
                    case let .ended(message):
                        Text(message).font(.headline)
                        Button("完成") { dismiss() }.buttonStyle(.borderedProminent)
                    }
                }
                .multilineTextAlignment(.center)
                .frame(maxWidth: 460).padding(24).frame(maxWidth: .infinity)
            }
            .navigationTitle("共享本机屏幕")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if state == nil {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("取消") { close() }
                    }
                }
            }
        }
        .interactiveDismissDisabled(state != nil)
        .task {
            #if canImport(ScreenCaptureKit) && compiler(>=6.4)
            if #available(iOS 27, *) { return }
            #endif
            await observeExtension()
        }
        .onDisappear { stopCapture?(); stopCapture = nil }
    }

    private func remaining(_ until: Date) -> some View {
        HStack {
            Label("剩余时间", systemImage: "clock")
            Text(timerInterval: Date.distantPast...until, countsDown: true)
                .monospacedDigit().multilineTextAlignment(.trailing)
        }
    }

    private var endButton: some View {
        Button(role: .destructive, action: close) {
            Label("停止共享", systemImage: "stop.circle.fill").frame(maxWidth: .infinity)
        }.buttonStyle(.bordered).controlSize(.large)
    }

    private func close() {
        stopCapture?()
        stopCapture = nil
        dismiss()
    }

    @ViewBuilder private var captureButton: some View {
        #if canImport(ScreenCaptureKit) && compiler(>=6.4)
        if #available(iOS 27, *) {
            Button("选择共享屏幕") {
                let capture = ScreenCapture(name: name)
                let status = $state
                capture.onChange = { status.wrappedValue = $0 }
                stopCapture = { capture.stop() }
                capture.present()
            }.buttonStyle(.borderedProminent).controlSize(.large)
        } else {
            replayPicker
        }
        #else
        replayPicker
        #endif
    }

    private var replayPicker: some View {
        VStack {
            BroadcastPicker().frame(width: 56, height: 56)
            Text("轻点上方按钮，选择「开始直播」").font(.callout)
        }
    }

    @MainActor private func observeExtension() async {
        guard let bridge = BroadcastBridge.shared,
              let request = try? bridge.prepare(name: name) else {
            state = .ended("无法与广播扩展通信，请检查 App Group 签名配置")
            return
        }
        stopCapture = { bridge.cancel(request) }
        while !Task.isCancelled {
            if let report = bridge.state(for: request) {
                if case .ended = report {
                    bridge.cancel(request)
                    state = report
                    return
                }
                state = report
            } else if Date().timeIntervalSince(request.created) >= 300 {
                bridge.cancel(request)
                state = .ended("共享邀请已过期，请重新发起")
                return
            }
            try? await Task.sleep(for: .milliseconds(300))
        }
    }
}

private struct BroadcastPicker: UIViewRepresentable {
    func makeUIView(context: Context) -> RPSystemBroadcastPickerView {
        let picker = RPSystemBroadcastPickerView(frame: CGRect(x: 0, y: 0, width: 56, height: 56))
        picker.preferredExtension = Bundle.main.bundleIdentifier.map { $0 + ".broadcast" }
        picker.showsMicrophoneButton = false
        return picker
    }

    func updateUIView(_ uiView: RPSystemBroadcastPickerView, context: Context) {}
}
