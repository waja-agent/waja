import AppKit
import ScreenCaptureKit
import Vision

extension NSScreen {
    var displayID: CGDirectDisplayID {
        (deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value ?? 0
    }
    var bounds: CGRect { CGDisplayBounds(displayID) }
    func cocoa(_ rect: CGRect) -> CGRect {
        CGRect(
            x: frame.minX + rect.minX - bounds.minX, y: frame.maxY - (rect.maxY - bounds.minY),
            width: rect.width, height: rect.height)
    }
}

struct Frame {
    let image: CGImage
    let region: CGRect
    let pid: pid_t
    var windowID: CGWindowID? = nil

    func sameSource(as other: Frame) -> Bool {
        pid == other.pid && windowID == other.windowID && region == other.region
    }

    @MainActor
    static func observe(_ screen: NSScreen, region: CGRect) async throws -> Frame {
        guard CGPreflightScreenCaptureAccess() else {
            throw Blocked(
                localized(
                    "Allow Screen Recording for Waja in System Settings and reopen the app.",
                    "อนุญาตการบันทึกหน้าจอให้ Waja ในการตั้งค่าระบบ แล้วเปิดแอปใหม่"))
        }
        guard let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier,
            pid != ProcessInfo.processInfo.processIdentifier
        else { throw Blocked(localized("Choose a target app and try again.", "เลือกแอปปลายทาง แล้วลองอีกครั้ง")) }
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let display = content.displays.first(where: { $0.displayID == screen.displayID }),
            screen.bounds.contains(region), region.width >= 50, region.height >= 50
        else {
            throw Blocked(localized("Select another display or region.", "เลือกจอหรือพื้นที่ใหม่"))
        }
        let windows = Set(NSApp.windows.map { $0.windowNumber })
        let skip = content.windows.filter {
            $0.owningApplication?.processID == ProcessInfo.processInfo.processIdentifier
                || windows.contains(Int($0.windowID))
        }
        let filter = SCContentFilter(display: display, excludingWindows: skip)
        let config = SCStreamConfiguration()
        config.sourceRect = region.offsetBy(dx: -screen.bounds.minX, dy: -screen.bounds.minY)
        let scale = min(1600 / max(region.width, region.height), screen.backingScaleFactor)
        config.width = Int(region.width * scale)
        config.height = Int(region.height * scale)
        config.showsCursor = false
        config.captureResolution = .best
        let front = content.windows.first {
            $0.owningApplication?.processID == pid && $0.windowLayer == 0 && $0.frame.intersects(region)
        }
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else {
            throw Blocked(localized("The active app changed. Try again.", "แอปเปลี่ยนแล้ว กรุณาลองใหม่"))
        }
        return Frame(image: image, region: region, pid: pid, windowID: front?.windowID)
    }

    func jpeg() throws -> String {
        guard
            let data = NSBitmapImageRep(cgImage: image).representation(
                using: .jpeg, properties: [.compressionFactor: 0.84])
        else { throw Blocked(localized("Could not convert the image.", "แปลงภาพไม่ได้")) }
        return data.base64EncodedString()
    }

    func ocr(accurate: Bool = false) async throws -> [Target] {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = accurate ? .accurate : .fast
        request.automaticallyDetectsLanguage = accurate
        request.usesLanguageCorrection = false
        try VNImageRequestHandler(cgImage: image).perform([request])
        return (request.results ?? []).compactMap { observation in
            guard let candidate = observation.topCandidates(1).first, candidate.confidence >= 0.45 else {
                return nil
            }
            let box = observation.boundingBox
            return Target(label: candidate.string, x: Int(box.midX * 1000), y: Int((1 - box.midY) * 1000))
        }
    }

