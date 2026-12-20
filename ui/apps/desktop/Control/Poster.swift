import AppKit
import UniformTypeIdentifiers

// An editable, offline practice surface. Rendering and vector export use the same state.
final class Poster: NSView {
    var yellow = false
    var date = "08.16"
    var sticker = CGPoint(x: 273, y: 142)
    let record = CGPoint(x: 422, y: 96)
    var rave = false
    override var isFlipped: Bool { true }

    override func draw(_ rect: NSRect) {
        (yellow
            ? NSColor(srgbRed: 1, green: 0.90, blue: 0.51, alpha: 1)
            : NSColor(srgbRed: 0.80, green: 0.81, blue: 1, alpha: 1)).setFill()
        NSBezierPath(roundedRect: bounds, xRadius: 12, yRadius: 12).fill()
        func write(_ text: String, _ size: CGFloat, _ y: CGFloat) {
            (text as NSString).draw(
                at: CGPoint(x: 20, y: y),
                withAttributes: [
                    .font: NSFont.systemFont(ofSize: size, weight: .black), .foregroundColor: ink,
                ])
        }
        write("WAJA   /   LIVE      +      BKK", 12, 18)
        write("Moon Beat", 41, 48)
        write(date, 49, 106)
        func disc(_ center: CGPoint, _ radius: CGFloat) -> NSBezierPath {
            NSBezierPath(
                ovalIn: CGRect(x: center.x - radius, y: center.y - radius, width: 2 * radius, height: 2 * radius))
        }
        ink.setFill()
        disc(record, 86).fill()
        NSColor.white.withAlphaComponent(0.24).setStroke()
        for r in stride(from: 35, through: 80, by: 5) { disc(record, CGFloat(r)).stroke() }
        blue.setFill()
        disc(record, 31).fill()
        NSColor.white.setFill()
        disc(record, 6).fill()
        let star = NSBezierPath()
        for i in 0..<28 {
            let a = CGFloat(i) * .pi / 14
            let radius: CGFloat = i % 2 == 0 ? 30 : 23
            let point = CGPoint(x: sticker.x + radius * cos(a), y: sticker.y + radius * sin(a))
            if i == 0 { star.move(to: point) } else { star.line(to: point) }
        }
        star.close()
        (rave ? NSColor.systemPink : NSColor.white).setFill()
        star.fill()
        ("♫" as NSString).draw(
            at: CGPoint(x: sticker.x - 12, y: sticker.y - 16),
            withAttributes: [.font: NSFont.systemFont(ofSize: 25, weight: .bold), .foregroundColor: ink])
    }

    private var dragging = false
    override func mouseDown(with event: NSEvent) {
        let p = convert(event.locationInWindow, from: nil)
        dragging = hypot(p.x - sticker.x, p.y - sticker.y) <= 30
    }
    override func mouseDragged(with event: NSEvent) {
        guard dragging else { return }
        let p = convert(event.locationInWindow, from: nil)
        sticker = CGPoint(x: min(bounds.width - 30, max(30, p.x)), y: min(bounds.height - 30, max(30, p.y)))
        needsDisplay = true
    }

    @objc func save() {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.pdf]
        panel.nameFieldStringValue = "Moon Beat.pdf"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do { try dataWithPDF(inside: bounds).write(to: url, options: .atomic) } catch {
            NSAlert(error: error).runModal()
        }
    }
}

// A quiet two-second loop made on-device. It never changes system volume.
enum Beat {
    static func loop() -> NSSound? {
        let rate = 22050
        let length = 2 * rate
        var wav = Data()
        func ascii(_ s: String) { wav.append(contentsOf: s.utf8) }
        func number(_ n: Int, _ bytes: Int = 4) {
            for i in 0..<bytes { wav.append(UInt8(truncatingIfNeeded: n >> (8 * i))) }
        }
        ascii("RIFF")
        number(36 + length * 2)
        ascii("WAVEfmt ")
        number(16)
        number(1, 2)
        number(1, 2)
        number(rate)
        number(rate * 2)
        number(2, 2)
        number(16, 2)
        ascii("data")
        number(length * 2)
        let notes = [220.0, 330, 440, 523.25, 293.66, 440, 392, 330]
        for i in 0..<length {
            let t = Double(i) / Double(rate)
            let tick = t.truncatingRemainder(dividingBy: 0.25)
            let beat = t.truncatingRemainder(dividingBy: 0.5)
            let f = notes[Int(t * 4)]
            let note = sin(2 * .pi * f * tick) * sin(4 * .pi * tick) * exp(-8 * tick)
            let bass = sin(2 * .pi * (110 - 60 * beat) * beat) * exp(-12 * beat)
            number(Int((note + bass) * 4200), 2)
        }
        let sound = NSSound(data: wav)
        sound?.loops = true
        return sound
    }
}
