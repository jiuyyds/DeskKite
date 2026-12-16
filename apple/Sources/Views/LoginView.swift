import SwiftUI

struct DeskLogo: View {
    var size: CGFloat = 52

    private static let logo: Image = {
        if let path = Bundle.main.path(forResource: "app-icon", ofType: "png") {
            #if os(macOS)
            if let image = NSImage(contentsOfFile: path) { return Image(nsImage: image) }
            #else
            if let image = UIImage(contentsOfFile: path) { return Image(uiImage: image) }
            #endif
        }
        return Image(systemName: "paperplane.fill")
    }()

    var body: some View {
        Self.logo
            .resizable().interpolation(.high)
            .frame(width: size, height: size)
            .shadow(color: .blue.opacity(0.2), radius: 7, y: 3)
            .accessibilityHidden(true)
    }
}

struct LoginView: View {
    @EnvironmentObject private var store: DeskStore
    @State private var email = ""
    @State private var code = ""
    @State private var password = ""
    @State private var deviceName = ""
    @State private var remember = true
    @State private var usePassword = false
    @State private var register = false
    @State private var retryAfter = Date.distantPast
    @State private var info: String?
    @Environment(\.colorScheme) private var appearance

    private var address: String { email.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var ready: Bool {
        address.contains("@") && !deviceName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
            (usePassword ? password.count >= 8 : code.count == 6)
    }

    var body: some View {
        GeometryReader { proxy in
            ScrollView {
                VStack(spacing: 22) {
                    HStack(spacing: 14) {
                        DeskLogo()
                        VStack(alignment: .leading, spacing: 4) {
                            Text("SteedDesk").font(.system(size: 26, weight: .bold, design: .rounded))
                            Text("安全连接你的远程桌面").font(.subheadline).foregroundStyle(.secondary)
                        }
                        Spacer()
                    }

                    Picker("登录方式", selection: $usePassword) {
                        Text("邮箱验证码").tag(false)
                        Text("密码").tag(true)
                    }
                    .pickerStyle(.segmented).labelsHidden()
                    .onChange(of: usePassword) { _, _ in info = nil }

                    VStack(alignment: .leading, spacing: 14) {
                        field("邮箱") {
                            TextField("name@example.com", text: $email)
                                .textContentType(.emailAddress)
                                .autocorrectionDisabled()
                                #if os(iOS)
                                .keyboardType(.emailAddress).textInputAutocapitalization(.never)
                                #endif
                        }
                        if usePassword {
                            field("密码") {
                                SecureField("至少 8 位", text: $password)
                                    .textContentType(register ? .newPassword : .password)
                            }
                            Toggle("注册新账号", isOn: $register)
                        } else {
                            field("验证码") {
                                HStack {
                                    TextField("6 位数字", text: $code)
                                        .textContentType(.oneTimeCode)
                                        #if os(iOS)
                                        .keyboardType(.numberPad)
                                        #endif
                                        .onChange(of: code) { _, value in
                                            code = String(value.filter { $0.isASCII && $0.isNumber }.prefix(6))
                                        }
                                    TimelineView(.periodic(from: .now, by: 1)) { clock in
                                        let wait = Int(ceil(retryAfter.timeIntervalSince(clock.date)))
                                        Button(wait > 0 ? "\(wait) 秒后重发" : "发送验证码", action: sendCode)
                                            .buttonStyle(.bordered).disabled(wait > 0 || !address.contains("@"))
                                            .fixedSize()
                                    }
                                }
                            }
                        }
                        if let info { Text(info).font(.callout).foregroundStyle(.secondary) }
                        field("本机名称") { TextField("设备名称", text: $deviceName) }
                        Toggle("记住登录状态", isOn: $remember)
                    }
                    .textFieldStyle(.roundedBorder)
                    .controlSize(.large)
                    .onSubmit { if ready { submit() } }

                    VStack(spacing: 14) {
                        Button(action: submit) {
                            Text(usePassword ? (register ? "注册并登录" : "登录") : "验证并登录")
                                .fontWeight(.semibold).frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.borderedProminent).disabled(!ready)
                        .keyboardShortcut(.defaultAction)
                        Divider()
                        Button { store.page = .pairing } label: {
                            Label("局域网直连或配对码协助", systemImage: "link").frame(maxWidth: .infinity)
                        }.buttonStyle(.bordered)
                    }.controlSize(.large)
                }
                .padding(proxy.size.width < 390 ? 20 : 28)
                .frame(maxWidth: 444)
                .background(.background, in: RoundedRectangle(cornerRadius: 22))
                .overlay(RoundedRectangle(cornerRadius: 22).stroke(.secondary.opacity(0.12)))
                .shadow(color: .black.opacity(0.06), radius: 16, y: 8)
                .padding(16)
                .frame(maxWidth: .infinity, minHeight: proxy.size.height)
            }
            .scrollDismissesKeyboard(.interactively)
            .background(
                LinearGradient(colors: [.cyan.opacity(0.13), .blue.opacity(appearance == .dark ? 0.13 : 0.045)],
                               startPoint: .topLeading, endPoint: .bottomTrailing).ignoresSafeArea()
            )
        }
        .onAppear { deviceName = store.name }
    }

    private func field<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.subheadline.weight(.medium))
            content().accessibilityLabel(title)
        }
    }

    private func sendCode() {
        store.perform("正在发送验证码") {
            let result: OTP = try await Core.call("send_otp", ["email": address])
            retryAfter = Date().addingTimeInterval(TimeInterval(max(1, result.retryAfter)))
            info = result.devCode.map { "开发环境验证码 \($0)" } ?? "验证码已发送，请查看邮箱"
        }
    }

    private func submit() {
        store.perform("正在登录") {
            let session: Account
            if usePassword {
                session = try await Core.call(register ? "register" : "login", ["email": address, "password": password])
            } else {
                session = try await Core.call("verify", ["email": address, "code": code])
            }
            password = ""
            code = ""
            try await store.signIn(session, name: deviceName, remember: remember)
        }
    }
}
