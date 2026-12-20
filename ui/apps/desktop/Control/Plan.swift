import Foundation

struct Blocked: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

enum Mode: String, CaseIterable {
    case practice = "Practice"
    var title: String { self == .practice ? localized("Practice", "ฝึกใช้งาน") : rawValue }
    case local = "Local OCR"
    case single = "Single"
    case dual = "Dual"
    var cloud: Bool { self == .single || self == .dual }
}

enum Action: String, Codable {
    case click, double, drag, point, type, key, scroll, done, stop
    var title: String {
        switch self {
        case .click: return localized("Click", "คลิก")
        case .double: return localized("Double click", "ดับเบิลคลิก")
        case .drag: return localized("Drag", "ลาก")
        case .point: return localized("Point", "ชี้")
        case .type: return localized("Type", "พิมพ์")
        case .key: return localized("Press", "กด")
        case .scroll: return localized("Scroll", "เลื่อน")
        case .done: return localized("Done", "เสร็จ")
        case .stop: return localized("Stop", "หยุด")
        }
    }
}

// All coordinates are relative to the selected region, with a top-left origin.
struct Step: Decodable {
    let action: Action
    var label: String
    var text: String?
    var x: Int?, y: Int?, endX: Int?, endY: Int?

    func validated() throws -> Self {
        let problem = Blocked(
            localized("Could not verify the target. Try a more specific name.", "ตรวจเป้าหมายไม่ได้ ลองระบุให้ชัดเจนขึ้น"))
        guard !label.isEmpty, label.count <= 240,
            !label.unicodeScalars.contains(where: {
                CharacterSet.controlCharacters.contains($0) || CharacterSet.newlines.contains($0)
            })
        else { throw problem }
        switch action {
        case .click, .double, .point, .drag:
            var coords = [x, y]
            if action == .drag { coords += [endX, endY] }
            guard coords.allSatisfy({ (0..<1000).contains($0 ?? -1) }) else { throw problem }
        case .type:
            guard let text, !text.isEmpty, text.utf16.count <= 240,
                !text.unicodeScalars.contains(where: {
                    CharacterSet.controlCharacters.contains($0) || CharacterSet.newlines.contains($0)
                })
            else {
                throw Blocked(
                    localized(
                        "Use a single line of up to 240 characters.", "รองรับข้อความบรรทัดเดียว ไม่เกิน 240 ตัวอักษร"))
            }
        case .key:
            guard Self.keys.contains(text ?? "") else { throw problem }
        case .scroll:
            guard text == "up" || text == "down" else { throw problem }
        case .stop, .done: break
        }
        return self
    }

    static let keys = [
        "enter", "tab", "left", "right", "up", "down", "selectAll", "backspace", "save", "undo", "find",
    ]

    var description: String {
        let value = [.type, .key, .scroll].contains(action) ? (text ?? "") : label
        return "\(action.title)  \(value)"
    }

    func matches(_ other: Step) -> Bool {
        guard action == other.action else { return false }
        switch action {
        case .type, .key, .scroll: return text == other.text
        case .done: return true
        case .stop: return false
        default:
            func near(_ a: Int?, _ b: Int?) -> Bool {
                guard let a, let b else { return false }
                return abs(a - b) <= 12
            }
            return near(x, other.x) && near(y, other.y)
                && (action != .drag || (near(endX, other.endX) && near(endY, other.endY)))
        }
    }

    func position(in area: CGRect, end: Bool = false) -> CGPoint? {
        guard !end || action == .drag, [.point, .click, .double, .drag].contains(action),
            let a = end ? endX : x, let b = end ? endY : y
        else { return nil }
        return CGPoint(
            x: area.minX + CGFloat(a) * area.width / 1000, y: area.minY + CGFloat(b) * area.height / 1000)
    }
}

struct Target {
    let label: String
    let x: Int
    let y: Int
}

enum Local {
    static func commands(_ input: String) -> [String] {
        if ["type ", "พิมพ์"].contains(where: { input.lowercased().hasPrefix($0) }) { return [input] }
        return input.replacingOccurrences(
            of: #"(?i)\s+then\s+|\s*แล้ว(?:ก็)?\s*|\s*;\s*"#, with: "\n", options: .regularExpression
        )
        .components(separatedBy: .newlines).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    }

