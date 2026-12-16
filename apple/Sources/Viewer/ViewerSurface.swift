import AVFoundation
import SwiftUI

#if os(macOS)
struct ViewerSurface: NSViewRepresentable {
    let session: ViewerSession

    func makeNSView(context: Context) -> Canvas {
        let view = Canvas(frame: .zero)
        view.session = session
        view.wantsLayer = true
        view.layer?.addSublayer(session.layer)
        return view
    }

    func updateNSView(_ view: Canvas, context: Context) {}

    final class Canvas: NSView {
        weak var session: ViewerSession?
        private var tracking: NSTrackingArea?
        override var acceptsFirstResponder: Bool { session?.viewOnly == false }
        override var isFlipped: Bool { true }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if acceptsFirstResponder { window?.makeFirstResponder(self) }
        }

        override func layout() {
            super.layout()
            session?.layoutVideo(in: bounds)
        }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            if let tracking {
                removeTrackingArea(tracking)
                self.tracking = nil
            }
            guard session?.viewOnly == false else { return }
            let area = NSTrackingArea(rect: .zero, options: [.activeInKeyWindow, .inVisibleRect, .mouseMoved],
                                      owner: self, userInfo: nil)
            addTrackingArea(area)
            tracking = area
        }

        private func point(_ event: NSEvent, clamp: Bool = false) -> CGPoint? {
            ViewerInput.normalized(convert(event.locationInWindow, from: nil), in: bounds,
                                   video: session?.videoSize ?? .zero, clamp: clamp)
        }

        private func button(_ event: NSEvent, down: Bool) {
            guard session?.canControl == true else { return }
            if down { window?.makeFirstResponder(self) }
            guard let point = point(event, clamp: !down), (0...4).contains(event.buttonNumber) else { return }
            let buttons: [UInt8] = [0, 2, 1, 3, 4]
            session?.button(buttons[event.buttonNumber], down: down, at: point)
        }

        override func mouseDown(with event: NSEvent) { button(event, down: true) }
        override func mouseUp(with event: NSEvent) { button(event, down: false) }
        override func rightMouseDown(with event: NSEvent) { button(event, down: true) }
        override func rightMouseUp(with event: NSEvent) { button(event, down: false) }
        override func otherMouseDown(with event: NSEvent) { button(event, down: true) }
        override func otherMouseUp(with event: NSEvent) { button(event, down: false) }
        override func mouseMoved(with event: NSEvent) {
            if let point = point(event) { session?.move(point) }
        }
        override func mouseDragged(with event: NSEvent) {
            if let point = point(event, clamp: true) { session?.move(point) }
        }
        override func rightMouseDragged(with event: NSEvent) { mouseDragged(with: event) }
        override func otherMouseDragged(with event: NSEvent) { mouseDragged(with: event) }

        override func scrollWheel(with event: NSEvent) {
            guard let point = point(event) else { return }
            session?.move(point)
            let factor: CGFloat = event.hasPreciseScrollingDeltas ? 6 : 120
            session?.scroll(x: Int(-event.scrollingDeltaX * factor), y: Int(event.scrollingDeltaY * factor))
        }

        private func send(_ event: NSEvent, down: Bool) {
            guard let vk = ViewerKey.macKeyCodes[event.keyCode] else { return }
            let key = ViewerKey(vk: vk, extended: event.keyCode == 76 ? true : nil)
            if down { session?.macDown(key, flags: event.modifierFlags, equivalent: false) }
            else { session?.key(key, down: false) }
        }

        override func keyDown(with event: NSEvent) { send(event, down: true) }
        override func keyUp(with event: NSEvent) { send(event, down: false) }
        override func performKeyEquivalent(with event: NSEvent) -> Bool {
            // Send familiar editing shortcuts while the desktop is focused. Keep system/window commands local.
            guard let session, session.canControl, window?.firstResponder === self,
                  event.modifierFlags.contains(.command), [0, 6, 7, 8, 9, 1, 3].contains(event.keyCode),
                  let vk = ViewerKey.macKeyCodes[event.keyCode] else { return super.performKeyEquivalent(with: event) }
            session.macDown(ViewerKey(vk: vk), flags: event.modifierFlags, equivalent: true)
            return true
        }
        override func flagsChanged(with event: NSEvent) {
            guard let session, let vk = ViewerKey.macKeyCodes[event.keyCode] else { return }
            let flag: NSEvent.ModifierFlags
            switch event.keyCode {
            case 54, 55:
                session.commandChanged(vk, active: event.modifierFlags.contains(.command))
                return
            case 56, 60: flag = .shift
            case 58, 61: flag = .option
            case 59, 62: flag = .control
            case 57:
                session.chord([0x14])
                return
            default: return
            }
            let key = ViewerKey(vk: vk)
            session.key(key, down: event.modifierFlags.contains(flag) && !session.isDown(key))
        }

        override func resignFirstResponder() -> Bool {
            session?.releaseInput()
            return super.resignFirstResponder()
        }
    }
}
#else
struct ViewerSurface: UIViewRepresentable {
    let session: ViewerSession
    @Binding var keyboard: Bool

