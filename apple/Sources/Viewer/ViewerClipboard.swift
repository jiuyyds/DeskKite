import SwiftUI
import UniformTypeIdentifiers

/// Desktop sessions start bidirectional sharing after the first video handshake.
/// iOS only reads/writes the pasteboard when the user presses Send or Copy.
@MainActor
final class ViewerClipboard: ObservableObject {
    private var endpoint: ViewerEndpoint?
    private var socket: ViewerSocket?
    private var channel: ClipboardChannel?
    private var timer: Task<Void, Never>?
    private var retries = 0
    @Published private(set) var waiting = false
    @Published private(set) var active = false
    @Published private(set) var hostAllowed: Bool?
    @Published var notice: String?
    #if os(macOS)
    private let board: NSPasteboard

    init(board: NSPasteboard? = nil) { self.board = board ?? .general }
    #else
    @Published private(set) var remote: ClipboardChannel.Item?
    #endif

    func open(_ endpoint: ViewerEndpoint) {
        guard !endpoint.viewOnly, self.endpoint == nil else { return }
        self.endpoint = endpoint
        waiting = true
        connect()
    }

    func updateHostPermission(_ allowed: Bool) {
        guard hostAllowed != allowed else { return }
        hostAllowed = allowed
        guard endpoint != nil else { return }
        if !allowed {
            resetChannel()
            waiting = true
            notice = "等待对方开启剪贴板共享"
        } else {
            connect()
        }
    }

    private func connect() {
        guard let endpoint, socket == nil else { return }
        if hostAllowed == false {
            notice = "等待对方开启剪贴板共享"
            return
        }
        timer?.cancel()
        guard let socket = ViewerSocket(endpoint, .clipboard) else { return }
        self.socket = socket
        let channel = ClipboardChannel(role: .controller) { [weak socket] opcode, data in
            if opcode == 2 { socket?.send(data) }
            else { socket?.sendText(data) }
        }
        self.channel = channel
        #if os(macOS)
        channel.board = board
        channel.onIssue = { [weak self] issue in self?.notice = issue }
        #endif
        channel.onReady = { [weak self] in
            guard let self else { return }
            self.timer?.cancel()
            self.retries = 0
            self.waiting = false
            self.active = true
            #if os(macOS)
            self.notice = "已连接剪贴板，新复制的文字和图片将自动同步"
            #else
            self.notice = "剪贴板已连接，可手动发送或拷贝"
            #endif
        }
        channel.onItem = { [weak self] item in
            guard let self else { return }
            #if os(macOS)
            self.notice = "远端" + item.title + "已同步，可在本机粘贴"
            #else
            self.remote = item
            self.notice = "已收到远端" + item.title + "，可从剪贴板菜单拷贝"
            #endif
        }
        socket.open { [weak channel] message in
            switch message {
            case .string(let text): channel?.receive(1, Data(text.utf8))
            case .data(let bytes): channel?.receive(2, bytes)
            @unknown default: break
            }
        } disconnected: { [weak self] in self?.connectionLost() }
        timer = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(10)) } catch { return }
            self?.connectionLost()
        }
        channel.start()
    }

    private func connectionLost() {
        resetChannel()
        #if os(macOS)
        if endpoint != nil {
            waiting = true
            if retries == 0 { notice = "剪贴板未连接，正在自动重试" }
            retries = min(retries + 1, 4)
            let delay = 1 << (retries - 1)
            timer = Task { [weak self] in
                do { try await Task.sleep(for: .seconds(delay)) } catch { return }
                self?.connect()
            }
            return
        }
        #endif
        close()
        notice = "剪贴板连接已关闭"
    }

    private func resetChannel() {
        timer?.cancel()
        timer = nil
        channel?.stop()
        channel = nil
        socket?.close()
        socket = nil
        active = false
        #if os(iOS)
        remote = nil
        #endif
    }

    func close() {
        endpoint = nil
        resetChannel()
        retries = 0
        waiting = false
        notice = nil
    }

    func endSession() {
        close()
        hostAllowed = nil
    }

    #if os(iOS)
    func copyRemote() {
        guard active, let remote else { return }
        switch remote {
        case .text(let text): UIPasteboard.general.string = text
        case .png(let png): UIPasteboard.general.setData(png, forPasteboardType: UTType.png.identifier)
        }
        notice = "已将远端" + remote.title + "拷贝到本机"
    }

    func sendLocal() {
        guard active, let channel else { return }
        let sent: Bool
        let board = UIPasteboard.general
        if let text = board.string, !text.isEmpty { sent = channel.publish(.text(text)) }
        else if let image = board.image?.pngData() { sent = channel.publish(.png(image)) }
        else { sent = false }
        notice = sent ? "正在发送到远端剪贴板" : "请复制不超过 4 MB 的文字或 20 MB 的图片"
    }
    #endif
}
