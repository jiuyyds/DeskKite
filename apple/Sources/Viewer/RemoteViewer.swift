import AVFoundation
import SwiftUI

@MainActor
struct RemoteViewer: View {
    private let targetName: String
    private let requiresApproval: Bool
    private let onDisconnect: () -> Void
    @StateObject private var session: ViewerSession
    @State private var keyboard = false
    @State private var terminal = false
    @State private var stats = false
    @State private var showHelp = false
    @Environment(\.scenePhase) private var scenePhase

    init(url: URL, targetName: String, requiresApproval: Bool = false, onDisconnect: @escaping () -> Void) {
        self.targetName = targetName
        self.requiresApproval = requiresApproval
        self.onDisconnect = onDisconnect
        _session = StateObject(wrappedValue: ViewerSession(url: url))
    }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            ZStack {
                #if os(iOS)
                ViewerSurface(session: session, keyboard: $keyboard)
                #else
                ViewerSurface(session: session)
                #endif
                if let error = session.failure {
                    VStack(spacing: 16) {
                        Image(systemName: "display.trianglebadge.exclamationmark").font(.largeTitle)
                        Text(error).multilineTextAlignment(.center)
                        if requiresApproval {
                            Button("返回重新申请", action: onDisconnect).buttonStyle(.borderedProminent)
                        } else {
                            Button("重新连接") { session.connect() }.buttonStyle(.borderedProminent)
                        }
                    }
                    .padding()
                } else if session.videoSize == .zero {
                    ProgressView(session.connected ? "正在等待画面…" : "正在连接…")
                }
                if stats && session.connected {
                    Text("\(Int(session.videoSize.width)) × \(Int(session.videoSize.height))  ·  \(session.fps) fps  ·  \(session.kbps) kbps  ·  \(latency)\n\(session.codec)  ·  \(session.encoder)")
                        .font(.caption.monospacedDigit())
                        .padding(8)
                        .background(.black.opacity(0.72), in: RoundedRectangle(cornerRadius: 8))
                        .padding(10)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                        .allowsHitTesting(false)
                }
                if let notice = session.notice {
                    Text(notice)
                        .font(.callout)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
                        .padding()
                        .frame(maxHeight: .infinity, alignment: .bottom)
                        .allowsHitTesting(false)
                        .task(id: notice) {
                            do { try await Task.sleep(for: .seconds(3)) } catch { return }
                            session.notice = nil
                        }
                }
                #if os(iOS)
                if scenePhase != .active { Color.black.ignoresSafeArea() }
                #endif
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(Color.black.ignoresSafeArea())
        .foregroundStyle(.white)
        .preferredColorScheme(.dark)
        .onAppear { session.connect() }
        .onDisappear { session.stop() }
        .onChange(of: scenePhase) { _, phase in
            if phase != .active { session.releaseInput() }
            #if os(iOS)
            if phase == .background { session.stop("切换到后台后，远程连接已关闭") }
            #endif
        }
        .onChange(of: session.connected) {
            if !session.connected { terminal = false; keyboard = false }
        }
        .onReceive(NotificationCenter.default.publisher(for: AVSampleBufferVideoRenderer.didFailToDecodeNotification,
                                                        object: session.layer.sampleBufferRenderer)) { _ in
            session.recover(decodeError: true)
        }
        .onReceive(session.clipboard.$notice.compactMap { $0 }) { session.notice = $0 }
        .sheet(isPresented: $terminal) {
            if session.canControl, session.features.terminal, let endpoint = session.endpoint {
                ViewerTerminal(endpoint: endpoint)
            }
        }
        .sheet(item: $session.snapshot) { ViewerOCR(snapshot: $0) }
        .alert("触控操作", isPresented: $showHelp) {
            Button("知道了", role: .cancel) {}
        } message: {
            Text("轻点为左键，长按或双指轻点为右键。单指拖动可拖拽，双指滑动可滚动。双指捏合缩放，放大后双指滑动可平移画面。中文等文字请通过剪贴板发送。")
        }
    }

    private var latency: String {
        guard let ms = session.rtt else { return "— ms" }
        return ms.formatted(.number.precision(.fractionLength(0...2))) + " ms"
    }

    private var title: some View {
        Text(targetName).font(.headline).lineLimit(1).truncationMode(.middle)
    }

    private var badges: some View {
        HStack(spacing: 6) {
            if session.endpoint?.isLAN == true {
                Text("LAN 直连 · \(latency)").foregroundStyle(.green)
            }
            if session.viewOnly { Text("仅观看").foregroundStyle(.yellow) }
        }
        .font(.caption.weight(.medium).monospacedDigit())
        .lineLimit(1)
        .minimumScaleFactor(0.75)
    }

