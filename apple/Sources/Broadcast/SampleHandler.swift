import ReplayKit

/// iOS 17–26. ReplayKit serializes these callbacks on a private queue.
final class SampleHandler: RPBroadcastSampleHandler {
    @MainActor private var host: BroadcastHost?
    @MainActor private var control: Task<Void, Never>?

    // Submit/copy the pixel buffer before returning it to ReplayKit. Never
    // queue screen samples while waiting for the encoder or network.
    private func sync(_ work: @MainActor () -> Void) {
        if Thread.isMainThread { MainActor.assumeIsolated { work() } }
        else { DispatchQueue.main.sync { work() } }
    }

    override func broadcastStarted(withSetupInfo setupInfo: [String: NSObject]?) {
        sync {
            guard let bridge = BroadcastBridge.shared, let request = bridge.pending() else {
                finishBroadcastWithError(HostError("请先打开 SteedDesk 的「临时协助」并选择「共享本机屏幕」"))
                return
            }
            let host = BroadcastHost()
            self.host = host
            host.onChange = { [weak self] state in
                _ = bridge.publish(state, for: request)
                if case .ended(let message) = state, let self, let pending = self.host?.revocation {
                    self.control?.cancel()
                    self.host = nil
                    // Local access has already stopped. Give the request a
                    // bounded opportunity to reach the service before exit.
                    DispatchQueue.global(qos: .userInitiated).async {
                        _ = pending.wait(timeout: .now() + 1)
                        self.finishBroadcastWithError(HostError(message))
                    }
                }
            }
            host.start(name: request.name)
            control = Task { [weak host] in
                var ticks = 0
                while !Task.isCancelled {
                    do { try await Task.sleep(for: .milliseconds(250)) } catch { return }
                    guard let host else { return }
                    ticks += 1
                    guard bridge.isCurrent(request),
                          ticks % 12 != 0 || bridge.publish(host.state, for: request) else {
                        return host.stop()
                    }
                }
            }
        }
    }

    override func broadcastPaused() { sync { host?.pause(true) } }
    override func broadcastResumed() { sync { host?.pause(false) } }

    override func broadcastFinished() {
        var pending: DispatchGroup?
        sync {
            control?.cancel()
            control = nil
            if let host {
                // The system is already ending capture. Report completion without
                // calling finishBroadcastWithError a second time.
                self.host = nil
                host.stop()
                pending = host.revocation
            }
        }
        if !Thread.isMainThread { _ = pending?.wait(timeout: .now() + 1) }
    }

    override func processSampleBuffer(_ sampleBuffer: CMSampleBuffer, with sampleBufferType: RPSampleBufferType) {
        guard sampleBufferType == .video else { return }
        let raw = CMGetAttachment(sampleBuffer, key: RPVideoSampleOrientationKey as CFString,
                                  attachmentModeOut: nil) as? NSNumber
        let orientation = CGImagePropertyOrientation(rawValue: raw?.uint32Value ?? 1) ?? .up
        sync { host?.push(sampleBuffer, orientation: orientation) }
    }
}
