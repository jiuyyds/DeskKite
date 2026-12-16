import SwiftUI

struct LANPreference: View {
    @EnvironmentObject private var store: DeskStore
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Toggle("连接时优先使用局域网", isOn: $store.preferLAN)
            Text("适用于同账号和配对码连接。直连使用明文传输，请仅在可信网络中启用。")
                .font(.caption).foregroundStyle(.secondary)
        }
    }
}

struct LANPanel: View {
    @EnvironmentObject private var store: DeskStore
    @State private var address = ""

    var body: some View {
        let nearby = store.lan.nearby(excluding: store.devices)
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Label("附近局域网设备", systemImage: "network").font(.headline)
                Spacer()
                Button(action: store.scanLAN) {
                    if store.scanningLAN { ProgressView().controlSize(.small) }
                    else { Label("扫描", systemImage: "arrow.clockwise") }
                }.buttonStyle(.bordered).disabled(store.scanningLAN)
            }
            if !store.lan.localIps.isEmpty {
                Text("本机地址 · " + store.lan.localIps.joined(separator: "、"))
                    .monospacedDigit().textSelection(.enabled)
            }
            #if os(macOS)
            if store.account == nil { SharingControl() }
            LANHostStatus(host: store.host)
            #endif
            if let issue = store.lan.issue {
                Text(issue).foregroundStyle(.orange)
            } else if nearby.isEmpty {
                Text("暂未发现其他设备。请检查本地网络权限，并确认对方已开启共享和局域网发现。")
                    .foregroundStyle(.secondary)
            }
            ForEach(nearby) { peer in
                HStack(spacing: 10) {
                    Image(systemName: peer.os == "macos" ? "laptopcomputer" : "desktopcomputer")
                        .font(.title2).foregroundStyle(.blue)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(peer.title).lineLimit(1).font(.headline)
                        Text(peer.lanIp).monospacedDigit().foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 4)
                    if peer.busy || !peer.allowRemote {
                        Text(peer.busy ? "忙碌" : "未开启远控").foregroundStyle(.secondary)
                    } else {
                        actions(LANInvitation(peer: peer, ip: peer.lanIp))
                    }
                }
                .padding(12)
                .background(.background, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(.secondary.opacity(0.18)))
            }
            DisclosureGroup("通过局域网 IP 请求连接") {
                HStack {
                    TextField("例如 192.168.1.20", text: $address)
                        .textFieldStyle(.roundedBorder).autocorrectionDisabled()
                        #if os(iOS)
                        .keyboardType(.numbersAndPunctuation)
                        #endif
                    let ip = address.trimmingCharacters(in: .whitespacesAndNewlines)
                    actions(LANInvitation(peer: nil, ip: ip))
                        .disabled(!ViewerEndpoint.isLANAddress(ip) || store.lan.localIps.contains(ip))
                }.padding(.top, 8)
            }
            Text("附近设备需对方确认。局域网直连使用明文传输，请仅在可信网络中使用。")
                .font(.caption).foregroundStyle(.secondary)
        }
        .font(.callout)
    }

    private func actions(_ invitation: LANInvitation) -> some View {
        HStack(spacing: 6) {
            Button("请求控制") { request(invitation, viewOnly: false) }
                .buttonStyle(.borderedProminent)
            Button { request(invitation, viewOnly: true) } label: {
                Label("仅观看", systemImage: "eye").labelStyle(.iconOnly)
            }.buttonStyle(.bordered).help("仅观看")
        }
        .fixedSize().disabled(store.controlled)
    }

    private func request(_ invitation: LANInvitation, viewOnly: Bool) {
        store.perform("等待 \(invitation.title) 确认") {
            try await store.requestLAN(invitation, viewOnly: viewOnly)
        }
    }
}

#if os(macOS)
private struct LANHostStatus: View {
    @ObservedObject var host: MacHost
    var body: some View {
        if let issue = host.lanIssue { Text(issue).foregroundStyle(.orange) }
    }
}
#endif
