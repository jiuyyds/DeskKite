import AppKit

enum HostInputPacket: Equatable {
    case move(CGPoint)
    case relative(Int32, Int32)
    case button(CGMouseButton, Bool, CGPoint?)
    case wheel(Int32, Int32)
    case key(CGKeyCode, Bool)
    case text(String)

    // Older Windows viewers signal pointer lock only through the packet format.
    var relativePointer: Bool? {
        switch self {
        case .relative: return true
        case .move: return false
        case .button(_, _, let point): return point == nil
        case .wheel, .key, .text: return nil
        }
    }

    init?(_ bytes: Data, area: CGRect) {
        guard !area.isEmpty, let kind = bytes.first else { return nil }
        if kind == 0x16 {
            let payload = bytes.dropFirst()
            guard payload.count <= ViewerInput.textPayloadLimit else { return nil }
            // Preserve a leading U+FEFF and reject malformed UTF-8 instead of inserting replacement characters.
            let text = String(decoding: payload, as: UTF8.self)
            guard text.utf8.elementsEqual(payload), ViewerInput.validText(text) else { return nil }
            self = .text(text)
            return
        }
        guard bytes.count <= 11 else { return nil }
        let data = [UInt8](bytes)
        func point(_ offset: Int) -> CGPoint? {
            func value(_ i: Int) -> CGFloat {
                let bits = data.withUnsafeBytes { $0.loadUnaligned(fromByteOffset: i, as: UInt32.self) }
                return CGFloat(Float(bitPattern: UInt32(littleEndian: bits)))
            }
            let x = value(offset), y = value(offset + 4)
            guard x.isFinite, y.isFinite else { return nil }
            return CGPoint(x: area.minX + min(area.width - 1, max(0, x * area.width)),
                           y: area.minY + min(area.height - 1, max(0, y * area.height)))
        }
        func word(_ i: Int) -> UInt16 { UInt16(data[i]) | UInt16(data[i + 1]) << 8 }
        switch kind {
        case 0x10 where data.count >= 9:
            guard let p = point(1) else { return nil }
            self = .move(p)
        case 0x11 where data.count >= 11, 0x15 where data.count >= 3:
            let buttons: [CGMouseButton] = [.left, .center, .right]
            guard data[1] < buttons.count else { return nil }
            let position = kind == 0x11 ? point(3) : nil
            guard kind != 0x11 || position != nil else { return nil }
            self = .button(buttons[Int(data[1])], data[2] != 0, position)
        case 0x12 where data.count >= 5, 0x14 where data.count >= 5:
            let x = Int32(Int16(bitPattern: word(1)))
            let y = Int32(Int16(bitPattern: word(3)))
            self = kind == 0x12 ? .wheel(x, y) : .relative(x, y)
        case 0x13 where data.count >= 5:
            guard let code = ViewerKey.macKeyCode(vk: word(1), extended: data[4] != 0) else { return nil }
            self = .key(code, data[3] != 0)
        default: return nil
        }
    }
}

struct HostKeyboard {
    // ANSI C, V and X, after the Windows VK to Mac key code conversion.
    private static let clipboardKeys: Set<CGKeyCode> = [8, 9, 7]
    private var keys = Set<CGKeyCode>()
    private var translated = Set<CGKeyCode>()

    var modifiers: CGEventFlags {
        var flags = CGEventFlags()
        for key in keys {
            switch key {
            case 54, 55: flags.insert(.maskCommand)
            case 56, 60: flags.insert(.maskShift)
            case 58, 61: flags.insert(.maskAlternate)
            case 59, 62: flags.insert(.maskControl)
            default: break
            }
        }
        return flags
    }

    mutating func update(_ code: CGKeyCode, down: Bool, windowsController: Bool) -> CGEventFlags? {
        if down {
            if keys.insert(code).inserted, windowsController,
               Self.clipboardKeys.contains(code), modifiers == .maskControl {
                translated.insert(code)
            }
        } else if keys.remove(code) == nil { return nil }

        // Only replace the letter's flags. No synthetic Command key is held,
        // and releasing Ctrl first cancels the mapping even during key repeat.
        let flags = modifiers
        if !flags.contains(.maskControl) { translated.removeAll() }
        let mapped = down ? translated.contains(code) : translated.remove(code) != nil
        return mapped && flags == .maskControl ? .maskCommand : flags
    }

