import SwiftUI

struct PairingView: View {
    @EnvironmentObject private var store: DeskStore
    @State private var code = ""
    #if os(iOS)
    @State private var showingShare = false
    #endif

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                if let pair = store.pairing {
                    active(pair)
                } else {
                    if store.account == nil {
                        LANPanel()
                        Divider()
                    }
                    Label("连接其他设备", systemImage: "display").font(.title2.bold())
                    Text("请输入对方在 SteedDesk 中生成的六位配对码。")
                        .foregroundStyle(.secondary)
                    TextField("配对码", text: $code)
                        .font(.title.monospaced().weight(.semibold)).multilineTextAlignment(.center)
                        .textFieldStyle(.roundedBorder).controlSize(.large)
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.characters)
                        .keyboardType(.asciiCapable)
                        #endif
                        .onChange(of: code) { _, value in
                            code = String(value.filter { $0.isASCII && ($0.isLetter || $0.isNumber) }.prefix(6)).uppercased()
                        }
                        .onSubmit { if Pairing.normalize(code) != nil { join() } }
                    QualityMenu()
                    LANPreference()
                    Button(action: join) {
                        Label("连接设备", systemImage: "link").frame(maxWidth: .infinity)
                    }.buttonStyle(.borderedProminent).controlSize(.large)
                        .disabled(Pairing.normalize(code) == nil || store.controlled)
                    #if os(macOS)
                    Divider()
                    Label("共享这台 Mac", systemImage: "rectangle.on.rectangle").font(.title2.bold())
                    Text("请只把配对码发给信任的人。同一局域网内可明文直连。连接后对方可以查看主屏幕，远控时会自动同步新复制的文字和图片。授权辅助功能后，对方还可操作键盘和鼠标。")
                        .foregroundStyle(.secondary)
                    HostPermissionSettings()
                    Button {
                        store.perform("正在创建临时协助") { try await store.beginPairing(code: nil) }
                    } label: {
                        Label("生成一次性配对码", systemImage: "key").frame(maxWidth: .infinity)
                    }.buttonStyle(.bordered).controlSize(.large).disabled(store.controlled)
                    #else
                    Divider()
                    Button { showingShare = true } label: {
                        Label("共享本机屏幕", systemImage: "rectangle.on.rectangle").frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.bordered).controlSize(.large)
                    .sheet(isPresented: $showingShare) { ScreenSharingView(name: store.name) }
                    Text("用六位配对码邀请另一台 iPhone 或 iPad 观看。对方无法操作本机。")
                        .font(.callout).foregroundStyle(.secondary)
                    #endif
                }
                if store.account == nil && store.pairing == nil {
                    Button {
                        store.stopHost()
                        store.page = .devices
                    } label: {
                        Label("返回登录", systemImage: "chevron.backward")
                    }.buttonStyle(.plain).foregroundStyle(.blue)
                }
            }
            .padding(24)
            .frame(maxWidth: 520)
            .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
    }

    private func join() {
        store.perform("正在加入临时网络") { try await store.beginPairing(code: code) }
    }

    @ViewBuilder
    private func active(_ pair: Pairing) -> some View {
        Label(store.peer.map { "已配对 · \($0)" } ?? "等待对方加入", systemImage: "link.circle.fill")
            .font(.headline).foregroundStyle(.blue)
        if pair.isHost {
            Text(pair.code).font(.system(size: 46, weight: .bold, design: .monospaced))
                .tracking(5).textSelection(.enabled).frame(maxWidth: .infinity)
            Text("仅将此码告知你信任的人。对方输入后即可查看屏幕。").foregroundStyle(.secondary)
        } else {
            Button("重新连接") {
                store.perform("正在连接") { try await store.connectPairing() }
            }.buttonStyle(.borderedProminent).controlSize(.large)
        }
        HStack {
            Label("剩余时间", systemImage: "clock")
            Spacer()
            Text(timerInterval: Date.distantPast...Date(timeIntervalSince1970: pair.expiresAt),
                 countsDown: true).monospacedDigit().multilineTextAlignment(.trailing)
        }
        Button(role: .destructive) { store.endPairing() } label: {
            Label("断开并销毁配对码", systemImage: "xmark.circle").frame(maxWidth: .infinity)
        }.buttonStyle(.bordered).controlSize(.large)
    }
}