    func makeUIView(context: Context) -> Canvas {
        let view = Canvas(frame: .zero)
        view.session = session
        view.layer.addSublayer(session.layer)
        view.clipsToBounds = true
        view.isMultipleTouchEnabled = true
        view.inputAssistantItem.leadingBarButtonGroups = []
        view.inputAssistantItem.trailingBarButtonGroups = []
        view.installGestures()
        return view
    }

    func updateUIView(_ view: Canvas, context: Context) {
        view.setKeyboard(keyboard)
    }

    final class Canvas: UIView, UIKeyInput {
        weak var session: ViewerSession?
        private var keyboard = false
        private let hiddenKeyboard = UIView(frame: .zero)
        private var zoom: CGFloat = 1
        private var offset = CGPoint.zero
        private var lastPinch = CGPoint.zero
        private var dragging = false
        private var lastDrag = CGPoint.zero
        var keyboardType: UIKeyboardType = .asciiCapable
        var autocorrectionType: UITextAutocorrectionType = .no
        var autocapitalizationType: UITextAutocapitalizationType = .none
        var spellCheckingType: UITextSpellCheckingType = .no
        var smartQuotesType: UITextSmartQuotesType = .no
        var smartDashesType: UITextSmartDashesType = .no

        override var canBecomeFirstResponder: Bool { session?.viewOnly == false }
        override var inputView: UIView? { keyboard ? nil : hiddenKeyboard }
        var hasText: Bool { true }
        func insertText(_ text: String) { session?.typeText(text) }
        func deleteBackward() { session?.chord([8]) }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            if window != nil, canBecomeFirstResponder { becomeFirstResponder() }
        }

        func setKeyboard(_ visible: Bool) {
            guard canBecomeFirstResponder, keyboard != visible else { return }
            keyboard = visible
            if !isFirstResponder { becomeFirstResponder() }
            reloadInputViews()
        }

        private func hardware(_ presses: Set<UIPress>, down: Bool) {
            for press in presses {
                if let usage = press.key?.keyCode.rawValue, let key = ViewerKey.hid(usage) {
                    session?.key(key, down: down)
                }
            }
        }