    private var toolbar: some View {
        HStack(spacing: 4) {
            if session.privacy { Image(systemName: "eye.slash.fill").foregroundStyle(.yellow).accessibilityLabel("隐私屏已开启") }
            #if os(iOS)
            VStack(alignment: .leading, spacing: 1) {
                title
                badges
            }
            #else
            title
            badges.layoutPriority(1)
            #endif
            Spacer(minLength: 0)
            Group {
                if !session.viewOnly {
                    #if os(iOS)
                    Button { keyboard.toggle() } label: {
                        icon(keyboard ? "收起键盘" : "显示键盘", keyboard ? "keyboard.chevron.compact.down" : "keyboard")
                    }
                    #endif
                    Menu {
                        shortcuts
                    } label: {
                        icon("快捷键", "command")
                    }
                }
                Menu {
                    settings
                } label: {
                    icon("串流设置", "slider.horizontal.3")
                }
                Menu {
                    Button {
                        keyboard = false
                        session.captureText()
                    } label: { Label("识别画面文字", systemImage: "text.viewfinder") }
                    .disabled(session.videoSize == .zero || session.captureID != nil)
                    #if os(iOS)
                    if let endpoint = session.endpoint, !endpoint.viewOnly {
                        ViewerClipboardMenu(clipboard: session.clipboard, endpoint: endpoint)
                    }
                    #endif
                    if session.features.terminal {
                        Button {
                            keyboard = false
                            session.releaseInput()
                            terminal = true
                        } label: { Label("远程终端", systemImage: "terminal") }
                    }
                    if session.features.privacyScreen {
                        Button(action: session.togglePrivacy) {
                            Label(session.privacy ? "关闭隐私屏" : "开启隐私屏", systemImage: "eye.slash")
                        }
                    }
                    #if os(iOS)
                    if !session.viewOnly {
                        Button { showHelp = true } label: { Label("触控操作", systemImage: "hand.tap") }
                    }
                    #endif
                } label: {
                    icon("更多操作", "ellipsis.circle")
                }
            }
            .disabled(!session.connected)
            Button {
                session.stop()
                onDisconnect()
            } label: {
                icon("断开连接", "phone.down.fill").foregroundStyle(.red)
            }
        }
        .buttonStyle(.plain)
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .padding(.horizontal, 12)
        .padding(.vertical, 4)
        .background(Color(white: 0.1))
    }

    private func icon(_ label: String, _ system: String) -> some View {
        Image(systemName: system)
            #if os(iOS)
            .frame(width: 40, height: 40)
            #else
            .frame(width: 32, height: 30)
            #endif
            .contentShape(Rectangle())
            .accessibilityLabel(label)
            .help(label)
    }

    @ViewBuilder private var settings: some View {
        Picker("画质", selection: $session.config.quality) {
            ForEach(ViewerConfig.Quality.allCases, id: \.self) { mode in
                Text(mode.rawValue).tag(mode)
            }
        }
        Menu("分辨率") {
            resolution("原生", .zero)
            availableResolutions
        }
        Toggle("显示串流数据", isOn: $stats)
        Button("刷新画面", action: session.requestKeyframe)
    }

    private var availableResolutions: some View {
        ForEach([2560, 1920, 1280], id: \.self) { width in
            let height = width * 9 / 16
            if session.sourceSize.width > CGFloat(width) || session.sourceSize.height > CGFloat(height) {
                resolution("\(width) × \(height)", CGSize(width: width, height: height))
            }
        }
    }

    private func resolution(_ label: String, _ size: CGSize) -> some View {
        Button { session.config.resolution = size } label: {
            if session.config.resolution == size { Label(label, systemImage: "checkmark") }
            else { Text(label) }
        }
    }

    @ViewBuilder private var shortcuts: some View {
        Button("Esc") { session.chord([27]) }
        Button("Tab") { session.chord([9]) }
        Button("Enter") { session.chord([13]) }
        Button("Delete") { session.chord([46]) }
        Menu("方向键") {
            Button("↑") { session.chord([38]) }
            Button("↓") { session.chord([40]) }
            Button("←") { session.chord([37]) }
            Button("→") { session.chord([39]) }
        }
        Divider()
        if session.features.windowsShortcuts {
            Button("Ctrl + C") { session.chord([0xa2, 67]) }
            Button("Ctrl + X") { session.chord([0xa2, 88]) }
            Button("Ctrl + V") { session.chord([0xa2, 86]) }
        } else {
            Button("⌘ + C") { session.chord([0x5b, 67]) }
            Button("⌘ + X") { session.chord([0x5b, 88]) }
            Button("⌘ + V") { session.chord([0x5b, 86]) }
            Button("Ctrl + C") { session.chord([0xa2, 67]) }
        }
        Button("Ctrl + A") { session.chord([0xa2, 65]) }
        Button("Ctrl + Z") { session.chord([0xa2, 90]) }
        Button("Alt + Tab") { session.chord([0xa4, 9]) }
        Button("Ctrl + Shift + Esc") { session.chord([0xa2, 0xa0, 27]) }
        Button("Win / ⌘") { session.chord([0x5b]) }
    }
}

#if os(iOS)
private struct ViewerClipboardMenu: View {
    @ObservedObject var clipboard: ViewerClipboard
    let endpoint: ViewerEndpoint

    var body: some View {
        Menu {
            if clipboard.active {
                Button("发送本机文字或图片", action: clipboard.sendLocal)
                if let remote = clipboard.remote {
                    Button("拷贝远端" + remote.title, action: clipboard.copyRemote)
                }
                Button("关闭剪贴板共享", action: clipboard.close)
            } else if clipboard.waiting {
                Text(clipboard.hostAllowed == false ? "等待对方开启剪贴板共享" : "正在连接剪贴板…")
                Button("取消连接", action: clipboard.close)
            } else {
                Button("连接剪贴板") { clipboard.open(endpoint) }
            }
        } label: {
            Label("剪贴板", systemImage: "doc.on.clipboard")
        }
    }
}
#endif
