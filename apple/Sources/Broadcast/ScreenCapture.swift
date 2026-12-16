#if canImport(ScreenCaptureKit) && compiler(>=6.4)
import ScreenCaptureKit
import VideoToolbox

/// iOS 27+ owns the capture in the app. No network listener is created until
/// the system picker has supplied a filter and capture has actually started.
@available(iOS 27.0, *)
@MainActor
final class ScreenCapture: NSObject, SCContentSharingPickerObserver, SCStreamDelegate, SCStreamOutput {
    private let host = BroadcastHost()
    private let picker = SCContentSharingPicker.shared
    private let name: String
    private var stream: SCStream?
    private var active = false
    var onChange: ((BroadcastState?) -> Void)?

    init(name: String) { self.name = name }

    func present() {
        guard picker.isAvailable else {
            onChange?(.ended("当前设备无法共享屏幕，请检查屏幕录制限制"))
            return
        }
        active = true
        picker.add(self)
        picker.isActive = true
        picker.present()
    }

    func stop() {
        guard active else { return }
        active = false
        picker.remove(self)
        picker.isActive = false
        host.onChange = nil
        host.stop()
        if let stream {
            self.stream = nil
            stream.stopCapture { _ in }
        }
    }

    private func finish(_ state: BroadcastState?) {
        guard active else { return }
        stop()
        onChange?(state)
    }

    nonisolated func contentSharingPicker(_ picker: SCContentSharingPicker, didCancelFor stream: SCStream?) {
        Task { @MainActor in
            if self.stream == nil { self.finish(nil) }
        }
    }

    nonisolated func contentSharingPickerStartDidFailWithError(_ error: Error) {
        Task { @MainActor in self.finish(.ended(error.localizedDescription)) }
    }

    nonisolated func contentSharingPicker(_ picker: SCContentSharingPicker, didUpdateWith filter: SCContentFilter,
                                         for stream: SCStream?) {
        Task { @MainActor [self] in
            guard self.active, self.stream == nil, stream == nil else { return }
            let config = SCStreamConfiguration()
            config.capturesAudio = false
            let capture = SCStream(filter: filter, configuration: config, delegate: self)
            self.stream = capture
            self.onChange?(.starting)
            do {
                try capture.addStreamOutput(self, type: .screen, sampleHandlerQueue: .main)
                try await capture.startCapture()
                guard self.active, self.stream === capture else {
                    try? await capture.stopCapture()
                    return
                }
                self.host.onChange = { [weak self] state in
                    if case .ended = state { self?.finish(state) }
                    else { self?.onChange?(state) }
                }
                self.host.start(name: self.name)
            } catch {
                self.finish(.ended(error.localizedDescription))
            }
        }
    }

    nonisolated func stream(_ stream: SCStream, didStopWithError error: Error) {
        Task { @MainActor in self.finish(.ended("系统已停止屏幕共享")) }
    }

    nonisolated func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer,
                            of type: SCStreamOutputType) {
        guard type == .screen, sampleBuffer.isValid else { return }
        let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false)
            as? [[SCStreamFrameInfo: Any]]
        let status = (attachments?.first?[.status] as? Int).flatMap(SCFrameStatus.init(rawValue:))
        let raw = (attachments?.first?[.videoOrientation] as? NSNumber)?.uint32Value ?? 1
        let orientation = CGImagePropertyOrientation(rawValue: raw) ?? .up
        MainActor.assumeIsolated {
            guard self.stream === stream else { return }
            switch status {
            case .idle: return
            case .blank, .suspended: host.pause(true)
            case .stopped: finish(.ended("系统已停止屏幕共享"))
            case .complete, .started, nil:
                host.pause(false)
                host.push(sampleBuffer, orientation: orientation)
            @unknown default: break
            }
        }
    }
}
#endif
