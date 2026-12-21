import AppKit

@main enum Tests {
    @MainActor static func main() async throws {
        precondition(AccessKind.screen.title == "Screen Recording" && Action.click.title == "Click")
        precondition(Mode.practice.title == "Practice")
        ControlLanguage.thai = true
        precondition(AccessKind.screen.title == "การบันทึกหน้าจอ" && Action.click.title == "คลิก")
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let target = Target(label: "Appearance", x: 250, y: 600)
        let step = try Local.plan("คลิก Appearance", targets: [target])
        precondition(Local.navigation("คลิก Appearance", step: step, targets: [target]))
        precondition(!Local.navigation("คลิก Appearance", step: step, targets: [target, target]))
        precondition(!Local.navigation("คลิก Pay", step: step, targets: [Target(label: "Pay", x: 250, y: 600)]))
        let area = CGRect(x: -2000, y: 100, width: 1600, height: 1000)
        precondition(step.position(in: area) == CGPoint(x: -1600, y: 700))
        precondition((try? Local.plan("คลิก Appearance", targets: [target, target])) == nil)
        precondition((try? Local.plan("คลิก Appear", targets: [target])) == nil)
        precondition((try? Step(action: .drag, label: "bad", x: 500, y: 20).validated()) == nil)
        precondition((try? Step(action: .type, label: "x", text: "one\ntwo").validated()) == nil)
        precondition((try? Step(action: .key, label: "x", text: "arbitrary").validated()) == nil)
        precondition((try? Step(action: .click, label: "x", x: 1000, y: 0).validated()) == nil)
        precondition(!step.matches(Step(action: .click, label: "different", x: 260, y: 700)))
        precondition(step.matches(Step(action: .click, label: "same", x: 255, y: 602)))
        precondition(Local.commands("คลิก A4 แล้วคลิก A5") == ["คลิก A4", "คลิก A5"])
        precondition(Local.commands("พิมพ์ เสร็จแล้ว") == ["พิมพ์ เสร็จแล้ว"])
        precondition(Bundle.main.bundleIdentifier == "app.waja.mac.control")
        let thai = "สวัสดีครับ วันนี้ทดสอบการควบคุม Waja ด้วยภาษาไทย ๒๕๖๙ 👩‍💻"
        let chunks = Input.chunks(thai)
        precondition(chunks.count == thai.unicodeScalars.count && chunks.allSatisfy { $0.count <= 2 })
        precondition(chunks.map { String(decoding: $0, as: UTF16.self) }.joined().utf16.elementsEqual(thai.utf16))
        let edit = try Input.replacing("A😀B", range: CFRange(location: 1, length: 2), with: thai)
        precondition(edit == "A" + thai + "B")
        precondition((try? Input.replacing("😀", range: CFRange(location: 1, length: 0), with: "a")) == nil)
        precondition((try? Input.replacing("x", range: CFRange(location: 2, length: Int.max), with: "a")) == nil)
        let controller = Controller()
        controller.readAccess = { ControlAccess(screen: true, accessibility: true, microphone: .notDetermined) }
        let practice = Practice(on: controller.display)
        controller.practice = practice
        controller.mode = .practice
        controller.updateTitle()
        let bar = controller.bar
        bar.command.stringValue = "คลิก B4"
        let cancelled = controller.revision
        controller.cancel()
        controller.speechEvent(["draft": "คลิก B5"], revision: cancelled)
        controller.speechEvent(["draft": "  "], revision: controller.revision)
        let recording = controller.revision
        controller.speechEvent(["partial": "คลิก A4"], revision: recording)
        controller.speechEvent(["finishing": true], revision: recording)
        precondition(controller.work == nil && controller.task.isEmpty && bar.command.stringValue == "คลิก B4")
        controller.speechEvent(["draft": " คลิก A4 แล้วคลิก A5 "], revision: recording)
        controller.speechEvent(["draft": "คลิก B4"], revision: recording)
        controller.speechEvent(["error": "ended"], revision: recording)
        precondition(controller.task == "คลิก A4 แล้วคลิก A5")
        try await waitUntil { controller.pending != nil }
        precondition(controller.pending != nil && practice.selected.isEmpty)
        let ready = controller.approvalAt
        controller.approvalAt = controller.clock + 1
        controller.confirm()
        precondition(controller.pending != nil && practice.selected.isEmpty)
        controller.approvalAt = ready
        try await waitUntil { bar.primary?.isEnabled == true }
        let path = CommandLine.arguments.dropFirst().first ?? NSTemporaryDirectory()
        ControlLanguage.thai = false
        try checkAccess(path)
        ControlLanguage.thai = true
        try checkAccess(path)
        try snapshot(bar, to: path + "/review.png")
        try snapshot(practice, to: path + "/practice.png")
        let image = NSBitmapImageRep(data: try Data(contentsOf: URL(fileURLWithPath: path + "/practice.png")))!
            .cgImage!
        let observed = Frame(image: image, region: practice.area, pid: 99)
        precondition(observed.unchanged(observed, step))
        precondition(!observed.unchanged(Frame(image: image, region: practice.area, pid: 100), step))
        let labels = try await observed.ocr()
        let miss = Step(action: .click, label: "ปุ่ม A5", x: 436, y: 307)
        let hit = Step(action: .click, label: "A5", x: 558, y: 335)
        let (fixed, review) = try Local.reconcile(miss, hit, command: "คลิก A5", targets: labels)
        precondition(fixed.matches(hit) && review)
        precondition((try? Local.reconcile(miss, hit, command: "คลิก A5", targets: [])) == nil)
        precondition((try? Local.reconcile(miss, miss, command: "คลิก A5", targets: labels)) == nil)
        precondition(Beat.loop() != nil)
        precondition(labels.contains { $0.label == "A4" })
        controller.confirm()
        try await waitUntil { controller.pending != nil }
        precondition(practice.selected == ["A4"] && controller.pending != nil)
        try snapshot(practice, to: path + "/next.png")
        controller.escape()
        controller.confirm()
        precondition(controller.pending == nil && practice.selected == ["A4"])
        controller.smart = true
        bar.command.stringValue = "คลิก A5"
        controller.start()
        try await waitUntil { controller.work == nil }
        precondition(practice.selected == ["A4", "A5"] && controller.history.count == 1)
        try practice.perform(Local.plan("ลาก A5 ไป B2", targets: practice.targets))
        precondition(practice.selected == ["A4", "B2"])
        try practice.perform(Local.plan("พิมพ์ สวัสดี", targets: practice.targets))
        precondition(practice.titleBox.stringValue == "สวัสดี")
        controller.clear()
        bar.command.stringValue = "คลิก B4"
        controller.start()
        let down = NSEvent.mouseEvent(
            with: .leftMouseDown, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: practice.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 1)!
        controller.event(down)
        precondition(controller.paused && controller.pending != nil && controller.work == nil)
        controller.approvalAt = 0
        controller.confirm()
        precondition(!controller.paused && controller.work != nil)
        let origin = CGPoint(x: bar.frame.maxX + 50, y: bar.frame.midY)
        controller.initialPointer = origin
        for distance in [4.0, 30.0] {
            let point = CGPoint(x: origin.x + distance, y: origin.y)
            let move = NSEvent.mouseEvent(
                with: .mouseMoved, location: bar.convertPoint(fromScreen: point),
                modifierFlags: [], timestamp: 0, windowNumber: bar.windowNumber, context: nil, eventNumber: 2,
                clickCount: 0, pressure: 0)!
            controller.event(move)
            precondition(controller.paused == (distance > 10))
        }
        controller.clear()
        controller.guide = true
        bar.command.stringValue = "คลิก C8"
        controller.start()
        try await waitUntil { controller.overlay != nil }
        precondition(controller.overlay != nil && !practice.selected.contains("C8") && controller.pending == nil)
        controller.clear()
        controller.guide = false
        precondition(practice.commands("Three seats in row C") == ["คลิก ล้าง", "คลิก C4", "คลิก C5", "คลิก C6"])
        practice.openPoster()
        let instructions = practice.commands("เปลี่ยนโปสเตอร์เป็นสีเหลือง วันที่ 24 สิงหาคม แล้วลากสติกเกอร์ไปบนแผ่นเสียง")
        precondition(instructions.count == 3)
        for instruction in instructions {
            try practice.perform(Local.plan(instruction, targets: practice.targets))
        }
        precondition(
            practice.poster.yellow && practice.poster.sticker == practice.poster.record
                && practice.poster.date == "08.24")
        try snapshot(practice, to: path + "/poster.png")
        var moved = observed
        moved.windowID = 77
        precondition(!observed.sameSource(as: moved) && !observed.unchanged(moved, step))
        controller.capture = { _, _ in observed }
        controller.mode = .dual
        controller.practice = nil
        controller.speechEvent(["draft": "test"], revision: controller.revision)
        try await waitUntil { controller.pending != nil }
        precondition(controller.sharedSource == nil && controller.work == nil)
        precondition(bar.status?.subviews.contains { $0 is NSImageView } == true)
        try snapshot(bar, to: path + "/preview.png")
        // Interrupt before the network task begins. Resuming must never reuse permission.
        controller.approvalAt = 0
        controller.confirm()
        precondition(controller.sharedSource != nil && controller.work != nil)
        controller.event(down)
        precondition(controller.paused && controller.sharedSource == nil)
        controller.approvalAt = 0
        controller.confirm()
        try await waitUntil { controller.pending != nil }
        precondition(controller.sharedSource == nil && bar.status?.subviews.contains { $0 is NSImageView } == true)
        controller.exitPanel()

        // No user desktop or real input events. Both test screenshots were rendered above.
        if ProcessInfo.processInfo.environment["WAJA_LIVE"] == "1" {
            try await checkModel(frame: observed, history: [], expected: "A4")
            let png = try Data(contentsOf: URL(fileURLWithPath: path + "/next.png"))
            let second = Frame(image: NSBitmapImageRep(data: png)!.cgImage!, region: practice.area, pid: 99)
            try await checkModel(frame: second, history: ["คลิก  A4"], expected: "A5")
        }
    }

