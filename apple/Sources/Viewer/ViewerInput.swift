import CoreGraphics
import Foundation
#if os(macOS)
import AppKit
#endif

// All peers use Windows VK values and DOM button numbers, regardless of local OS.
struct ViewerKey: Hashable {
    let vk: UInt16
    let extended: Bool

    init(vk: UInt16, extended: Bool? = nil) {
        self.vk = vk
        self.extended = extended ?? Self.extendedKeys.contains(vk)
    }

    private static let extendedKeys: Set<UInt16> = [
        0x13, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28,
        0x2c, 0x2d, 0x2e, 0x5b, 0x5c, 0x5d, 0x6f, 0xa3, 0xa5
    ]

    func packet(down: Bool) -> Data {
        Data([0x13, UInt8(truncatingIfNeeded: vk), UInt8(vk >> 8), down ? 1 : 0, extended ? 1 : 0])
    }

    private static let punctuation: [Character: (vk: UInt16, shift: Bool)] = {
        let codes: [UInt16] = [0xc0,0xbd,0xbb,0xdb,0xdd,0xdc,0xba,0xde,0xbc,0xbe,0xbf,48,49,50,51,52,53,54,55,56,57]
        var map: [Character: (UInt16, Bool)] = [" ": (32,false), "\n": (13,false), "\r": (13,false), "\t": (9,false)]
        for (key, vk) in zip("`-=[]\\;',./0123456789", codes) { map[key] = (vk, false) }
        for (key, vk) in zip("~_+{}|:\"<>?)!@#$%^&*(", codes) { map[key] = (vk, true) }
        return map
    }()

    static func ascii(_ character: Character) -> (vk: UInt16, shift: Bool)? {
        guard let byte = character.asciiValue else { return nil }
        switch byte {
        case 65...90: return (UInt16(byte), true)
        case 97...122: return (UInt16(byte) - 32, false)
        default: return punctuation[character]
        }
    }

    #if os(macOS)
    static let macKeyCodes: [UInt16: UInt16] = [
        // ANSI alphanumeric keys
        0:65,1:83,2:68,3:70,4:72,5:71,6:90,7:88,8:67,9:86,10:0xe2,11:66,
        12:81,13:87,14:69,15:82,16:89,17:84,18:49,19:50,20:51,21:52,22:54,
        23:53,24:0xbb,25:57,26:55,27:0xbd,28:56,29:48,30:0xdd,31:79,32:85,
        33:0xdb,34:73,35:80,36:13,37:76,38:74,39:0xde,40:75,41:0xba,42:0xdc,
        43:0xbc,44:0xbf,45:78,46:77,47:0xbe,48:9,49:32,50:0xc0,51:8,53:27,
        // Right/left Command, Shift, Caps Lock, Option, Control
        54:0x5c,55:0x5b,56:0xa0,57:0x14,58:0xa4,59:0xa2,60:0xa1,61:0xa5,62:0xa3,
        // Keypad
        65:0x6e,67:0x6a,69:0x6b,71:0x90,75:0x6f,76:13,78:0x6d,
        82:96,83:97,84:98,85:99,86:100,87:101,88:102,89:103,91:104,92:105,
        // F1–F20 and navigation
        122:112,120:113,99:114,118:115,96:116,97:117,98:118,100:119,101:120,109:121,
        103:122,111:123,105:124,107:125,113:126,106:127,64:128,79:129,80:130,90:131,
        114:45,115:36,116:33,117:46,119:35,121:34,123:37,124:39,125:40,126:38
    ]

    private static let byVK = Dictionary(uniqueKeysWithValues: macKeyCodes.compactMap { code, vk in
        code == 76 ? nil : (vk, code)
    })

    static func macKeyCode(vk: UInt16, extended: Bool) -> UInt16? {
        switch vk {
        case 0x0d: return extended ? 76 : 36
        case 0x10: return 56
        case 0x11: return extended ? 62 : 59
        case 0x12: return extended ? 61 : 58
        default: return byVK[vk]
        }
    }
    #else
    // USB HID Keyboard/Keypad usages from UIKey.keyCode, independent of the keyboard layout.
    static func hid(_ usage: Int) -> ViewerKey? {
        switch usage {
        case 4...29: return ViewerKey(vk: UInt16(usage - 4 + 65))
        case 30...38: return ViewerKey(vk: UInt16(usage - 30 + 49))
        case 58...69: return ViewerKey(vk: UInt16(usage - 58 + 112))
        case 89...97: return ViewerKey(vk: UInt16(usage - 89 + 97))
        default:
            guard let vk = hidOther[usage] else { return nil }
            return ViewerKey(vk: vk, extended: usage == 88 ? true : nil)
        }
    }

    private static let hidOther: [Int: UInt16] = [
        39:48,40:13,41:27,42:8,43:9,44:32,45:0xbd,46:0xbb,47:0xdb,48:0xdd,
        49:0xdc,50:0xe2,51:0xba,52:0xde,53:0xc0,54:0xbc,55:0xbe,56:0xbf,57:0x14,
        70:44,71:0x91,72:19,73:45,74:36,75:33,76:46,77:35,78:34,79:39,80:37,
        81:40,82:38,83:0x90,84:0x6f,85:0x6a,86:0x6d,87:0x6b,88:13,98:96,99:0x6e,
        100:0xe2,101:0x5d,224:0xa2,225:0xa0,226:0xa4,227:0x5b,228:0xa3,229:0xa1,230:0xa5,231:0x5c
    ]
    #endif
}

