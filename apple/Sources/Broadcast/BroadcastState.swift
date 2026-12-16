import Foundation

enum BroadcastState: Codable, Equatable {
    case starting
    case waiting(code: String, until: Date, lanOnly: Bool)
    case sharing(viewer: String, until: Date, lan: Bool)
    case ended(String)
}

/// ReplayKit runs in a separate process. Only the invitation and its display
/// state cross this boundary. The temporary network credentials stay in memory.
struct BroadcastBridge {
    struct Request: Codable {
        let id: UUID
        let name: String
        let created: Date
    }

    private struct Report: Codable {
        let id: UUID
        let state: BroadcastState
        let updated: Date
    }

    let folder: URL
    private var requestFile: URL { folder.appendingPathComponent("broadcast-request.json") }
    private var reportFile: URL { folder.appendingPathComponent("broadcast-status.json") }
    private var request: Request? { read(requestFile) }
    private var report: Report? { read(reportFile) }

    static var shared: Self? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: "group.men.xiaojiu.deskkite")
            .map(Self.init(folder:))
    }

    private func read<T: Decodable>(_ url: URL) -> T? {
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(T.self, from: data)
    }

    func prepare(name: String) throws -> Request {
        let next = Request(id: UUID(), name: name, created: .now)
        try JSONEncoder().encode(next).write(to: requestFile, options: .atomic)
        try? FileManager.default.removeItem(at: reportFile)
        return next
    }

    func pending(at now: Date = .now) -> Request? {
        guard let request, (0..<300).contains(now.timeIntervalSince(request.created)),
              report?.id != request.id else { return nil }
        return request
    }

    func isCurrent(_ session: Request) -> Bool { request?.id == session.id }

    func cancel(_ session: Request) {
        guard isCurrent(session) else { return }
        try? FileManager.default.removeItem(at: requestFile)
        try? FileManager.default.removeItem(at: reportFile)
    }

    func publish(_ state: BroadcastState, for session: Request) -> Bool {
        guard isCurrent(session) else { return false }
        let update = Report(id: session.id, state: state, updated: .now)
        do {
            try JSONEncoder().encode(update).write(to: reportFile, options: .atomic)
            return true
        } catch { return false }
    }

    func state(for session: Request, at now: Date = .now) -> BroadcastState? {
        guard let report, report.id == session.id, isCurrent(session) else { return nil }
        if case .ended = report.state { return report.state }
        guard now.timeIntervalSince(report.updated) < 12 else { return .ended("系统广播已中断") }
        return report.state
    }
}
