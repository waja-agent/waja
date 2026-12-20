import AppKit

enum ControlLanguage {
    static var thai = false

    static func preference() -> Bool {
        let path = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Waja/settings.json")
        guard let data = try? Data(contentsOf: path),
            let settings = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return false }
        return settings["language"] as? String == "th"
    }
}

func localized(_ english: String, _ thai: String) -> String {
    ControlLanguage.thai ? thai : english
}

let blue = NSColor(srgbRed: 0.10, green: 0.35, blue: 0.94, alpha: 1)
let ink = NSColor(srgbRed: 0.07, green: 0.12, blue: 0.20, alpha: 1)
let muted = NSColor(srgbRed: 0.32, green: 0.38, blue: 0.47, alpha: 1)

class FloatPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
    init(_ bounds: CGRect = .zero) {
        super.init(
            contentRect: bounds, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        isOpaque = false
        backgroundColor = .clear
        appearance = NSAppearance(named: .aqua)
        isFloatingPanel = true
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        hidesOnDeactivate = false
        isReleasedWhenClosed = false
        hasShadow = true
        becomesKeyOnlyIfNeeded = true
    }
}

final class Grip: NSView {
    override func mouseDown(with event: NSEvent) { window?.performDrag(with: event) }
    override func resetCursorRects() { addCursorRect(bounds, cursor: .openHand) }
    override func draw(_ dirtyRect: NSRect) {
        muted.withAlphaComponent(0.45).setFill()
        for x in [8, 12] {
            for y in [6, 10, 14] {
                NSBezierPath(ovalIn: CGRect(x: x, y: y, width: 2, height: 2)).fill()
            }
        }
    }
}

final class Card: NSView {
    override var isFlipped: Bool { true }
    init(_ frame: CGRect, color: NSColor = .white, radius: CGFloat = 18) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.cornerRadius = radius
        layer?.backgroundColor = color.cgColor
        layer?.borderColor = ink.withAlphaComponent(0.09).cgColor
        layer?.borderWidth = 1
    }
    required init?(coder: NSCoder) { nil }

    @discardableResult
    func label(_ title: String, _ rect: CGRect, _ size: CGFloat, _ color: NSColor = ink) -> NSTextField {
        let field = NSTextField(labelWithString: title)
        field.frame = rect
        field.font = .systemFont(ofSize: size, weight: .medium)
        field.textColor = color
        field.lineBreakMode = .byTruncatingTail
        addSubview(field)
        return field
    }

    @discardableResult
    func button(
        _ name: String, _ rect: CGRect, _ target: AnyObject, _ action: Selector,
        symbol: String? = nil, color: NSColor = muted, fill: NSColor = .clear, radius: CGFloat = 8
    ) -> NSButton {
        let button = NSButton(title: symbol == nil ? name : "", target: target, action: action)
        button.isBordered = false
        button.frame = rect
        button.font = .systemFont(ofSize: 12, weight: .medium)
        button.contentTintColor = color
        button.wantsLayer = true
        button.layer?.cornerRadius = radius
        button.layer?.backgroundColor = fill.cgColor
        if let symbol {
            button.image = NSImage(systemSymbolName: symbol, accessibilityDescription: name)
            button.imagePosition = .imageOnly
            button.symbolConfiguration = .init(pointSize: rect.height >= 30 ? 16 : 12, weight: .medium)
        } else {
            button.attributedTitle = NSAttributedString(
                string: name,
                attributes: [
                    .foregroundColor: color,
                    .font: NSFont.systemFont(ofSize: 12, weight: .medium),
                ])
        }
        button.setAccessibilityLabel(name)
        button.toolTip = name
        addSubview(button)
        return button
    }
}

// A nonactivating panel has no application Edit menu. Dispatch to its field
// editor directly, using physical keys even while a Thai input source is active.
extension FloatPanel {
    func editShortcut(_ event: NSEvent) -> Bool {
        guard event.type == .keyDown, event.window === self,
            let editor = firstResponder as? NSTextView, editor.isFieldEditor,
            event.modifierFlags.intersection([.command, .option, .control]) == .command
        else { return false }
        let shifted = event.modifierFlags.contains(.shift)
        switch (event.keyCode, shifted) {
        case (0, false): editor.selectAll(nil)
        case (6, false): editor.undoManager?.undo()
        case (6, true): editor.undoManager?.redo()
        case (7, false): editor.cut(nil)
        case (8, false): editor.copy(nil)
        case (9, false): editor.pasteAsPlainText(nil)
        default: return false
        }
        return true
    }
}