    @MainActor static func checkAccess(_ path: String) throws {
        let owner = Controller()
        let none = ControlAccess(screen: false, accessibility: false, microphone: .notDetermined)
        let partial = ControlAccess(screen: true, accessibility: false, microphone: .denied)
        let keyboard = ControlAccess(screen: true, accessibility: true, microphone: .restricted)
        let full = ControlAccess(screen: true, accessibility: true, microphone: .authorized)
        owner.readAccess = { full }
        owner.reviewed = false
        precondition(owner.needsSetup)
        owner.reviewed = true
        precondition(!owner.needsSetup)
        owner.readAccess = { keyboard }
        precondition(!owner.needsSetup && keyboard.allows(.single, pointing: false))
        owner.readAccess = { partial }
        precondition(owner.needsSetup && partial.allows(.dual, pointing: true))
        precondition(!partial.allows(.local, pointing: false) && !none.allows(.local, pointing: true))
        precondition(none.allows(.practice, pointing: false))
        precondition(!ControlAccess(screen: false, accessibility: true, microphone: .authorized).ready)

        let panel = PermissionPanel(owner)
        owner.permissions = panel
        owner.bar.command.stringValue = "คลิก START"
        owner.readAccess = { none }
        panel.refreshNow()
        func buttons(_ view: NSView) -> [NSButton] {
            view.subviews.flatMap { child in (child as? NSButton).map { [$0] } ?? buttons(child) }
        }
        let controls = buttons(panel.contentView!)
        func has(_ title: String, enabled: Bool, count: Int = 1) -> Bool {
            controls.filter { $0.attributedTitle.string == title && $0.isEnabled == enabled }.count == count
        }
        precondition(
            has(ControlLanguage.thai ? "ขอสิทธิ์" : "Allow", enabled: true, count: 3)
                && has(ControlLanguage.thai ? "เปิดแถบควบคุม" : "Open controls", enabled: false))
        owner.finishPermissions(practice: false)
        owner.start()
        precondition(owner.permissions === panel && owner.work == nil && owner.speech == nil)
        try snapshot(panel, to: path + (ControlLanguage.thai ? "/setup.png" : "/setup-en.png"))
        panel.render(partial)
        precondition(
            has(ControlLanguage.thai ? "ใช้โหมดชี้เท่านั้น" : "Point only", enabled: true)
                && has(ControlLanguage.thai ? "เปิดการตั้งค่า" : "Open Settings", enabled: true))
        panel.render(keyboard)
        precondition(
            has(ControlLanguage.thai ? "เปิดแถบควบคุม" : "Open controls", enabled: true)
                && has(ControlLanguage.thai ? "ถูกจำกัด" : "Restricted", enabled: false))
        panel.render(full)
        precondition(has(ControlLanguage.thai ? "✓ เปิดแล้ว" : "✓ Allowed", enabled: false, count: 3))
        try snapshot(panel, to: path + (ControlLanguage.thai ? "/granted.png" : "/granted-en.png"))
        panel.close()
        precondition(
            owner.permissions == nil && !owner.bar.isVisible && owner.bar.command.stringValue == "คลิก START")
    }