    static func reconcile(_ proposed: Step, _ second: Step?, command: String, targets: [Target]) throws -> (
        Step, Bool
    ) {
        let direct = try? plan(command, targets: targets)
        if let direct, [.click, .double, .point, .drag].contains(direct.action), direct.action == proposed.action {
            let disagrees = !direct.matches(proposed) || (second.map { !direct.matches($0) } ?? false)
            if disagrees {
                // An exact, unique literal may resolve one wrong location, but must always be reviewed.
                guard second == nil || direct.matches(proposed) || second.map(direct.matches) == true else {
                    throw Blocked(
                        localized(
                            "Position does not match the text. Select another region.",
                            "ตำแหน่งไม่ตรงกับข้อความที่พบ เลือกพื้นที่ใหม่"))
                }
                guard second == nil || second?.action == direct.action else {
                    throw Blocked(
                        localized("The two models suggested different actions.", "สองคำตอบเสนอคนละการกระทำ"))
                }
                return (direct, true)
            }
        }
        if let second, !proposed.matches(second) {
            throw Blocked(
                localized(
                    "The models disagree. Specify the target or narrow the region.",
                    "สองคำตอบไม่ตรงกัน ลองระบุเป้าหมายหรือเลือกพื้นที่ให้แคบลง"))
        }
        return (proposed, false)
    }

    static func navigation(_ command: String, step: Step, targets: [Target]) -> Bool {
        let tabs = ["appearance", "performance", "system", "general", "รูปลักษณ์", "ประสิทธิภาพ", "ระบบ", "ทั่วไป"]
        guard step.action == .click, let direct = try? plan(command, targets: targets),
            tabs.contains(direct.label.lowercased()), direct.matches(step)
        else { return false }
        return true
    }

    static func plan(_ command: String, targets: [Target]) throws -> Step {
        let prefixes: [(Action, [String])] = [
            (.double, ["double click ", "double-click ", "ดับเบิลคลิก", "ดับเบิ้ลคลิก"]),
            (.click, ["click on ", "click ", "คลิกที่", "คลิก"]),
            (.drag, ["drag ", "ลาก"]), (.point, ["point at ", "point ", "ชี้ที่", "ชี้"]),
            (.type, ["type ", "พิมพ์"]), (.key, ["press ", "กดปุ่ม", "กด "]), (.scroll, ["scroll ", "เลื่อน"]),
        ]
        if ["find", "ค้นหา"].contains(command.lowercased()) {
            return Step(action: .key, label: localized("Find", "ค้นหา"), text: "find")
        }
        var verb = Action.click
        var value = command
        for (action, choices) in prefixes {
            if let p = choices.first(where: { command.lowercased().hasPrefix($0) }) {
                verb = action
                value = String(command.dropFirst(p.count)).trimmingCharacters(in: .whitespaces)
                break
            }
        }
        guard !value.isEmpty else { throw Blocked(localized("Specify a button or text.", "ระบุชื่อปุ่มหรือข้อความ")) }
        if [.key, .type, .scroll].contains(verb) {
            if verb == .type && value.hasPrefix("\"") && value.hasSuffix("\"") && value.count >= 2 {
                value = String(value.dropFirst().dropLast())
            }
            let aliases = [
                "บน": "up", "ขึ้น": "up", "ลง": "down", "ล่าง": "down", "เลือกทั้งหมด": "selectAll",
                "บันทึก": "save", "ลบ": "backspace", "เอนเทอร์": "enter", "ย้อนกลับ": "undo",
            ]
            let key =
                aliases[value] ?? Step.keys.first(where: { $0.lowercased() == value.lowercased() })
                ?? value.lowercased()
            return try Step(action: verb, label: verb.title, text: verb == .type ? value : key).validated()
        }
        func find(_ name: String) throws -> Target {
            let term = name.trimmingCharacters(in: .whitespaces)
            let found = targets.filter { $0.label.localizedCaseInsensitiveCompare(term) == .orderedSame }
            guard found.count == 1 else {
                throw Blocked(
                    found.isEmpty
                        ? localized(
                            "Could not find “\(term)”. Try another region.", "ไม่พบ “\(term)” ลองเลือกพื้นที่ใหม่")
                        : localized(
                            "Several matches for “\(term)”. Narrow the region.",
                            "พบ “\(term)” หลายจุด เลือกพื้นที่ให้แคบลง"))
            }
            return found[0]
        }
        let names =
            verb == .drag
            ? value.replacingOccurrences(
                of: #"(?i)\s+to\s+|\s*ไป(?:ที่)?\s*"#,
                with: "\n", options: .regularExpression
            ).components(separatedBy: "\n") : [value]
        let first = try find(names[0])
        var step = Step(action: verb, label: value, x: first.x, y: first.y)
        if verb == .drag {
            guard names.count == 2 else { throw Blocked(localized("Try “Drag A to B”", "ลองใช้ ลาก A ไป B")) }
            let last = try find(names[1])
            step.endX = last.x
            step.endY = last.y
        }
        return try step.validated()
    }
}
