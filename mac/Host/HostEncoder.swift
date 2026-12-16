import Foundation
import VideoToolbox

struct HostEncodedFrame {
    let packet: Data
    let codec: String?

    /// Convert length-prefixed VideoToolbox samples to the Annex B access units in protocol/video.rs.
    init(sample: CMSampleBuffer, timestamp: UInt64) throws {
        let invalid = HostError("无法读取 VideoToolbox 编码结果")
        guard let format = sample.formatDescription, let block = sample.dataBuffer else { throw invalid }
        let size = CMVideoFormatDescriptionGetDimensions(format)
        let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [NSDictionary]
        let keyframe = attachments?.first?[kCMSampleAttachmentKey_NotSync] as? Bool != true
        var data = Data(capacity: 128 + block.dataLength)
        data.append(contentsOf: [1, keyframe ? 1 : 0])
        withUnsafeBytes(of: UInt16(size.width).littleEndian) { data.append(contentsOf: $0) }
        withUnsafeBytes(of: UInt16(size.height).littleEndian) { data.append(contentsOf: $0) }
        withUnsafeBytes(of: timestamp.littleEndian) { data.append(contentsOf: $0) }

        let startCode: [UInt8] = [0, 0, 0, 1]
        guard let prefix = format.nalUnitHeaderLength, (1...4).contains(prefix) else { throw invalid }
        let hevc = format.mediaSubType == .hevc
        var name: String?
        if keyframe {
            guard format.parameterSets.count >= (hevc ? 3 : 2) else { throw invalid }
            for bytes in format.parameterSets {
                guard let first = bytes.first else { throw invalid }
                if hevc, (first >> 1) & 0x3f == 33 {
                    name = Self.hevcName(bytes)
                } else if !hevc, first & 0x1f == 7, bytes.count >= 4 {
                    name = String(format: "avc1.%02X%02X%02X", bytes[1], bytes[2], bytes[3])
                }
                data.append(contentsOf: startCode)
                data.append(bytes)
            }
            guard name != nil else { throw invalid }
        }
        let source = try block.dataBytes()
        var offset = 0
        while offset < source.count {
            guard offset + prefix <= source.count else { throw invalid }
            var length = 0
            for _ in 0..<prefix {
                length = (length << 8) | Int(source[offset])
                offset += 1
            }
            guard length > 0, offset + length <= source.count else { throw invalid }
            data.append(contentsOf: startCode)
            data.append(contentsOf: source[offset..<(offset + length)])
            offset += length
        }
        packet = data
        codec = name
    }

    // RFC 6381 codec string from HEVC profile_tier_level. Strip emulation prevention bytes.
    private static func hevcName(_ sps: Data) -> String? {
        var rbsp = [UInt8]()
        var zeros = 0
        for byte in sps.dropFirst(2) {
            if byte == 3 && zeros >= 2 { zeros = 0; continue }
            rbsp.append(byte)
            zeros = byte == 0 ? zeros + 1 : 0
            if rbsp.count == 13 { break }
        }
        guard rbsp.count == 13, rbsp[1] & 31 != 0, rbsp[12] != 0 else { return nil }
        let tier = rbsp[1] & 32 == 0 ? "L" : "H"
        var compatibility: UInt32 = 0
        for byte in rbsp[2...5] {
            for bit in 0..<8 {
                compatibility = (compatibility >> 1) | UInt32((byte >> (7 - bit)) & 1) << 31
            }
        }
        var constraints = Array(rbsp[6...11])
        while constraints.last == 0 { constraints.removeLast() }
        let suffix = constraints.map { String(format: ".%02X", $0) }.joined()
        return "hev1.\(rbsp[1] & 31).\(String(compatibility, radix: 16, uppercase: true)).\(tier)\(rbsp[12])\(suffix)"
    }
}

@MainActor
final class HostEncoder {
    private let session: VTCompressionSession
    let width: Int
    let height: Int
    let hevc: Bool
    var family: String { hevc ? "HEVC" : "H.264" }

    init(width: Int, height: Int, fps: Int, bitrate: Int, hevc: Bool) throws {
        var created: VTCompressionSession?
        let codec = hevc ? kCMVideoCodecType_HEVC : kCMVideoCodecType_H264
        let status = VTCompressionSessionCreate(
            allocator: nil, width: Int32(width), height: Int32(height), codecType: codec,
            encoderSpecification: nil, imageBufferAttributes: nil, compressedDataAllocator: nil,
            outputCallback: nil, refcon: nil, compressionSessionOut: &created
        )
        guard status == noErr, let created else { throw HostError("无法创建视频编码器（\(status)）") }
        session = created
        self.width = width
        self.height = height
        self.hevc = hevc
        let settings: [CFString: Any] = [
            kVTCompressionPropertyKey_RealTime: true,
            kVTCompressionPropertyKey_AllowFrameReordering: false,
            kVTCompressionPropertyKey_ProfileLevel: hevc ? kVTProfileLevel_HEVC_Main_AutoLevel : kVTProfileLevel_H264_Main_AutoLevel,
            kVTCompressionPropertyKey_AverageBitRate: bitrate * 1_000,
            kVTCompressionPropertyKey_ExpectedFrameRate: fps,
            kVTCompressionPropertyKey_MaxKeyFrameInterval: fps * 2
        ]
        guard VTSessionSetProperties(created, propertyDictionary: settings as CFDictionary) == noErr,
              VTCompressionSessionPrepareToEncodeFrames(created) == noErr else {
            throw HostError("无法初始化视频编码参数")
        }
    }

    deinit { VTCompressionSessionInvalidate(session) }

    func setBitrate(_ kbps: Int) {
        VTSessionSetProperty(session, key: kVTCompressionPropertyKey_AverageBitRate, value: (kbps * 1000) as NSNumber)
    }

    func encode(_ image: CVPixelBuffer, timestamp: UInt64, force: Bool,
                completion: @escaping @Sendable (Result<HostEncodedFrame, Error>) -> Void) {
        let properties = [kVTEncodeFrameOptionKey_ForceKeyFrame: force] as CFDictionary
        let result = VTCompressionSessionEncodeFrame(
            session, imageBuffer: image,
            presentationTimeStamp: CMTime(value: Int64(timestamp), timescale: 1_000_000),
            duration: .invalid, frameProperties: properties, infoFlagsOut: nil
        ) { status, _, sample in
            guard status == noErr, let sample else {
                return completion(.failure(HostError("视频编码失败（\(status)）")))
            }
            completion(Result { try HostEncodedFrame(sample: sample, timestamp: timestamp) })
        }
        if result != noErr { completion(.failure(HostError("无法提交视频帧（\(result)）"))) }
    }
}