    // Revalidate the visible target immediately before acting, including after waiting for approval.
    func unchanged(_ newer: Frame, _ step: Step) -> Bool {
        guard sameSource(as: newer), image.width == newer.image.width,
            image.height == newer.image.height
        else { return false }
        let screen = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        var areas = [screen]
        for end in [false, true] {
            if let point = step.position(in: screen, end: end) {
                areas.append(screen.intersection(CGRect(x: point.x - 42, y: point.y - 24, width: 84, height: 48)))
            }
        }
        func sample(_ img: CGImage, _ rect: CGRect) -> [UInt8]? {
            guard let crop = img.cropping(to: rect) else { return nil }
            guard
                let ctx = CGContext(
                    data: nil, width: 64, height: 48, bitsPerComponent: 8,
                    bytesPerRow: 64, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0)
            else { return nil }
            ctx.interpolationQuality = .high
            ctx.draw(crop, in: CGRect(x: 0, y: 0, width: 64, height: 48))
            guard let bytes = ctx.makeImage()?.dataProvider?.data, CFDataGetLength(bytes) == 64 * 48 else {
                return nil
            }
            return Array(bytes as Data)
        }
        return areas.allSatisfy { area in
            guard let a = sample(image, area), let b = sample(newer.image, area) else { return false }
            let changed = zip(a, b).filter { abs(Int($0) - Int($1)) > 22 }.count
            return changed < a.count / 20
        }
    }
}

enum Input {
    static let tag: Int64 = 0x5741_4A41
    static func permission() -> Bool {
        AXIsProcessTrustedWithOptions(
            [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary)
    }
    static func post(_ event: CGEvent?) throws {
        guard let event else { throw Blocked(localized("Could not create an input event.", "สร้างเหตุการณ์ไม่ได้")) }
        event.setIntegerValueField(.eventSourceUserData, value: tag)
        event.post(tap: .cghidEventTap)
    }

    // One scalar per key keeps supplementary characters intact.
    static func chunks(_ text: String) -> [[UInt16]] {
        text.unicodeScalars.map { Array(String($0).utf16) }
    }

    @MainActor static func focusedField(pid: pid_t) throws -> AXUIElement? {
        let app = AXUIElementCreateApplication(pid)
        var focused: CFTypeRef?
        guard AXUIElementCopyAttributeValue(app, kAXFocusedUIElementAttribute as CFString, &focused) == .success,
            let focused, CFGetTypeID(focused) == AXUIElementGetTypeID()
        else { return nil }
        let field = focused as! AXUIElement
        var subrole: CFTypeRef?
        if AXUIElementCopyAttributeValue(field, kAXSubroleAttribute as CFString, &subrole) == .success,
            subrole as? String == kAXSecureTextFieldSubrole
        {
            throw Blocked(localized("Please fill in password fields yourself.", "กรุณากรอกข้อมูลในช่องรหัสผ่านด้วยตนเอง"))
        }
        return field
    }

    static func fieldValue(_ field: AXUIElement) -> String? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(field, kAXValueAttribute as CFString, &value) == .success else {
            return nil
        }
        return value as? String
    }

    static func replacing(_ old: String, range: CFRange, with text: String) throws -> String {
        func boundary(_ offset: Int) -> Bool {
            let units = old.utf16
            if offset == units.count { return true }
            let unit = units[units.index(units.startIndex, offsetBy: offset)]
            return !(0xDC00...0xDFFF).contains(unit)
        }
        guard range.location >= 0, range.length >= 0, range.location <= old.utf16.count,
            range.length <= old.utf16.count - range.location,
            boundary(range.location), boundary(range.location + range.length),
            let selection = Range(NSRange(location: range.location, length: range.length), in: old)
        else { throw Blocked(localized("Check the cursor position.", "ตรวจตำแหน่งเคอร์เซอร์อีกครั้ง")) }
        return old.replacingCharacters(in: selection, with: text)
    }