    @MainActor static func waitUntil(_ ready: () -> Bool) async throws {
        for _ in 0..<300 {
            if ready() { return }
            try await Task.sleep(nanoseconds: 20_000_000)
        }
        throw Blocked("Controller did not enter the expected state")
    }

    static func checkModel(frame: Frame, history: [String], expected: String) async throws {
        let jpeg = try frame.jpeg()
        let command = "คลิก A4 แล้วคลิก A5"
        async let a = Worker.plan(task: command, history: history, jpeg: jpeg, verify: false)
        async let b = Worker.plan(task: command, history: history, jpeg: jpeg, verify: true)
        let labels = try await frame.ocr()
        let target = try Local.plan("คลิก " + expected, targets: labels)
        let (primary, other) = try await (a, b)
        let (chosen, review) = try Local.reconcile(primary, other, command: "คลิก " + expected, targets: labels)
        guard chosen.matches(target) else { throw Blocked("Expected " + expected) }
        let outcome = review ? "OCR review" : "matched"
        try FileHandle.standardOutput.write(contentsOf: Data("\(expected) \(outcome)\n".utf8))
    }

    @MainActor static func snapshot(_ panel: NSPanel, to path: String) throws {
        let view = panel.contentView!
        view.layoutSubtreeIfNeeded()
        // Exercise the same small seat labels on standard and Retina displays.
        let bitmap = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(view.bounds.width * 2),
            pixelsHigh: Int(view.bounds.height * 2), bitsPerSample: 8, samplesPerPixel: 4,
            hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        bitmap.size = view.bounds.size
        view.cacheDisplay(in: view.bounds, to: bitmap)
        try bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
    }
}
