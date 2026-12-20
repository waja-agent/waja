import AppKit

@MainActor
final class Controller: NSObject, NSTextFieldDelegate {
    let bar = Bar()
    var readAccess: () -> ControlAccess = ControlAccess.current
    private static let setupKey = "controlSetupReviewed"
    var reviewed = UserDefaults.standard.bool(forKey: Controller.setupKey)
    var permissions: PermissionPanel?
    private var returningToBar = false
    var display: NSScreen
    var crop: CGRect?
    var mode: Mode = .local
    var practice: Practice?
    var overlay: FloatPanel?
    var work: Task<Void, Never>?
    var speech: Worker?
    var revision = 0
    var pending: (() -> Void)?
    var approvalAt: TimeInterval = 0
    var lastEscape: TimeInterval = -10
    var task = ""
    var history: [String] = []
    var steps: [String] = []
    var initialPointer = CGPoint.zero
    var paused = false
    var smart = false
    var guide = false
    var destination: NSRunningApplication?
    var sharedSource: Frame?
    var capture: (NSScreen, CGRect) async throws -> Frame = { screen, area in
        try await Frame.observe(screen, region: area)
    }
    var monitors: [Any] = []
    var selected: CGRect { crop ?? display.bounds }
    var clock: TimeInterval { ProcessInfo.processInfo.systemUptime }

    override init() {
        display = NSScreen.main ?? NSScreen.screens[0]
        super.init()
        bar.configure(self)
        bar.place(on: display)
        NotificationCenter.default.addObserver(
            self, selector: #selector(displaysChanged),
            name: NSApplication.didChangeScreenParametersNotification, object: nil)
    }

    @objc func displaysChanged() {
        guard let screen = NSScreen.main else {
            exitPanel()
            return
        }
        if let permissions {
            display = screen
            crop = nil
            bar.place(on: screen)
            permissions.present(on: screen)
            return
        }
        guard bar.isVisible || overlay != nil else { return }
        change(.local, on: screen)
        bar.place(on: screen)
    }

    var needsSetup: Bool { !reviewed || !readAccess().ready }