final class Bar: FloatPanel {
    let width: CGFloat = 470
    let command = NSTextField()
    let top = Card(CGRect(x: 0, y: 0, width: 470, height: 84))
    var source: NSButton!
    var mic: NSButton!
    var send: NSButton!
    var status: Card?
    var primary: NSButton?

    func configure(_ owner: Controller) {
        setContentSize(top.frame.size)
        contentView?.addSubview(top)
        top.addSubview(Grip(frame: CGRect(x: 7, y: 5, width: 22, height: 22)))
        top.label("●", CGRect(x: 29, y: 10, width: 12, height: 16), 8, .systemOrange)
        source = top.button(
            localized("Select region and mode", "เลือกพื้นที่และโหมด"), CGRect(x: 45, y: 4, width: 232, height: 24),
            owner, #selector(Controller.menu))
        source.alignment = .left
        top.button(
            localized("Choose target app", "เลือกแอปเป้าหมาย"), CGRect(x: 282, y: 4, width: 28, height: 24), owner,
            #selector(Controller.applications), symbol: "macwindow.on.rectangle")
        top.button(
            localized("Clear command", "ล้างคำสั่ง"), CGRect(x: 315, y: 4, width: 26, height: 24), owner,
            #selector(Controller.clear),
            symbol: "eraser")
        top.button(
            localized("Close", "ออก"), CGRect(x: 345, y: 4, width: 47, height: 24), owner,
            #selector(Controller.exitPanel))
        top.button(
            "Esc ×2", CGRect(x: 395, y: 6, width: 62, height: 20), owner, #selector(Controller.exitPanel),
            fill: ink.withAlphaComponent(0.055), radius: 5)
        top.button(
            localized("Control settings", "ตั้งค่าการควบคุม"), CGRect(x: 14, y: 41, width: 28, height: 28), owner,
            #selector(Controller.menu),
            symbol: "scope", color: .white, fill: blue, radius: 14)
        command.frame = CGRect(x: 53, y: 43, width: 313, height: 28)
        command.isBordered = false
        command.focusRingType = .none
        command.drawsBackground = false
        command.font = .systemFont(ofSize: 14)
        command.textColor = ink
        command.placeholderString = localized("Type or speak a command…", "พิมพ์หรือพูดเพื่อควบคุม…")
        command.setAccessibilityLabel(localized("Screen control command", "คำสั่งควบคุมหน้าจอ"))
        command.cell?.usesSingleLineMode = true
        command.cell?.isScrollable = true
        command.target = owner
        command.action = #selector(Controller.start)
        command.delegate = owner
        top.addSubview(command)
        mic = top.button(
            localized("Speak Thai", "พูดไทย"), CGRect(x: 375, y: 35, width: 38, height: 38), owner,
            #selector(Controller.microphone),
            symbol: "waveform", color: blue, fill: blue.withAlphaComponent(0.1), radius: 19)
        send = top.button(
            localized("Start", "เริ่ม"), CGRect(x: 420, y: 35, width: 38, height: 38), owner,
            #selector(Controller.press),
            symbol: "arrow.up", color: .white, fill: ink, radius: 19)
    }

    func running(_ busy: Bool) {
        let label = busy ? localized("Stop", "หยุด") : localized("Start", "เริ่ม")
        send.image = NSImage(systemSymbolName: busy ? "stop.fill" : "arrow.up", accessibilityDescription: label)
        send.setAccessibilityLabel(label)
        send.toolTip = label
    }

    func title(_ value: String) {
        let style = NSMutableParagraphStyle()
        style.lineBreakMode = .byTruncatingTail
        source.attributedTitle = NSAttributedString(
            string: value + "  ⌄",
            attributes: [
                .font: NSFont.systemFont(ofSize: 11, weight: .medium), .foregroundColor: muted,
                .paragraphStyle: style,
            ])
        source.setAccessibilityLabel(value)
    }

    func place(on screen: NSScreen) {
        let safe = screen.visibleFrame
        setFrameTopLeftPoint(CGPoint(x: safe.midX - width / 2, y: safe.maxY - 14))
    }

    func message(
        _ text: String = "", color: NSColor = blue, detail: String = "",
        owner: Controller? = nil, button: String? = nil, preview: CGImage? = nil
    ) {
        primary = nil
        status?.removeFromSuperview()
        status = nil
        let topY = frame.maxY
        let detailFont = NSFont.systemFont(ofSize: 13, weight: .medium)
        let style = NSMutableParagraphStyle()
        style.lineBreakMode = .byCharWrapping
        let bodyHeight: CGFloat =
            detail.isEmpty
            ? 0
            : min(
                265,
                ceil(
                    (detail as NSString).boundingRect(
                        with: NSSize(width: 414, height: 600),
                        options: [.usesLineFragmentOrigin, .usesFontLeading],
                        attributes: [.font: detailFont, .paragraphStyle: style]
                    ).height) + 10)
        let extra: CGFloat = preview == nil ? 0 : 176
        let height: CGFloat = text.isEmpty ? 0 : 46 + bodyHeight + extra + (button == nil ? 0 : 42)
        let below = height > 0 ? height + 8 : 0
        let safe = screen?.visibleFrame ?? frame
        let y = max(safe.minY, topY - 84 - below)
        setFrame(CGRect(x: frame.minX, y: y, width: width, height: 84 + below), display: true)
        top.setFrameOrigin(CGPoint(x: 0, y: below))
        guard height > 0 else { return }
        let card = Card(
            CGRect(x: 0, y: 0, width: width, height: height),
            color: NSColor(srgbRed: 0.975, green: 0.987, blue: 1, alpha: 1), radius: 14)
        status = card
        contentView?.addSubview(card)
        card.label("●", CGRect(x: 16, y: 15, width: 14, height: 18), 11, color)
        let summary = card.label(text, CGRect(x: 33, y: 12, width: 418, height: 26), 13)
        summary.toolTip = text
        summary.setAccessibilityLabel(text)
        if !detail.isEmpty {
            let label = card.label(detail, CGRect(x: 24, y: 41, width: 425, height: bodyHeight), 13, muted)
            label.cell?.wraps = true
            label.lineBreakMode = .byCharWrapping
            label.maximumNumberOfLines = 0
            label.isSelectable = true
            label.toolTip = detail
        }
        if let preview {
            let thumbnail = NSImageView(
                frame: CGRect(x: 20, y: 40 + bodyHeight, width: width - 40, height: extra - 10))
            thumbnail.image = NSImage(cgImage: preview, size: .zero)
            thumbnail.imageScaling = .scaleProportionallyUpOrDown
            thumbnail.setAccessibilityLabel(localized("Image to share with the model", "ภาพที่จะส่งให้โมเดล"))
            card.addSubview(thumbnail)
        }
        if let owner, let button {
            primary = card.button(
                button, CGRect(x: 18, y: height - 42, width: 160, height: 31), owner,
                #selector(Controller.confirm), color: .white, fill: blue)
            card.button(
                localized("Cancel", "ยกเลิก"), CGRect(x: 186, y: height - 42, width: 80, height: 31), owner,
                #selector(Controller.clear),
                fill: ink.withAlphaComponent(0.05))
        }
        invalidateShadow()
    }
}

// A transparent click-through window for aiming. A drag shows both endpoints.
final class Ink: NSView {
    var start = CGPoint.zero
    var end: CGPoint?
    override func draw(_ rect: NSRect) {
        let path = NSBezierPath()
        path.lineWidth = 3
        if let end {
            path.move(to: start)
            path.line(to: end)
            blue.setStroke()
            path.stroke()
        }
        for p in [start, end].compactMap({ $0 }) {
            let ring = NSBezierPath(ovalIn: CGRect(x: p.x - 18, y: p.y - 18, width: 36, height: 36))
            ring.lineWidth = 2.5
            blue.withAlphaComponent(0.15).setFill()
            ring.fill()
            blue.setStroke()
            ring.stroke()
            let pointer = NSBezierPath()
            pointer.move(to: p)
            for (x, y) in [(10, -27), (15, -16), (28, -12)] {
                pointer.line(to: CGPoint(x: p.x + CGFloat(x), y: p.y + CGFloat(y)))
            }
            pointer.close()
            blue.setFill()
            pointer.fill()
            NSColor.white.setStroke()
            pointer.lineWidth = 1.6
            pointer.stroke()
        }
    }
}

final class Crop: NSView {
    var began = CGPoint.zero
    var box = CGRect.zero
    var finish: ((CGRect) -> Void)?
    override func draw(_ rect: NSRect) {
        ink.withAlphaComponent(0.42).setFill()
        bounds.fill()
        NSColor.clear.setFill()
        box.fill(using: .copy)
        blue.setStroke()
        let border = NSBezierPath(rect: box)
        border.lineWidth = 2
        border.stroke()
    }
    override func mouseDown(with event: NSEvent) { began = event.locationInWindow }
    override func mouseDragged(with event: NSEvent) {
        let p = event.locationInWindow
        box =
            CGRect(
                x: min(began.x, p.x), y: min(began.y, p.y), width: abs(p.x - began.x), height: abs(p.y - began.y)
            )
            .intersection(bounds).integral
        needsDisplay = true
    }
    override func mouseUp(with event: NSEvent) {
        mouseDragged(with: event)
        finish?(box)
    }
}