        override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) { hardware(presses, down: true) }
        override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) { hardware(presses, down: false) }
        override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) { hardware(presses, down: false) }
        override func resignFirstResponder() -> Bool {
            session?.releaseInput()
            return super.resignFirstResponder()
        }

        func installGestures() {
            let pinch = UIPinchGestureRecognizer(target: self, action: #selector(pinch(_:)))
            let scroll = UIPanGestureRecognizer(target: self, action: #selector(scroll(_:)))
            scroll.minimumNumberOfTouches = 2
            scroll.maximumNumberOfTouches = 2
            addGestureRecognizer(pinch)
            addGestureRecognizer(scroll)
            guard session?.viewOnly == false else { return }
            let tap = UITapGestureRecognizer(target: self, action: #selector(click(_:)))
            let right = UITapGestureRecognizer(target: self, action: #selector(contextClick(_:)))
            right.numberOfTouchesRequired = 2
            let secondary = UITapGestureRecognizer(target: self, action: #selector(contextClick(_:)))
            secondary.buttonMaskRequired = .secondary
            let hold = UILongPressGestureRecognizer(target: self, action: #selector(contextClick(_:)))
            tap.require(toFail: hold)
            let drag = UIPanGestureRecognizer(target: self, action: #selector(drag(_:)))
            drag.maximumNumberOfTouches = 1
            let wheel = UIPanGestureRecognizer(target: self, action: #selector(scroll(_:)))
            wheel.allowedScrollTypesMask = .all
            wheel.allowedTouchTypes = []
            let hover = UIHoverGestureRecognizer(target: self, action: #selector(hover(_:)))
            for gesture in [tap, right, secondary, hold, drag, wheel, hover] {
                addGestureRecognizer(gesture)
            }
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            let width = bounds.width * zoom
            let height = bounds.height * zoom
            offset.x = min(0, max(bounds.width - width, offset.x))
            offset.y = min(0, max(bounds.height - height, offset.y))
            session?.layoutVideo(in: CGRect(x: offset.x, y: offset.y, width: width, height: height))
        }

        private func point(_ location: CGPoint, clamp: Bool = false) -> CGPoint? {
            guard let session else { return nil }
            return ViewerInput.normalized(location, in: session.layer.frame, video: session.videoSize, clamp: clamp)
        }

        private func click(_ button: UInt8, at location: CGPoint) {
            if !isFirstResponder { becomeFirstResponder() }
            guard let point = point(location) else { return }
            session?.button(button, down: true, at: point)
            session?.button(button, down: false, at: point)
        }

        @objc private func click(_ gesture: UITapGestureRecognizer) {
            click(0, at: gesture.location(in: self))
        }

        @objc private func contextClick(_ gesture: UIGestureRecognizer) {
            if gesture is UILongPressGestureRecognizer && gesture.state != .began { return }
            click(2, at: gesture.location(in: self))
        }

        @objc private func hover(_ gesture: UIHoverGestureRecognizer) {
            if let point = point(gesture.location(in: self)) { session?.move(point) }
        }

        @objc private func drag(_ gesture: UIPanGestureRecognizer) {
            let location = gesture.location(in: self)
            let delta = gesture.translation(in: self)
            switch gesture.state {
            case .began:
                guard let start = point(CGPoint(x: location.x - delta.x, y: location.y - delta.y)) else { return }
                dragging = true
                lastDrag = start
                session?.button(0, down: true, at: start)
            case .changed where dragging:
                if let point = point(location, clamp: true) {
                    lastDrag = point
                    session?.move(point)
                }
            case .ended, .failed, .cancelled:
                guard dragging else { return }
                dragging = false
                session?.button(0, down: false, at: gesture.state == .ended ? point(location, clamp: true) ?? lastDrag : lastDrag)
            default: break
            }
        }

        @objc private func pinch(_ gesture: UIPinchGestureRecognizer) {
            let anchor = gesture.location(in: self)
            if gesture.state == .began { lastPinch = anchor }
            let previous = zoom
            zoom = min(5, max(1, zoom * gesture.scale))
            offset.x = anchor.x - (lastPinch.x - offset.x) * zoom / previous
            offset.y = anchor.y - (lastPinch.y - offset.y) * zoom / previous
            lastPinch = anchor
            gesture.scale = 1
            setNeedsLayout()
        }

        @objc private func scroll(_ gesture: UIPanGestureRecognizer) {
            let change = gesture.translation(in: self)
            gesture.setTranslation(.zero, in: self)
            if zoom > 1 && gesture.numberOfTouches == 2 {
                offset.x += change.x
                offset.y += change.y
                setNeedsLayout()
            } else if session?.canControl == true, let point = point(gesture.location(in: self)) {
                if gesture.state == .began { session?.move(point) }
                session?.scroll(x: Int(-change.x * 6), y: Int(change.y * 6))
            }
        }
    }
}
#endif
