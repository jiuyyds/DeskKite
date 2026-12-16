import Foundation

@main
struct BroadcastStateTests {
    static func main() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let bridge = BroadcastBridge(folder: folder)
        let now = Date()
        precondition(bridge.pending() == nil)
        let old = try bridge.prepare(name: "测试 iPhone")
        precondition(bridge.pending()?.id == old.id)
        precondition(bridge.pending(at: now.addingTimeInterval(301)) == nil)
        let current = try bridge.prepare(name: "测试 iPad")
        bridge.cancel(old)
        precondition(bridge.pending()?.id == current.id)
        precondition(!bridge.isCurrent(old))
        precondition(!bridge.publish(.starting, for: old))
        let expiry = now.addingTimeInterval(600)
        let waiting = BroadcastState.waiting(code: "BNJ782", until: expiry, lanOnly: false)
        precondition(bridge.publish(waiting, for: current))
        precondition(bridge.pending() == nil, "a second capture must not reuse the same request")
        precondition(bridge.state(for: current) == waiting)
        precondition(bridge.state(for: old) == nil)
        let live = BroadcastState.sharing(viewer: "iPad", until: expiry, lan: false)
        precondition(bridge.publish(live, for: current))
        precondition(bridge.state(for: current) == live)
        precondition(bridge.state(for: current, at: now.addingTimeInterval(20)) == .ended("系统广播已中断"))
        bridge.cancel(current)
        precondition(!bridge.isCurrent(current))
        precondition(!bridge.publish(waiting, for: current))
        precondition(bridge.state(for: current) == nil)
        print("Broadcast state tests passed")
    }
}
