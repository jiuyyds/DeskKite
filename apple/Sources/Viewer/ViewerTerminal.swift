import SwiftUI

/// Exists only while the user has the terminal sheet open.
struct ViewerTerminal: View {
    let endpoint: ViewerEndpoint
    @Environment(\.dismiss) private var dismiss
    @State private var socket: ViewerSocket?
    @State private var ready = false
    @State private var status = "正在连接终端"
    @State private var output = ""
    @State private var command = ""
    @FocusState private var editing: Bool

    var body: some View {
        VStack(spacing: 12) {
            HStack {
                Label(status, systemImage: "terminal").lineLimit(1)
                Spacer()
                Button("中断") { socket?.send(["type": "interrupt"]) }.disabled(!ready)
                Button("清空") { output = "" }
                Button("完成") { dismiss() }
            }
            ScrollViewReader { reader in
                ScrollView {
                    Text(verbatim: output)
                        .font(.system(.callout, design: .monospaced))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Color.clear.frame(height: 1).id("bottom")
                }
                .onChange(of: output) { reader.scrollTo("bottom", anchor: .bottom) }
                .padding(12)
                .foregroundStyle(.white)
                .background(.black, in: RoundedRectangle(cornerRadius: 10))
            }
            HStack {
                TextField("输入远端命令", text: $command)
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    .submitLabel(.send)
                    #endif
                    .textFieldStyle(.roundedBorder)
                    .focused($editing)
                    .onSubmit(send)
                Button("发送", action: send).disabled(command.isEmpty)
            }
            .disabled(!ready)
        }
        .padding()
        #if os(macOS)
        .frame(minWidth: 510, idealWidth: 660, minHeight: 300, idealHeight: 440)
        #endif
        .onAppear(perform: start)
        .onDisappear { socket?.close(); socket = nil }
    }

    private func start() {
        guard let channel = ViewerSocket(endpoint, .terminal) else { dismiss(); return }
        socket = channel
        channel.open { message in
            guard case .string(let text) = message,
                  let info = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any] else { return }
            switch info["type"] as? String {
            case "ready":
                ready = true
                editing = true
                status = info["shell"] as? String ?? "终端已连接"
            case "output":
                output += info["data"] as? String ?? ""
                if output.utf8.count > 128 * 1024 { output = String(decoding: output.utf8.suffix(96 * 1024), as: UTF8.self) }
            case "error": output += "\n远端终端返回错误\n"
            default: break
            }
        } disconnected: {
            ready = false
            status = "终端已断开"
        }
    }

    private func send() {
        guard ready, !command.isEmpty else { return }
        socket?.send(["type": "input", "data": command + "\r\n"])
        command = ""
        editing = true
    }
}