    mutating func releaseAll() -> Set<CGKeyCode> {
        defer { self = HostKeyboard() }
        return keys
    }
}

@MainActor
final class HostInput {
    private let source = CGEventSource(stateID: .privateState)
    private var keyboard = HostKeyboard()
    private var buttons = Set<CGMouseButton>()
    private var lastClick: (time: TimeInterval, button: CGMouseButton, point: CGPoint, count: Int64)?

    func receive(_ packet: HostInputPacket, area: CGRect, windowsController: Bool) {
        guard CGPreflightPostEventAccess() else { return }
        // Absolute moves and clicks already carry their destination.
        func cursorPosition() -> CGPoint {
            let current = CGEvent(source: nil)?.location ?? area.origin
            return CGPoint(x: min(area.maxX - 1, max(area.minX, current.x)),
                           y: min(area.maxY - 1, max(area.minY, current.y)))
        }
        switch packet {
        case .move(let point): move(point)
        case .relative(let dx, let dy):
            let cursor = cursorPosition()
            move(CGPoint(x: min(area.maxX - 1, max(area.minX, cursor.x + CGFloat(dx))),
                         y: min(area.maxY - 1, max(area.minY, cursor.y + CGFloat(dy)))))
        case .button(let button, let down, let point): click(button, down, point ?? cursorPosition())
        case .wheel(let dx, let dy):
            let event = CGEvent(scrollWheelEvent2Source: source, units: .pixel, wheelCount: 2,
                                wheel1: dy, wheel2: -dx, wheel3: 0)
            event?.location = cursorPosition()
            post(event)
        case .key(let code, let down):
            guard let flags = keyboard.update(code, down: down, windowsController: windowsController) else { return }
            post(CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down), flags: flags)
        case .text(let text):
            textEvents(text) { post($0, flags: []) }
        }
    }

    func textEvents(_ text: String, emit: (CGEvent) -> Void) {
        // Keep Quartz events short and preserve composed characters whenever they fit.
        let limit = 20
        var units = [UniChar]()
        func flush() {
            guard !units.isEmpty else { return }
            for down in [true, false] {
                guard let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down) else { continue }
                event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                emit(event)
            }
            units.removeAll(keepingCapacity: true)
        }
        for character in text {
            if units.count + character.utf16.count > limit { flush() }
            for scalar in character.unicodeScalars {
                if units.count + scalar.utf16.count > limit { flush() }
                units.append(contentsOf: scalar.utf16)
            }
        }
        flush()
    }

    func releaseAll() {
        let held = keyboard.releaseAll()
        if CGPreflightPostEventAccess() {
            for keyCode in held {
                post(CGEvent(keyboardEventSource: source, virtualKey: keyCode, keyDown: false))
            }
            let position = CGEvent(source: nil)?.location ?? .zero
            for button in buttons { click(button, false, position) }
        }
        buttons.removeAll()
        lastClick = nil
    }

    private func move(_ point: CGPoint) {
        let type: CGEventType
        let button: CGMouseButton
        if buttons.contains(.left) { type = .leftMouseDragged; button = .left }
        else if buttons.contains(.right) { type = .rightMouseDragged; button = .right }
        else if buttons.contains(.center) { type = .otherMouseDragged; button = .center }
        else { type = .mouseMoved; button = .left }
        post(CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: button))
    }

    private func click(_ button: CGMouseButton, _ down: Bool, _ point: CGPoint) {
        if down {
            buttons.insert(button)
            let now = ProcessInfo.processInfo.systemUptime
            var count: Int64 = 1
            if let last = lastClick, last.button == button, now - last.time < NSEvent.doubleClickInterval,
               hypot(last.point.x - point.x, last.point.y - point.y) < 5 {
                count = last.count + 1
            }
            lastClick = (now, button, point, count)
        } else if buttons.remove(button) == nil { return }
        let type: CGEventType
        switch button {
        case .left: type = down ? .leftMouseDown : .leftMouseUp
        case .right: type = down ? .rightMouseDown : .rightMouseUp
        default: type = down ? .otherMouseDown : .otherMouseUp
        }
        let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: button)
        event?.setIntegerValueField(.mouseEventClickState, value: lastClick?.count ?? 1)
        post(event)
    }

    private func post(_ event: CGEvent?, flags: CGEventFlags? = nil) {
        event?.flags = flags ?? keyboard.modifiers
        event?.post(tap: .cghidEventTap)
    }
}