    func show(_ draft: String) {
        if overlay?.contentView is Crop { cancel() }
        if !draft.isEmpty && bar.command.stringValue.isEmpty && work == nil && pending == nil {
            bar.command.stringValue = draft
        }
        if let permissions {
            permissions.present(on: display)
            return
        }
        if !bar.isVisible {
            if let screen = NSScreen.screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) }) {
                display = screen
            }
            crop = nil
            bar.place(on: display)
            if needsSetup {
                showPermissions()
                return
            }
        }
        presentBar()
    }

    private func presentBar() {
        if !bar.isVisible {
            bar.title = "Waja Control"
            updateTitle()
            watch()
        }
        bar.orderFrontRegardless()
        bar.makeKeyAndOrderFront(nil)
        bar.makeFirstResponder(bar.command)
    }

    func showPermissions() {
        if let permissions {
            permissions.present(on: display)
            return
        }
        cancel()
        returningToBar = bar.isVisible
        monitors.forEach { NSEvent.removeMonitor($0) }
        monitors = []
        practice?.silence()
        practice?.orderOut(nil)
        bar.message()
        bar.orderOut(nil)
        let panel = PermissionPanel(self)
        permissions = panel
        panel.present(on: display)
    }

    func dismissPermissions() {
        permissions = nil
        if returningToBar {
            practice?.orderFrontRegardless()
            presentBar()
        }
    }

    func finishPermissions(practice training: Bool) {
        guard let panel = permissions else { return }
        let state = readAccess()
        guard training || state.screen else {
            panel.render(state)
            return
        }
        panel.dismiss()
        permissions = nil
        if !training {
            reviewed = true
            UserDefaults.standard.set(true, forKey: Self.setupKey)
            if !state.accessibility {
                guide = true
                smart = false
            }
        } else {
            guide = false
            smart = false
        }
        let next: Mode = training ? .practice : (mode == .practice ? .local : mode)
        presentBar()
        change(next, on: display)
        bar.makeFirstResponder(bar.command)
    }

    func updateTitle() {
        let rect = practice?.area ?? selected
        let area = crop != nil ? localized("Region", "พื้นที่") : localized("Screen", "หน้าจอ")
        bar.title(
            "\(mode.title)   ·   \(area) \(Int(rect.width)) × \(Int(rect.height))"
                + (guide ? localized("   ·   Point only", "   ·   ชี้เท่านั้น") : (smart ? "   ·   Smart" : "")))
    }

    func cancel() {
        revision += 1
        work?.cancel()
        work = nil
        speech?.stop()
        speech = nil
        bar.mic.image = NSImage(
            systemSymbolName: "waveform", accessibilityDescription: localized("Speak Thai", "พูดไทย"))
        bar.mic.setAccessibilityLabel(localized("Speak Thai", "พูดไทย"))
        bar.mic.layer?.backgroundColor = blue.withAlphaComponent(0.1).cgColor
        pending = nil
        sharedSource = nil
        overlay?.orderOut(nil)
        overlay = nil
        paused = false
        bar.running(false)
    }

    @objc func exitPanel() {
        permissions?.dismiss()
        permissions = nil
        cancel()
        monitors.forEach { NSEvent.removeMonitor($0) }
        monitors = []
        bar.message()
        bar.orderOut(nil)
        practice?.silence()
        practice?.orderOut(nil)
        practice = nil
        destination = nil
        mode = .local
        smart = false
        guide = false
        history = []
        task = ""
        steps = []
        bar.command.stringValue = ""
    }

    @objc func clear() {
        cancel()
        bar.command.stringValue = ""
        bar.message()
        bar.makeFirstResponder(bar.command)
    }

    func escape() {
        practice?.silence()
        let selecting = overlay?.contentView is Crop
        if clock - lastEscape < 1 {
            exitPanel()
        } else {
            cancel()
            if selecting { bar.makeKeyAndOrderFront(nil) }
            bar.orderFrontRegardless()
            bar.message(
                localized("Stopped   ·   Press Esc again to close", "หยุดแล้ว   ·   กด Esc อีกครั้งเพื่อออก"),
                color: .systemOrange)
        }
        lastEscape = clock
    }

    func watch() {
        let mask: NSEvent.EventTypeMask = [
            .mouseMoved, .leftMouseDragged, .keyDown, .leftMouseDown, .rightMouseDown, .scrollWheel,
        ]
        if let monitor = NSEvent.addGlobalMonitorForEvents(
            matching: mask, handler: { [weak self] e in self?.event(e) })
        {
            monitors.append(monitor)
        }
        if let monitor = NSEvent.addLocalMonitorForEvents(
            matching: mask,
            handler: { [weak self] e in
                if let panel = e.window as? FloatPanel, panel.editShortcut(e) { return nil }
                if self?.event(e) == true { return nil }
                return e
            })
        {
            monitors.append(monitor)
        }
    }

    @discardableResult func event(_ event: NSEvent) -> Bool {
        if event.cgEvent?.getIntegerValueField(.eventSourceUserData) == Input.tag { return false }
        if event.type == .keyDown && event.keyCode == 53 {
            if !event.isARepeat { escape() }
            return true
        }
        guard work != nil || pending != nil else { return false }
        if event.window === bar && (event.type == .leftMouseDown || event.type == .keyDown) { return false }
        if [.mouseMoved, .leftMouseDragged].contains(event.type) {
            let p = event.window?.convertPoint(toScreen: event.locationInWindow) ?? event.locationInWindow
            if pending != nil || bar.frame.contains(p) { return false }
            if hypot(p.x - initialPointer.x, p.y - initialPointer.y) < 10 { return false }
        }
        guard !paused else { return false }
        let wasWorking = work != nil
        cancel()
        paused = true
        if wasWorking {
            ask(
                localized("You took control", "คุณรับช่วงควบคุมแล้ว"),
                detail: localized(
                    "Paused before the next step. Check the screen before resuming.",
                    "หยุดก่อนทำขั้นตอนถัดไป ตรวจหน้าจออีกครั้งเมื่อทำต่อ"), button: localized("Resume  ▶", "ทำต่อ  ▶")
            ) {
                [weak self] in
                self?.advance()
            }
        } else {
            bar.message(
                localized(
                    "Confirmation cancelled   ·   Press Start to scan again",
                    "ยกเลิกการยืนยันแล้ว   ·   กดเริ่มเพื่อดูหน้าจอใหม่"), color: .systemOrange)
        }
        return false
    }

    func controlTextDidChange(_ obj: Notification) {
        if work != nil || pending != nil || speech != nil { cancel() }
        bar.message()
    }

    @objc func press() {
        if work != nil || speech != nil || pending != nil {
            cancel()
            bar.message(localized("Stopped", "หยุดแล้ว"), color: .systemOrange)
        } else {
            start()
        }
    }

    @objc func start() {
        guard speech == nil, permissions == nil else { return }
        if mode != .practice && !readAccess().allows(mode, pointing: guide) {
            showPermissions()
            return
        }
        cancel()
        task = bar.command.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        history = []
        guard !task.isEmpty else {
            bar.message(
                mode == .practice
                    ? localized("Try “Click A4 then click A5”", "ลองพิมพ์ “คลิก A4 แล้วคลิก A5”")
                    : localized("Type a command or use the mic to speak Thai", "พิมพ์คำสั่ง หรือกดไมค์เพื่อพูดภาษาไทย"))
            return
        }
        steps = practice?.commands(task) ?? Local.commands(task)
        advance()
    }

    // Show the exact first image before any request. After takeover the user
    // reviews a fresh image even if the next step is in the same app.
    func reviewSharing(_ frame: Frame) {
        let app = NSRunningApplication(processIdentifier: frame.pid)?.localizedName ?? display.localizedName
        let detail =
            localized(
                "Share the \(crop == nil ? "full screen" : "selected area") and command with Waja’s main model at each step, up to 12 steps.",
                "ส่งภาพ\(crop == nil ? "เต็มจอ" : "เฉพาะพื้นที่")และคำสั่งให้โมเดลหลักของ Waja ทุกขั้น สูงสุด 12 ขั้น")
            + (mode == .dual ? localized(" · Two requests per step", " · สองคำขอต่อขั้น") : "")
            + localized(" · Review before sharing", " · ตรวจภาพก่อนแชร์")
        ask(
            localized("Review before sharing   ·   \(app)", "ตรวจภาพก่อนแชร์   ·   \(app)"), detail: detail,
            button: localized("Share for this task", "แชร์สำหรับงานนี้"), preview: frame.image
        ) {
            [weak self] in
            self?.sharedSource = frame
            self?.advance(reviewed: frame)
        }
    }

    func ask(
        _ title: String, detail: String, button: String, preview: CGImage? = nil, action: @escaping () -> Void
    ) {
        pending = action
        bar.running(true)
        bar.message(title, color: .systemOrange, detail: detail, owner: self, button: button, preview: preview)
        approvalAt = clock + 0.4
        bar.primary?.isEnabled = false
        let current = revision
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.41) { [weak self] in
            guard self?.revision == current else { return }
            self?.bar.primary?.isEnabled = true
        }
    }

    @objc func confirm() {
        guard let run = pending, clock >= approvalAt else { return }
        pending = nil
        bar.primary?.isEnabled = false
        run()
    }

    @objc func microphone() {
        guard permissions == nil else { return }
        practice?.silence()
        if let speech {
            try? speech.write(Data("stop\n".utf8))
            bar.message(localized("Transcribing Thai…", "กำลังถอดเสียงภาษาไทย…"))
            return
        }
        guard readAccess().microphone == .authorized else {
            showPermissions()
            return
        }
        cancel()
        let current = revision
        bar.message(localized("Starting microphone…", "กำลังเปิดไมค์บนเครื่อง…"))
        bar.running(true)
        bar.mic.image = NSImage(
            systemSymbolName: "pause.fill", accessibilityDescription: localized("Stop recording", "หยุดพูด"))
        bar.mic.setAccessibilityLabel(localized("Stop recording", "หยุดพูด"))
        do {
            speech = try Worker.listen { [weak self] item in
                self?.speechEvent(item, revision: current)
            }
        } catch { fail(error) }
    }

    func speechEvent(_ item: [String: Any], revision current: Int) {
        guard revision == current else { return }
        if item["error"] != nil {
            fail(
                Blocked(
                    localized(
                        "Check the microphone and voice model in Waja.", "ถอดเสียงไม่ได้ ตรวจไมค์และโมเดลเสียงใน Waja"))
            )
        } else if let draft = item["draft"] as? String {
            let command = draft.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !command.isEmpty else {
                fail(Blocked(localized("No speech detected. Try again.", "ไม่ได้ยินเสียงพูด ลองอีกครั้ง")))
                return
            }
            // Retire the recording before starting. Its exit callback can arrive during the task.
            cancel()
            bar.command.stringValue = command
            start()
        } else if item["finishing"] != nil {
            bar.message(localized("Transcribing Thai…", "กำลังถอดเสียงภาษาไทย…"))
        } else if item["listening"] != nil {
            bar.message(
                localized(
                    "Listening   ·   Starts automatically when you finish speaking",
                    "กำลังฟัง   ·   พูดจบแล้วเริ่มงานอัตโนมัติ"))
        } else if let level = item["level"] as? Double {
            bar.mic.layer?.backgroundColor =
                blue.withAlphaComponent(min(0.8, 0.14 + level * 3)).cgColor
        }
    }

    func change(_ mode: Mode, on screen: NSScreen) {
        cancel()
        practice?.silence()
        practice?.orderOut(nil)
        practice = nil
        if display.displayID != screen.displayID { crop = nil }
        display = screen
        self.mode = mode
        if mode == .practice {
            destination = nil
            crop = nil
            practice = Practice(on: screen)
            practice?.orderFrontRegardless()
            bar.place(on: display)
        }
        updateTitle()
        bar.orderFrontRegardless()
        bar.message(
            mode == .practice
                ? localized("Try “Click A4 then click A5”", "ลองพิมพ์ “คลิก A4 แล้วคลิก A5”")
                : (mode == .local
                    ? localized(
                        "Read buttons locally. Try “Click Settings then click Appearance”",
                        "อ่านชื่อปุ่มบนเครื่อง เช่น คลิก Settings แล้วคลิก Appearance")
                    : localized(
                        "Review the area before sharing with Waja’s main model",
                        "ตรวจพื้นที่ก่อนแชร์ภาพ   ·   ใช้โมเดลหลักของ Waja")))
    }

    @objc func applications() {
        cancel()
        bar.message()
        let menu = NSMenu()
        let front = menu.addItem(
            withTitle: localized("Use frontmost app", "ใช้แอปด้านหน้า"), action: #selector(chooseApp(_:)),
            keyEquivalent: "")
        front.target = self
        front.state = destination == nil ? .on : .off
        menu.addItem(.separator())
        for app in NSWorkspace.shared.runningApplications
            .filter({ $0.activationPolicy == .regular && $0.bundleURL != nil })
            .sorted(by: { ($0.localizedName ?? "") < ($1.localizedName ?? "") })
        {
            guard let name = app.localizedName else { continue }
            let item = menu.addItem(withTitle: name, action: #selector(chooseApp(_:)), keyEquivalent: "")
            item.representedObject = app
            item.target = self
            if app == destination { item.state = .on }
        }
        menu.popUp(positioning: nil, at: CGPoint(x: 270, y: 31), in: bar.top)
    }

    @objc func chooseApp(_ item: NSMenuItem) {
        if mode == .practice { change(.local, on: display) }
        destination = item.representedObject as? NSRunningApplication
        guard let app = destination else {
            bar.message(localized("Use the frontmost app when you press Start", "ใช้แอปที่อยู่ด้านหน้าเมื่อกดเริ่ม"))
            return
        }
        let id = revision
        guard !app.isTerminated, let url = app.bundleURL else {
            fail(Blocked(localized("That app closed. Choose another app.", "แอปปิดแล้ว กรุณาเลือกใหม่")))
            return
        }
        bar.resignKey()
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        NSWorkspace.shared.openApplication(at: url, configuration: config) { [weak self] activated, _ in
            DispatchQueue.main.async {
                guard let self, id == self.revision else { return }
                guard activated == app else {
                    self.fail(
                        Blocked(
                            localized(
                                "Could not open the target app. Choose another app.",
                                "เปิดแอปเป้าหมายไม่ได้ กรุณาเลือกใหม่")))
                    return
                }
                self.bar.message(
                    localized("Selected   ·   ", "เลือกแล้ว   ·   ") + (app.localizedName ?? ""),
                    detail: localized("Check the area and press Start to take control", "ตรวจพื้นที่และกดเริ่มเพื่อควบคุม"))
                self.bar.orderFrontRegardless()
            }
        }
    }

    @objc func menu() {
        cancel()
        bar.message()
        let menu = NSMenu()
        func option(_ title: String, _ id: Int, _ selected: Bool = false) {
            let item = menu.addItem(withTitle: title, action: #selector(select(_:)), keyEquivalent: "")
            item.target = self
            item.tag = id
            if selected { item.state = .on }
        }
        for (index, choice) in Mode.allCases.enumerated() {
            option(
                [
                    localized("Practice  ·  No permissions needed", "สนามฝึก  ·  ไม่ใช้สิทธิ์"),
                    localized("Local OCR  ·  On device", "Local OCR  ·  อ่านบนเครื่อง"),
                    localized("Single  ·  Image analysis", "Single  ·  วิเคราะห์ภาพ"),
                    localized("Dual  ·  Cross-check targets", "Dual  ·  ตรวจเป้าหมายคู่"),
                ][index], index, mode == choice)
        }
        menu.addItem(.separator())
        for (index, screen) in NSScreen.screens.enumerated() {
            option(
                screen.localizedName, 100 + index,
                screen.displayID == display.displayID && crop == nil && practice == nil)
        }
        option(localized("Select region…", "ลากเลือกพื้นที่…"), 10, crop != nil)
        menu.addItem(.separator())
        option(localized("Point only  ·  No clicks or typing", "ชี้เท่านั้น  ·  ไม่คลิกหรือพิมพ์"), 15, guide)
        option(localized("Confirm each step", "ยืนยันทุกขั้น"), 11, !smart && !guide)
        option(
            localized("Smart  ·  Practice and navigation tabs only", "Smart  ·  เฉพาะสนามฝึกและแท็บนำทาง"), 12, smart)
        option(localized("Center on screen", "ย้ายกลับกลางจอ"), 13)
        menu.addItem(.separator())
        option(localized("Permissions…", "สิทธิ์การใช้งาน…"), 16)
        option(localized("Help", "วิธีใช้"), 14)
        menu.popUp(positioning: nil, at: CGPoint(x: 15, y: 31), in: bar.top)
    }

    @objc func select(_ item: NSMenuItem) {
        let i = item.tag
        if Mode.allCases.indices.contains(i) {
            change(Mode.allCases[i], on: display)
        } else if i >= 100, NSScreen.screens.indices.contains(i - 100) {
            crop = nil
            change(mode == .practice ? .local : mode, on: NSScreen.screens[i - 100])
            bar.place(on: display)
        } else if i == 10 {
            if mode == .practice { change(.local, on: display) }
            selectArea()
        } else if i == 11 || i == 12 || i == 15 {
            guide = i == 15
            smart = i == 12
            updateTitle()
            if guide {
                bar.message(localized("Preview the first target without taking action", "ชี้เป้าหมายขั้นแรกให้ดูเท่านั้น"))
            } else {
                bar.message(
                    smart
                        ? localized(
                            "Click only when there is one matching tab", "แตะอัตโนมัติเมื่อชื่อแท็บตรงและพบเพียงจุดเดียว")
                        : localized("Confirm each step", "ยืนยันทุกขั้น"))
            }
        } else if i == 13 {
            bar.place(on: display)
        } else if i == 16 {
            showPermissions()
        } else if i == 14 {
            bar.message(
                localized(
                    "Local commands   ·   Drag the six dots to move the bar",
                    "คำสั่งบนเครื่อง   ·   ลากที่จุดหกจุดเพื่อย้ายแถบ"),
                detail:
                    localized(
                        "Click Settings then click Appearance\nDouble click Title · Type Hello · Press enter\nDrag A to B · Point at Save · Scroll down\nEsc to stop · Esc twice to close · Move the mouse to take over",
                        "คลิก Settings แล้วคลิก Appearance\nดับเบิลคลิก Title · พิมพ์ สวัสดี · กด enter\nลาก A ไป B · ชี้ Save · เลื่อนลง\nEsc หยุด · Esc สองครั้งออก · ขยับเมาส์เพื่อรับช่วง"
                    )
            )
        }
    }

    func selectArea() {
        let window = FloatPanel(display.frame)
        let view = Crop(frame: CGRect(origin: .zero, size: display.frame.size))
        view.finish = { [weak self] box in
            guard let self else { return }
            self.cancel()
            if box.width >= 50 && box.height >= 50 {
                self.crop = CGRect(
                    x: self.display.bounds.minX + box.minX,
                    y: self.display.bounds.minY + self.display.frame.height - box.maxY,
                    width: box.width, height: box.height)
                self.updateTitle()
                self.bar.message(
                    localized(
                        "Region selected   ·   \(Int(box.width)) × \(Int(box.height))",
                        "เลือกพื้นที่แล้ว   ·   \(Int(box.width)) × \(Int(box.height))"), color: .systemGreen)
            } else {
                self.bar.message(localized("Region too small", "พื้นที่เล็กเกินไป"), color: .systemOrange)
            }
            self.bar.makeKeyAndOrderFront(nil)
        }
        bar.orderOut(nil)
        window.contentView = view
        window.level = .screenSaver
        window.makeKeyAndOrderFront(nil)
        overlay = window
    }

    func aim(_ step: Step, area: CGRect) {
        overlay?.orderOut(nil)
        guard let p = step.position(in: area) else { return }
        let pointer = FloatPanel(display.frame)
        pointer.level = .statusBar
        pointer.ignoresMouseEvents = true
        pointer.hasShadow = false
        let mark = Ink(frame: CGRect(origin: .zero, size: display.frame.size))
        func convert(_ p: CGPoint) -> CGPoint {
            CGPoint(x: p.x - display.bounds.minX, y: display.bounds.maxY - p.y)
        }
        mark.start = convert(p)
        mark.end = step.action == .drag ? step.position(in: area, end: true).map(convert) : nil
        pointer.contentView = mark
        if bar.isVisible { pointer.orderFrontRegardless() }
        overlay = pointer
        let safe = display.visibleFrame
        let global = CGPoint(
            x: p.x + display.frame.minX - display.bounds.minX, y: display.frame.maxY - (p.y - display.bounds.minY))
        if bar.frame.insetBy(dx: -20, dy: -100).contains(global) {
            bar.setFrameTopLeftPoint(
                CGPoint(x: safe.midX - bar.width / 2, y: global.y > safe.midY ? safe.minY + 300 : safe.maxY - 16))
        }
    }

    func fail(_ error: Error) {
        cancel()
        bar.message(
            localized("Paused for review", "หยุดเพื่อตรวจสอบ"), color: .systemOrange,
            detail: error.localizedDescription)
    }
}