/// Tracks keys actually held on the remote machine. A shortcut must never release a physical modifier.
struct ViewerKeyboard {
    private var held = Set<ViewerKey>()

    func isDown(_ key: ViewerKey) -> Bool { held.contains(key) }

    mutating func key(_ key: ViewerKey, down: Bool) -> [Data] {
        if down { held.insert(key) }
        else if held.remove(key) == nil { return [] }
        return [key.packet(down: down)]
    }

    func chord(_ values: [UInt16]) -> [Data] {
        let pressed = values.map { ViewerKey(vk: $0) }.filter { !held.contains($0) }
        return pressed.map { $0.packet(down: true) } + pressed.reversed().map { $0.packet(down: false) }
    }

    // Each text frame is independently decodable. Editing keys stay on the VK path.
    func textPackets(_ text: String) -> [Data]? {
        var packets = [Data]()
        var chunk = ""
        func flush() {
            guard !chunk.isEmpty else { return }
            packets.append(Data([0x16]) + Data(chunk.utf8))
            chunk = ""
        }
        for character in text {
            switch character {
            case "\r", "\n", "\r\n", "\t":
                flush()
                packets += chord([character == "\t" ? 9 : 13])
            default:
                let value = String(character)
                guard ViewerInput.validText(value) else { return nil }
                if chunk.utf8.count + value.utf8.count > ViewerInput.textPayloadLimit { flush() }
                chunk.append(character)
            }
        }
        flush()
        return packets
    }

    mutating func releaseAll() -> [Data] {
        let releases = held.map { $0.packet(down: false) }
        held.removeAll()
        #if os(macOS)
        commands.removeAll()
        #endif
        return releases
    }

    #if os(macOS)
    // AppKit delivers flagsChanged before the letter. Sending Win immediately and then
    // releasing it for Ctrl+C would trigger Start, so wait until we know the shortcut.
    private enum CommandState { case pending, consumed }
    private var commands = [ViewerKey: CommandState]()

    mutating func command(_ vk: UInt16, active: Bool, windows: Bool) -> [Data] {
        let command = ViewerKey(vk: vk)
        guard windows else { return key(command, down: active && !isDown(command)) }
        if let state = commands.removeValue(forKey: command) {
            if isDown(command) { return key(command, down: false) }
            return state == .pending ? chord([vk]) : []
        }
        if active { commands[command] = .pending }
        return []
    }

    mutating func forwardCommands() -> [Data] {
        var packets = [Data]()
        for command in commands.keys where !isDown(command) {
            packets += key(command, down: true)
        }
        return packets
    }

    mutating func macDown(_ input: ViewerKey, flags: NSEvent.ModifierFlags, equivalent: Bool, windows: Bool) -> [Data] {
        let modifiers = flags.intersection([.command, .shift, .option, .control, .function])
        if windows, modifiers == .command, [67, 88, 86].contains(input.vk) {
            var packets = [Data]()
            for command in commands.keys {
                packets += key(command, down: false)
                commands[command] = .consumed
            }
            // AppKit can omit keyUp for a key equivalent. Send a complete Ctrl chord now.
            return packets + chord([0xa2, input.vk])
        }
        let prefix = forwardCommands()
        if equivalent {
            let command: UInt16 = isDown(ViewerKey(vk: 0x5c)) ? 0x5c : 0x5b
            return prefix + chord([command, input.vk])
        }
        return prefix + key(input, down: true)
    }
    #endif
}

enum ViewerInput {
    static let textPayloadLimit = 1024

    static func validText(_ text: String) -> Bool {
        (1...textPayloadLimit).contains(text.utf8.count) && !text.utf8.contains { $0 < 0x20 || $0 == 0x7f }
    }

    static func normalized(_ point: CGPoint, in bounds: CGRect, video: CGSize, clamp: Bool = false) -> CGPoint? {
        guard video.width > 0, video.height > 0, bounds.width > 0, bounds.height > 0 else { return nil }
        let scale = min(bounds.width / video.width, bounds.height / video.height)
        let x = 0.5 + (point.x - bounds.midX) / (video.width * scale)
        let y = 0.5 + (point.y - bounds.midY) / (video.height * scale)
        guard clamp || ((0...1).contains(x) && (0...1).contains(y)) else { return nil }
        return CGPoint(x: min(1, max(0, x)), y: min(1, max(0, y)))
    }

    private static func coordinates(_ point: CGPoint) -> Data {
        var data = Data()
        for value in [point.x, point.y] {
            withUnsafeBytes(of: Float(value).bitPattern.littleEndian) { data.append(contentsOf: $0) }
        }
        return data
    }

    static func move(to point: CGPoint) -> Data {
        Data([0x10]) + coordinates(point)
    }

    static func button(_ button: UInt8, down: Bool, at point: CGPoint) -> Data {
        Data([0x11, button, down ? 1 : 0]) + coordinates(point)
    }

    static func wheel(x: Int, y: Int) -> Data {
        var data = Data([0x12])
        for delta in [x, y] {
            withUnsafeBytes(of: Int16(clamping: delta).littleEndian) { data.append(contentsOf: $0) }
        }
        return data
    }
}
