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

    @MainActor
    static func observe(_ screen: NSScreen, region: CGRect) async throws -> Frame {
        guard CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() else {
            throw Blocked("อนุญาตการบันทึกหน้าจอให้ Waja ในการตั้งค่าระบบ แล้วเปิดแอปใหม่")
        }
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let display = content.displays.first(where: { $0.displayID == screen.displayID }),
            screen.bounds.contains(region), region.width >= 50, region.height >= 50
        else {
            throw Blocked("เลือกจอหรือพื้นที่ใหม่")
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
        guard let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier else {
            throw Blocked("เลือกแอปปลายทาง")
        }
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else {
            throw Blocked("แอปเปลี่ยนแล้ว กรุณาลองใหม่")
        }
        return Frame(image: image, region: region, pid: pid)
    }

    func jpeg() throws -> String {
        guard
            let data = NSBitmapImageRep(cgImage: image).representation(
                using: .jpeg, properties: [.compressionFactor: 0.84])
        else { throw Blocked("แปลงภาพไม่ได้") }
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
        guard pid == newer.pid, region == newer.region, image.width == newer.image.width,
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
        guard let event else { throw Blocked("สร้างเหตุการณ์ไม่ได้") }
        event.setIntegerValueField(.eventSourceUserData, value: tag)
        event.post(tap: .cghidEventTap)
    }

    static func key(_ step: Step) throws {
        let codes: [String: CGKeyCode] = [
            "enter": 36, "tab": 48, "left": 123, "right": 124, "up": 126, "down": 125,
            "selectAll": 0, "backspace": 51, "save": 1, "undo": 6, "find": 3,
        ]
        guard let text = step.text else { throw Blocked("ไม่มีข้อความ") }
        if step.action == .type {
            let units = Array(text.utf16)
            for down in [true, false] {
                let e = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)
                e?.flags = []
                e?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                try post(e)
            }
        } else if let code = codes[text] {
            for down in [true, false] {
                let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)
                event?.flags = ["selectAll", "save", "undo", "find"].contains(text) ? .maskCommand : []
                try post(event)
            }
        } else {
            throw Blocked("ปุ่มนี้ไม่รองรับ")
        }
    }

    @MainActor
    static func perform(_ step: Step, region: CGRect, pid: pid_t) async throws {
        try Task.checkCancellation()
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid, AXIsProcessTrusted(),
            NSEvent.modifierFlags.intersection([.command, .control, .option, .shift]).isEmpty
        else {
            throw Blocked("ตรวจแอปปลายทาง สิทธิ์ และปล่อยปุ่มคีย์ลัดก่อน")
        }
        if step.action == .key || step.action == .type {
            try key(step)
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
        else { throw Blocked("เป้าหมายไม่ถูกต้อง") }
        let original = CGEvent(source: nil)?.location
        func pointer(_ kind: CGEventType, _ point: CGPoint, _ count: Int64) throws {
            let e = CGEvent(mouseEventSource: nil, mouseType: kind, mouseCursorPosition: point, mouseButton: .left)
            e?.flags = []
            e?.setIntegerValueField(.mouseEventClickState, value: count)
            try post(e)
        }
        var point = start
        for count in 1...(step.action == .double ? 2 : 1) {
            try pointer(.leftMouseDown, start, Int64(count))
            defer { try? pointer(.leftMouseUp, point, Int64(count)) }
            if step.action == .drag, let end = step.position(in: region, end: true) {
                for i in 1...24 {
                    try await Task.sleep(nanoseconds: 12_000_000)
                    let f = CGFloat(i) / 24
                    point = CGPoint(x: start.x + (end.x - start.x) * f, y: start.y + (end.y - start.y) * f)
                    try pointer(.leftMouseDragged, point, 1)
                }
            }
        }
        if let original, !Task.isCancelled {
            try pointer(.mouseMoved, original, 0)
        }
    }
}