    // Some input sources duplicate synthetic keys in Chromium. Use a single
    // accessibility edit in plain text fields and verify it without logging values.
    @MainActor static func editField(_ field: AXUIElement, pid: pid_t, text: String) async throws -> Bool {
        var role: CFTypeRef?
        guard AXUIElementCopyAttributeValue(field, kAXRoleAttribute as CFString, &role) == .success else {
            return false
        }
        if ["AXWebArea", "AXButton", "AXLink", "AXWindow"].contains(role as? String ?? "") {
            throw Blocked(localized("Click a text field before typing.", "กรุณาคลิกช่องข้อความก่อนพิมพ์"))
        }
        let attr = kAXValueAttribute as CFString
        var writable = DarwinBoolean(false)
        guard role as? String == kAXTextFieldRole,
            AXUIElementIsAttributeSettable(field, attr, &writable) == .success, writable.boolValue,
            let old = fieldValue(field)
        else { return false }
        var range = CFRange()
        if !old.isEmpty {
            var selected: CFTypeRef?
            guard
                AXUIElementCopyAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, &selected)
                    == .success,
                let selected, CFGetTypeID(selected) == AXValueGetTypeID(),
                AXValueGetValue(selected as! AXValue, .cfRange, &range)
            else {
                throw Blocked(
                    localized(
                        "Could not verify cursor position. Please type manually.",
                        "ตรวจตำแหน่งเคอร์เซอร์ไม่ได้ กรุณาพิมพ์เอง"))
            }
        }
        let new = try replacing(old, range: range, with: text)
        try checkFocus(pid)
        guard let current = try focusedField(pid: pid), CFEqual(current, field), fieldValue(field) == old,
            AXUIElementSetAttributeValue(field, attr, new as CFString) == .success
        else {
            throw Blocked(
                localized("Could not edit the field. Check your selection.", "แก้ไขช่องข้อความไม่ได้ ตรวจช่องที่เลือกอีกครั้ง")
            )
        }
        try await Task.sleep(nanoseconds: 180_000_000)
        guard fieldValue(field) == new else {
            throw Blocked(
                localized(
                    "The field does not match the command. Check before continuing.",
                    "ข้อความในช่องไม่ตรงกับคำสั่ง โปรดตรวจสอบก่อนทำต่อ"))
        }
        if !old.isEmpty {
            var caret = CFRange(location: range.location + text.utf16.count, length: 0)
            if let next = AXValueCreate(.cfRange, &caret) {
                AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, next)
            }
        }
        return true
    }

    @MainActor static func key(_ step: Step, pid: pid_t) async throws {
        let codes: [String: CGKeyCode] = [
            "enter": 36, "tab": 48, "left": 123, "right": 124, "up": 126, "down": 125,
            "selectAll": 0, "backspace": 51, "save": 1, "undo": 6, "find": 3,
        ]
        guard let text = step.text else { throw Blocked(localized("No text", "ไม่มีข้อความ")) }
        if step.action == .type {
            let field = try focusedField(pid: pid)
            if let field, try await editField(field, pid: pid, text: text) { return }
            let empty = field.map { fieldValue($0) == "" } ?? false
            for (index, units) in chunks(text).enumerated() {
                if index > 0 { try await Task.sleep(nanoseconds: 12_000_000) }
                try checkFocus(pid)
                for down in [true, false] {
                    let e = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)
                    e?.flags = []
                    e?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                    try post(e)
                }
            }
            if empty, let field {
                try await Task.sleep(nanoseconds: 160_000_000)
                if let actual = fieldValue(field), actual != text {
                    throw Blocked(
                        localized(
                            "The field does not match the command. Check before continuing.",
                            "ข้อความในช่องไม่ตรงกับคำสั่ง โปรดตรวจสอบก่อนทำต่อ"))
                }
            }
        } else if let code = codes[text] {
            for down in [true, false] {
                let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)
                event?.flags = ["selectAll", "save", "undo", "find"].contains(text) ? .maskCommand : []
                try post(event)
            }
        } else {
            throw Blocked(localized("Unsupported key", "ปุ่มนี้ไม่รองรับ"))
        }
    }

    @MainActor
    static func checkFocus(_ pid: pid_t) throws {
        try Task.checkCancellation()
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid, AXIsProcessTrusted(),
            NSEvent.modifierFlags.intersection([.command, .control, .option, .shift]).isEmpty
        else {
            throw Blocked(
                localized(
                    "Check the target app and permissions. Release shortcut keys first.",
                    "ตรวจแอปปลายทาง สิทธิ์ และปล่อยปุ่มคีย์ลัดก่อน"))
        }
    }

    @MainActor
    static func perform(_ step: Step, region: CGRect, pid: pid_t) async throws {
        try checkFocus(pid)
        if step.action == .key || step.action == .type {
            try await key(step, pid: pid)
            return
        }
        if step.action == .scroll {
            let event = CGEvent(
                scrollWheelEvent2Source: nil, units: .line, wheelCount: 1,
                wheel1: step.text == "up" ? 6 : -6, wheel2: 0, wheel3: 0)
            event?.location = CGPoint(x: region.midX, y: region.midY)
            try post(event)
            return
        }
        guard let start = step.position(in: region), region.contains(start),
            [.click, .double, .drag].contains(step.action)
        else { throw Blocked(localized("Invalid target", "เป้าหมายไม่ถูกต้อง")) }
        let original = CGEvent(source: nil)?.location
        func pointer(_ kind: CGEventType, _ point: CGPoint, _ count: Int64) throws {
            let e = CGEvent(mouseEventSource: nil, mouseType: kind, mouseCursorPosition: point, mouseButton: .left)
            e?.flags = []
            e?.setIntegerValueField(.mouseEventClickState, value: count)
            try post(e)
        }
        if step.action == .drag {
            try pointer(.mouseMoved, start, 0)
            try await Task.sleep(nanoseconds: 65_000_000)
            try checkFocus(pid)
        }
        var point = start
        for count in 1...(step.action == .double ? 2 : 1) {
            try pointer(.leftMouseDown, start, Int64(count))
            defer { try? pointer(.leftMouseUp, point, Int64(count)) }
            if step.action == .drag, let end = step.position(in: region, end: true) {
                try await Task.sleep(nanoseconds: 95_000_000)
                for i in 1...24 {
                    try await Task.sleep(nanoseconds: 20_000_000)
                    try checkFocus(pid)
                    let f = CGFloat(i) / 24
                    point = CGPoint(x: start.x + (end.x - start.x) * f, y: start.y + (end.y - start.y) * f)
                    try pointer(.leftMouseDragged, point, 1)
                }
                try await Task.sleep(nanoseconds: 75_000_000)
            }
        }
        if step.action == .drag { try await Task.sleep(nanoseconds: 65_000_000) }
        if let original, !Task.isCancelled {
            try pointer(.mouseMoved, original, 0)
        }
    }
}
