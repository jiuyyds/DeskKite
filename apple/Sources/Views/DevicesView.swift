import SwiftUI

struct DevicesView: View {
    @EnvironmentObject private var store: DeskStore
    @State private var removing: Device?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                HStack {
                    VStack(alignment: .leading, spacing: 5) {
                        Label(store.name, systemImage: "person.crop.circle").font(.headline)
                        Text(store.localIP.isEmpty ? "正在加入虚拟网络" : "本机 · \(store.localIP)")
                            .font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button { store.perform("刷新设备") { try await store.refresh() } } label: {
                        Label("刷新", systemImage: "arrow.clockwise")
                    }.buttonStyle(.bordered)
                }
                #if os(macOS)
                SharingControl()
                #endif
                Divider()
                HStack {
                    Text("远程设备").font(.title3.bold())
                    Spacer()
                    QualityMenu()
                }
                if store.devices.isEmpty {
                    ContentUnavailableView {
                        Label("暂无其他设备", systemImage: "desktopcomputer")
                    } description: {
                        Text("在另一台设备上登录相同账号，或使用配对码连接。")
                    } actions: {
                        Button("使用配对码") { store.page = .pairing }.buttonStyle(.bordered)
                    }
                } else {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 265), spacing: 16)], spacing: 16) {
                        ForEach(store.devices) { device in
                            DeviceCard(device: device) { removing = device }
                        }
                    }
                }
                Divider()
                LANPanel()
            }
            .padding(22)
            .frame(maxWidth: 1100)
            .frame(maxWidth: .infinity)
        }
        .refreshable {
            do { try await store.refresh() }
            catch { store.error = error.localizedDescription }
        }
        .confirmationDialog("从账号移除设备？", isPresented: Binding(
            get: { removing != nil }, set: { if !$0 { removing = nil } }
        ), titleVisibility: .visible, presenting: removing) { device in
            Button("移除 \(device.deviceName)", role: .destructive) {
                store.perform("正在移除设备") { try await store.remove(device) }
            }
            Button("取消", role: .cancel) {}
        } message: { _ in Text("设备重新登录后可以再次加入。") }
    }
}

private struct DeviceCard: View {
    @EnvironmentObject private var store: DeskStore
    let device: Device
    let remove: () -> Void

    private var icon: String {
        switch device.os {
        case "ios": return "iphone"
        case "macos": return "laptopcomputer"
        default: return "desktopcomputer"
        }
    }

    var body: some View {
        TimelineView(.periodic(from: .now, by: 10)) { clock in
            let now = clock.date.timeIntervalSince1970
            let lan = store.directRoutes?.target(for: device)
            let online = lan?.peer != nil || device.isOnline(at: now)
            let allowed = lan?.peer?.allowRemote ?? device.allowRemote
            let enabled = !store.controlled && device.canControl(myID: store.deviceID, now: now, lan: lan)
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 12) {
                    Image(systemName: icon).font(.title2)
                        .frame(width: 46, height: 46).foregroundStyle(.blue)
                        .background(.blue.opacity(0.09), in: RoundedRectangle(cornerRadius: 12))
                    VStack(alignment: .leading, spacing: 5) {
                        Text(device.deviceName).font(.headline).lineLimit(1)
                        HStack(spacing: 5) {
                            Circle().fill(online ? .green : .gray).frame(width: 7, height: 7)
                            if let peer = lan?.peer {
                                Text(peer.busy ? "局域网 · 忙碌" : "局域网在线")
                            } else if online { Text("在线") }
                            else { Text(Date(timeIntervalSince1970: device.lastSeenAt), style: .relative) + Text("前在线") }
                        }.font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Menu {
                        if !device.isIOS {
                            Button("仅观看") {
                                store.perform("正在连接 \(device.deviceName)") {
                                    try await store.connect(device, viewOnly: true)
                                }
                            }.disabled(!enabled)
                        }
                        Button("移除设备", role: .destructive, action: remove)
                    } label: { Image(systemName: "ellipsis").frame(width: 24, height: 28) }
                        .menuStyle(.borderlessButton).fixedSize()
                        .accessibilityLabel("管理设备")
                }
                HStack {
                    Text(device.os == "macos" ? "macOS" : device.os == "ios" ? "iOS" : device.os.capitalized)
                    Spacer()
                    Text(lan?.peer?.lanIp ?? device.virtualIp ?? lan?.ips.first ?? "等待分配地址").monospacedDigit()
                }
                .font(.callout).foregroundStyle(.secondary)
                Group {
                    if device.isIOS {
                        Button { store.page = .pairing } label: {
                            Label("输入配对码观看", systemImage: "eye").frame(maxWidth: .infinity)
                        }.disabled(store.controlled)
                    } else {
                        Button {
                            store.perform("正在连接 \(device.deviceName)") { try await store.connect(device) }
                        } label: {
                            Label(allowed ? "控制桌面" : "未开启远控",
                                  systemImage: allowed ? "play.fill" : "lock.fill").frame(maxWidth: .infinity)
                        }.disabled(!enabled)
                    }
                }
                .buttonStyle(.borderedProminent).controlSize(.large)
            }
            .padding(18)
            .background(.background, in: RoundedRectangle(cornerRadius: 16))
            .overlay(RoundedRectangle(cornerRadius: 16).stroke(.secondary.opacity(0.18)))
        }
    }
}

struct QualityMenu: View {
    @EnvironmentObject private var store: DeskStore
    var body: some View {
        Picker("画质", selection: $store.quality) {
            ForEach(Quality.allCases, id: \.self) { value in Text(value.title).tag(value) }
        }.pickerStyle(.menu).fixedSize()
    }
}

struct SettingsView: View {
    @EnvironmentObject private var store: DeskStore
    @State private var name = ""
    @State private var confirm = false

    var body: some View {
        Form {
            Section("账号与设备") {
                LabeledContent("账号", value: store.account?.user.email ?? "")
                TextField("本机名称", text: $name)
                Button("保存名称") {
                    store.perform("正在保存") { try await store.update(name: name); name = store.name }
                }.disabled(name == store.name || name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                LabeledContent("虚拟地址", value: store.localIP.isEmpty ? "未连接" : store.localIP)
            }
            Section("远程桌面") {
                QualityMenu()
                LANPreference()
            }
            #if os(macOS)
            Section("共享本机") {
                SharingControl()
                Toggle("允许其他账号的局域网设备发现这台 Mac", isOn: $store.lanDiscoverable)
                Text("开启共享后，附近设备可以发起请求，每次都需你同意。关闭发现后，同账号和配对码仍可直连。")
                    .font(.caption).foregroundStyle(.secondary)
                HostPermissionSettings()
            }
            #endif
            Section {
                Button("退出登录", role: .destructive) { confirm = true }
            } footer: {
                Text("SteedDesk \(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "")")
            }
        }
        .formStyle(.grouped)
        .onAppear { name = store.name }
        .confirmationDialog("退出登录并断开连接？", isPresented: $confirm, titleVisibility: .visible) {
            Button("退出登录", role: .destructive) { store.perform("正在退出") { try await store.signOut() } }
            Button("取消", role: .cancel) {}
        }
    }
}
