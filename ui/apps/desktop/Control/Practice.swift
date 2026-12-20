import AppKit

// No screen capture, synthetic events, or model calls. Uses the same targeting,
// approval and interruption path as local desktop commands.
final class Practice: FloatPanel {
    var seats: [String: NSButton] = [:]
    var selected: Set<String> = []
    let poster = Poster(frame: CGRect(x: 28, y: 65, width: 564, height: 190))
    var posterButtons: [String: NSButton] = [:]
    var seating: [NSView] = []
    var posterTools: [NSView] = []
    var showingPoster = false
    private var music: NSSound?
    func silence() {
        music?.stop()
        music = nil
        poster.rave = false
        refresh()
    }
    var summary: NSTextField!
    var titleBox = NSTextField()
    var area: CGRect {
        guard let screen = self.screen else { return .zero }
        return CGRect(
            x: frame.minX - screen.frame.minX + screen.bounds.minX,
            y: screen.bounds.minY + screen.frame.maxY - frame.maxY, width: frame.width, height: frame.height)
    }
    var targets: [Target] {
        var visible = (showingPoster ? posterButtons : seats).map { name, button in
            Target(
                label: name, x: Int(button.frame.midX * 1000 / frame.width),
                y: Int(button.frame.midY * 1000 / frame.height))
        }
        if showingPoster {
            for (name, p) in [("Sticker", poster.sticker), ("Record", poster.record)] {
                visible.append(
                    Target(
                        label: name, x: Int((p.x + poster.frame.minX) * 1000 / frame.width),
                        y: Int((p.y + poster.frame.minY) * 1000 / frame.height)))
            }
        }
        return visible
    }
    init(on screen: NSScreen) {
        let work = screen.visibleFrame
        super.init(
            CGRect(
                x: work.midX - 310, y: work.minY + max(8, (work.height - 360) / 2 - 90), width: 620, height: 360))
        level = .normal
        let card = Card(CGRect(origin: .zero, size: frame.size), color: ink, radius: 22)
        contentView = card
        card.label(
            localized("Waja   /   Practice", "Waja   /   สนามฝึก"), CGRect(x: 27, y: 23, width: 350, height: 32),
            19, .white)
        card.label("OFFLINE", CGRect(x: 521, y: 28, width: 90, height: 20), 11, .systemMint)
        card.button(
            "Seats", CGRect(x: 304, y: 18, width: 85, height: 28), self, #selector(openSeats),
            color: .white, fill: .white.withAlphaComponent(0.16))
        card.button(
            "♫  Poster", CGRect(x: 397, y: 18, width: 96, height: 28), self, #selector(openPoster),
            color: .white, fill: blue)
        let hint = card.label(
            localized(
                "Try “Click A4 then click A5” or “Type Event name”", "ลองพิมพ์ “คลิก A4 แล้วคลิก A5” หรือ “พิมพ์ ชื่อกิจกรรม”"
            ), CGRect(x: 28, y: 60, width: 557, height: 27), 14,
            .white)
        for (r, row) in ["A", "B", "C"].enumerated() {
            for n in 1...8 {
                let name = "\(row)\(n)"
                let button = card.button(
                    name, CGRect(x: 28 + (n - 1) * 72, y: 103 + r * 48, width: 60, height: 36),
                    self, #selector(choose(_:)), color: .white, fill: .white.withAlphaComponent(0.16))
                seats[name] = button
            }
        }
        summary = card.label("", CGRect(x: 28, y: 257, width: 420, height: 25), 14, .white)
        seats[localized("Clear", "ล้าง")] = card.button(
            localized("Clear", "ล้าง"), CGRect(x: 518, y: 251, width: 73, height: 31), self, #selector(choose(_:)),
            color: .white, fill: blue)
        titleBox.frame = CGRect(x: 28, y: 300, width: 564, height: 32)
        titleBox.placeholderString = localized("Event name", "ชื่อกิจกรรม")
        titleBox.font = .systemFont(ofSize: 16)
        titleBox.bezelStyle = .roundedBezel
        card.addSubview(titleBox)
        seating = Array(seats.values) + [hint, summary, titleBox]
        card.addSubview(poster)
        for (i, name) in ["Yellow", "08.24", "Rave"].enumerated() {
            posterButtons[name] = card.button(
                name, CGRect(x: 28 + 100 * i, y: 268, width: 92, height: 30),
                self, #selector(edit(_:)), color: .white, fill: .white.withAlphaComponent(0.16))
        }
        let save = card.button(
            "Export PDF", CGRect(x: 482, y: 268, width: 110, height: 30),
            poster, #selector(Poster.save), color: .white, fill: blue)
        let help = card.label(
            localized(
                "Try “Make the poster yellow, set August 24 and drag the sticker to the record”",
                "ลองพิมพ์ “เปลี่ยนโปสเตอร์เป็นสีเหลือง วันที่ 24 สิงหาคม แล้วลากสติกเกอร์ไปบนแผ่นเสียง”"),
            CGRect(x: 28, y: 311, width: 567, height: 33), 12, .white)
        posterTools = Array(posterButtons.values) + [poster, save, help]
        openSeats()
    }
    @objc func openSeats() { showPoster(false) }
    @objc func openPoster() { showPoster(true) }
    func showPoster(_ enabled: Bool) {
        if !enabled { silence() }
        showingPoster = enabled
        for item in seating { item.isHidden = enabled }
        for item in posterTools { item.isHidden = !enabled }
        refresh()
    }
    @objc func edit(_ button: NSButton) {
        if button === posterButtons["Yellow"] { poster.yellow.toggle() }
        if button === posterButtons["08.24"] { poster.date = poster.date == "08.24" ? "08.16" : "08.24" }
        if button === posterButtons["Rave"] {
            if poster.rave {
                silence()
            } else {
                music = Beat.loop()
                poster.rave = music?.play() == true
            }
        }
        refresh()
    }

    func commands(_ task: String) -> [String] {
        let text = task.lowercased()
        if showingPoster {
            var edits: [String] = []
            if text.contains("rave") || text.contains("เพลง") {
                if text.contains("ปิด") || text.contains("off") || text.contains("stop") {
                    return poster.rave ? [localized("Click Rave", "คลิก Rave")] : []
                }
                return poster.rave ? [] : [localized("Click Rave", "คลิก Rave")]
            }
            if text.contains("yellow") || text.contains("เหลือง") {
                if !poster.yellow { edits.append(localized("Click Yellow", "คลิก Yellow")) }
            }
            if text.contains("august 24") || text.contains("24 สิงหาคม") || text.contains("08.24") {
                if poster.date != "08.24" { edits.append(localized("Click 08.24", "คลิก 08.24")) }
            }
            if (text.contains("sticker") && text.contains("record"))
                || ((text.contains("สติกเกอร์") || text.contains("สติ๊กเกอร์")) && text.contains("แผ่นเสียง"))
            {
                edits.append(localized("Drag Sticker to Record", "ลาก Sticker ไป Record"))
            }
            if !edits.isEmpty { return edits }
        } else if text.contains("seat") || text.contains("ที่นั่ง") {
            let count =
                ["two", "สอง", "2"].contains(where: text.contains)
                ? 2 : (["three", "สาม", "3"].contains(where: text.contains) ? 3 : 0)
            let row = ["a", "b", "c"].first {
                text.contains("row " + $0) || text.contains("แถว " + $0) || text.contains("แถว" + $0)
            }
            if count > 0, row != nil || text.contains("front") || text.contains("หน้า") {
                let chosen = (4..<(4 + count)).map { (row ?? "a").uppercased() + String($0) }
                return (selected.isEmpty ? [] : [localized("Click Clear", "คลิก ล้าง")])
                    + chosen.map { localized("Click ", "คลิก ") + $0 }
            }
        }
        return Local.commands(task)
    }

    @objc func choose(_ button: NSButton) {
        if let name = seats.first(where: { $0.value === button })?.key { toggle(name) }
    }
    func toggle(_ name: String) {
        if name == localized("Clear", "ล้าง") {
            selected.removeAll()
        } else if !selected.insert(name).inserted {
            selected.remove(name)
        }
        refresh()
    }
    func refresh() {
        poster.needsDisplay = true
        for (name, on) in [("Yellow", poster.yellow), ("08.24", poster.date == "08.24"), ("Rave", poster.rave)] {
            posterButtons[name]?.layer?.backgroundColor =
                (on ? blue : NSColor.white.withAlphaComponent(0.16)).cgColor
        }
        for (name, button) in seats where name != localized("Clear", "ล้าง") {
            button.layer?.backgroundColor =
                (selected.contains(name) ? blue : NSColor.white.withAlphaComponent(0.16)).cgColor
        }
        summary.stringValue =
            selected.isEmpty
            ? localized("No seats selected", "ยังไม่ได้เลือกที่นั่ง")
            : localized("Selected  ", "เลือกแล้ว  ") + "\(selected.sorted().joined(separator:"  ·  "))"
    }
    func perform(_ step: Step) throws {
        if showingPoster {
            if step.action == .drag, let a = targets.first(where: { $0.label == "Sticker" }),
                let b = targets.first(where: { $0.label == "Record" }),
                step.x == a.x && step.y == a.y && step.endX == b.x && step.endY == b.y
            {
                poster.sticker = poster.record
                refresh()
            } else if step.action == .click,
                let button = posterButtons.first(where: {
                    $0.key.localizedCaseInsensitiveCompare(step.label) == .orderedSame
                })?.value
            {
                edit(button)
            } else {
                throw Blocked(
                    localized(
                        "Try clicking Yellow or dragging Sticker to Record.",
                        "ลองคลิก Yellow หรือลาก Sticker ไป Record"))
            }
            return
        }
        switch step.action {
        case .click, .double:
            guard
                let seat = seats.keys.first(where: {
                    $0.localizedCaseInsensitiveCompare(step.label) == .orderedSame
                })
            else { throw Blocked(localized("Seat not found", "ไม่พบที่นั่ง")) }
            toggle(seat)
        case .type: titleBox.stringValue = step.text ?? ""
        case .drag:
            guard let a = targets.first(where: { $0.x == step.x && $0.y == step.y }),
                let b = targets.first(where: { $0.x == step.endX && $0.y == step.endY }),
                a.label != localized("Clear", "ล้าง"), b.label != localized("Clear", "ล้าง")
            else { throw Blocked(localized("Choose a starting and destination seat.", "เลือกที่นั่งต้นทางและปลายทาง")) }
            selected.remove(a.label)
            selected.insert(b.label)
            refresh()
        default:
            throw Blocked(
                localized(
                    "Try clicking, pointing, dragging or typing in Practice.", "ในสนามฝึก ให้ลองคลิก ชี้ ลาก หรือพิมพ์"))
        }
    }
}
