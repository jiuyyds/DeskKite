import CoreMedia
import Foundation

/// Converts one SteedDesk Annex B access unit to the length-prefixed format AVFoundation accepts.
struct ViewerVideo {
    let hevc: Bool
    private(set) var size = CGSize.zero
    private var format: CMVideoFormatDescription?
    private var parameterSets = [Data]()

    enum PacketError: Error {
        case invalid, missingKeyframe
    }

    init(hevc: Bool) {
        self.hevc = hevc
    }

    mutating func sample(_ wire: Data) throws -> CMSampleBuffer {
        try wire.withUnsafeBytes { bytes in
            guard bytes.count > 14, bytes[0] == 1 else { throw PacketError.invalid }
            let key = bytes[1] & 1 == 1
            let width = UInt16(littleEndian: bytes.loadUnaligned(fromByteOffset: 2, as: UInt16.self))
            let height = UInt16(littleEndian: bytes.loadUnaligned(fromByteOffset: 4, as: UInt16.self))
            let timestamp = UInt64(littleEndian: bytes.loadUnaligned(fromByteOffset: 6, as: UInt64.self))
            guard width > 0, height > 0, timestamp <= Int64.max else { throw PacketError.invalid }
            let dimensions = CGSize(width: Int(width), height: Int(height))
            guard key || (format != nil && dimensions == size) else { throw PacketError.missingKeyframe }

            var sets: [Int: Data] = [:]
            var slices = [Range<Int>]()
            var length = 0
            var hasPicture = false
            for range in try Self.nals(bytes) {
                guard range.count > (hevc ? 2 : 1) else { throw PacketError.invalid }
                let kind = Int(hevc ? ((bytes[range.lowerBound] >> 1) & 0x3f) : (bytes[range.lowerBound] & 0x1f))
                if (hevc ? 32...34 : 7...8).contains(kind) {
                    sets[kind] = Data(bytes[range])
                } else {
                    if hevc ? kind < 32 : (1...5).contains(kind) { hasPicture = true }
                    slices.append(range)
                    length += 4 + range.count
                }
            }
            guard hasPicture else { throw PacketError.invalid }
            if key {
                let next = (hevc ? 32...34 : 7...8).compactMap { sets[$0] }
                if next.count == (hevc ? 3 : 2), next != parameterSets {
                    let desc = try hevc ? CMVideoFormatDescription(hevcParameterSets: next)
                                        : CMVideoFormatDescription(h264ParameterSets: next)
                    let actual = desc.dimensions
                    guard (1...8192).contains(actual.width), (1...8192).contains(actual.height),
                          abs(Int(actual.width) - Int(width)) <= 16,
                          abs(Int(actual.height) - Int(height)) <= 16 else { throw PacketError.invalid }
                    format = desc
                    parameterSets = next
                } else if size != dimensions || (!next.isEmpty && next != parameterSets) {
                    throw PacketError.missingKeyframe
                }
                size = dimensions
            }
            guard let format else { throw PacketError.missingKeyframe }

            // Write all NALs into a single Core Media-owned block. No pointers outlive wire.
            let block = try CMBlockBuffer(length: length, flags: .assureMemoryNow)
            try block.withUnsafeMutableBytes { output in
                var cursor = 0
                for nal in slices {
                    output.storeBytes(of: UInt32(nal.count).bigEndian, toByteOffset: cursor, as: UInt32.self)
                    cursor += 4
                    output[cursor..<(cursor + nal.count)].copyBytes(from: bytes[nal])
                    cursor += nal.count
                }
            }
            let pts = CMTime(value: Int64(timestamp), timescale: 1_000_000)
            let timing = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: pts, decodeTimeStamp: .invalid)
            let sample = try CMSampleBuffer(dataBuffer: block, formatDescription: format, numSamples: 1,
                                            sampleTimings: [timing], sampleSizes: [length])
            sample.sampleAttachments[0][.displayImmediately] = true
            sample.sampleAttachments[0][.notSync] = !key
            return sample
        }
    }

    // Accept both three- and four-byte start codes. The transport header is not part of the bitstream.
    private static func nals(_ bytes: UnsafeRawBufferPointer) throws -> [Range<Int>] {
        var result = [Range<Int>]()
        guard let base = bytes.baseAddress else { throw PacketError.invalid }
        var cursor = 16
        var start: Int?
        while cursor < bytes.count, let hit = memchr(base + cursor, 1, bytes.count - cursor) {
            let end = base.distance(to: UnsafeRawPointer(hit))
            cursor = end + 1
            guard bytes[end - 1] == 0 && bytes[end - 2] == 0 else { continue }
            var prefix = end - 2
            while prefix > 14 && bytes[prefix - 1] == 0 { prefix -= 1 }
            if let start {
                guard start < prefix, result.count < 1024 else { throw PacketError.invalid }
                result.append(start..<prefix)
            } else if prefix != 14 {
                throw PacketError.invalid
            }
            start = cursor
        }
        guard let start, start < bytes.count else { throw PacketError.invalid }
        result.append(start..<bytes.count)
        return result
    }
}
