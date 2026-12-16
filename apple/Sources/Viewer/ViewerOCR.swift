import SwiftUI
import CoreImage
import VideoToolbox
import Vision

struct ViewerSnapshot: Identifiable, Sendable {
    let id = UUID()
    let image: CGImage

    func oriented(_ orientation: CGImagePropertyOrientation) -> ViewerSnapshot {
        guard orientation != .up else { return self }
        let rotated = CIImage(cgImage: image).oriented(orientation)
        guard let result = CIContext().createCGImage(rotated, from: rotated.extent) else { return self }
        return ViewerSnapshot(image: result)
    }

    static func capture(_ pixels: CVPixelBuffer) -> ViewerSnapshot? {
        var frame: CGImage?
        guard VTCreateCGImageFromCVPixelBuffer(pixels, options: nil, imageOut: &frame) == noErr,
              let frame else { return nil }
        return ViewerSnapshot(image: frame)
    }

    // The display renderer may not expose a pixel buffer. Decode one requested sync sample instead.
    @MainActor static func decode(_ sample: CMSampleBuffer) async -> ViewerSnapshot? {
        guard let format = sample.formatDescription else { return nil }
        var decoder: VTDecompressionSession?
        let status = VTDecompressionSessionCreate(allocator: nil, formatDescription: format,
            decoderSpecification: nil, imageBufferAttributes: nil, outputCallback: nil, decompressionSessionOut: &decoder)
        guard status == noErr, let decoder else { return nil }
        defer { VTDecompressionSessionInvalidate(decoder) }
        return await withCheckedContinuation { continuation in
            let result = VTDecompressionSessionDecodeFrame(decoder, sampleBuffer: sample,
                flags: [._EnableAsynchronousDecompression], infoFlagsOut: nil) { status, _, pixels, _, _ in
                continuation.resume(returning: status == noErr ? pixels.flatMap(Self.capture) : nil)
            }
            if result != noErr { continuation.resume(returning: nil) }
        }
    }

    // A normalized top-left selection stays accurate through window resizes and rotation.
    func recognize(_ selection: CGRect) async throws -> String {
        let region = selection.applying(CGAffineTransform(scaleX: CGFloat(image.width), y: CGFloat(image.height)))
        let input = selection.isNull ? image : (image.cropping(to: region.integral) ?? image)
        let request = VNRecognizeTextRequest()
        request.recognitionLanguages = ["zh-Hans", "en-US"]
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = false
        try VNImageRequestHandler(cgImage: input).perform([request])
        return (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }.joined(separator: "\n")
    }
}

struct ViewerOCR: View {
    let snapshot: ViewerSnapshot
    @Environment(\.dismiss) private var dismiss
    @State private var selection = CGRect.null
    @State private var area = CGRect.null
    @State private var text = ""
    @State private var status = "正在识别…"
    @State private var copied = false

    var body: some View {
        VStack(spacing: 12) {
            HStack {
                Label("本机文字识别", systemImage: "text.viewfinder").font(.headline)
                Spacer()
                Button("完成") { dismiss() }
            }
            Image(decorative: snapshot.image, scale: 1)
                .resizable()
                .scaledToFit()
                .overlay {
                    GeometryReader { proxy in
                        let size = proxy.size
                        let scale = CGAffineTransform(scaleX: size.width, y: size.height)
                        ZStack(alignment: .topLeading) {
                            Color.clear
                            if !selection.isNull {
                                let rect = selection.applying(scale)
                                Rectangle().fill(.blue.opacity(0.18)).border(.blue, width: 2)
                                    .frame(width: rect.width, height: rect.height)
                                    .offset(x: rect.minX, y: rect.minY)
                            }
                        }
                        .contentShape(Rectangle())
                        .gesture(DragGesture(minimumDistance: 3).onChanged { drag in
                            let box = CGRect(origin: drag.startLocation, size: drag.translation).standardized
                            selection = box.intersection(CGRect(origin: .zero, size: size)).applying(scale.inverted())
                        }.onEnded { _ in
                            if selection.width < 0.01 || selection.height < 0.01 { selection = .null }
                            area = selection
                        })
                    }
                }
            HStack {
                Text("拖动框选文字区域").foregroundStyle(.secondary)
                Spacer()
                Button("整张画面") { selection = .null; area = .null }.disabled(selection.isNull)
            }
            .font(.callout)
            TextEditor(text: $text)
                .autocorrectionDisabled()
                .frame(minHeight: 72, idealHeight: 110, maxHeight: 160)
                .border(.secondary.opacity(0.3))
            HStack {
                Text(status).font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button(copied ? "已拷贝" : "拷贝全部") {
                    #if os(macOS)
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                    #else
                    UIPasteboard.general.string = text
                    #endif
                    copied = true
                }.disabled(text.isEmpty)
            }
        }
        .padding()
        #if os(macOS)
        .frame(minWidth: 470, idealWidth: 720, minHeight: 390, idealHeight: 580)
        #endif
        .task(id: area) {
            text = ""
            status = "正在识别…"
            do {
                let result = try await snapshot.recognize(area)
                guard !Task.isCancelled else { return }
                text = result
                status = result.isEmpty ? "未识别到文字" : "可选取或编辑文字"
            } catch {
                if !Task.isCancelled { status = "无法识别文字，请重新框选" }
            }
        }
        .onChange(of: text) { copied = false }
    }
}
