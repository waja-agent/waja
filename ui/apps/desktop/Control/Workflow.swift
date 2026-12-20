import AppKit

extension Controller {
    func run(_ operation: @escaping @MainActor () async throws -> Void) {
        initialPointer = NSEvent.mouseLocation
        let id = revision
        work = Task {
            do {
                try Task.checkCancellation()
                try await operation()
            } catch {
                if id == revision && !Task.isCancelled { fail(error) }
            }
        }
    }

    func advance(reviewed: Frame? = nil) {
        paused = false
        bar.running(true)
        let stepNumber = history.count
        if !mode.cloud && stepNumber >= steps.count {
            finish(history.last ?? "")
            return
        }
        guard stepNumber < 12 else {
            fail(Blocked("ครบ 12 ขั้นแล้ว ตรวจผลก่อนเริ่มคำสั่งใหม่"))
            return
        }
        bar.message("กำลังดูหน้าจอ   ·   ขั้นที่ \(stepNumber+1)   ·   \(mode.rawValue)")
        run { [self] in
            try await Task.sleep(nanoseconds: 250_000_000)
            var labels: [Target] = []
            var corrected = false
            let command = steps.indices.contains(stepNumber) ? steps[stepNumber] : ""
            let frame: Frame?
            let step: Step
            if let practice {
                frame = nil
                step = try Local.plan(steps[stepNumber], targets: practice.targets)
            } else {
                let observed: Frame
                if let reviewed {
                    observed = reviewed
                } else {
                    observed = try await capture(display, selected)
                }
                try Task.checkCancellation()
                if let destination,
                    destination.isTerminated || destination.processIdentifier != observed.pid
                        || observed.windowID == nil
                {
                    throw Blocked("เลือกแอปเป้าหมายอีกครั้ง และตรวจว่าหน้าต่างอยู่ในพื้นที่ที่เลือก")
                }
                frame = observed
                if mode.cloud {
                    guard let sharedSource else {
                        work = nil
                        reviewSharing(observed)
                        return
                    }
                    guard sharedSource.sameSource(as: observed),
                        NSWorkspace.shared.frontmostApplication?.processIdentifier == observed.pid
                    else { throw Blocked("หน้าต่างเปลี่ยนแล้ว หยุดแชร์ภาพ กรุณาเลือกเป้าหมายใหม่") }
                    let jpeg = try observed.jpeg()
                    let pair: (Step, Step?)
                    if mode == .dual {
                        bar.message("กำลังวางแผนและตรวจซ้ำ   ·   ขั้นที่ \(stepNumber+1)")
                        let instruction = task
                        let prior = history
                        async let primary = Worker.plan(
                            task: instruction, history: prior, jpeg: jpeg, verify: false)
                        async let second = Worker.plan(task: instruction, history: prior, jpeg: jpeg, verify: true)
                        let (a, b) = try await (primary, second)
                        pair = (a, b)
                    } else {
                        pair = (
                            try await Worker.plan(task: task, history: history, jpeg: jpeg, verify: false), nil
                        )
                    }
                    try Task.checkCancellation()
                    if [.click, .double, .drag, .point].contains(pair.0.action), !command.isEmpty {
                        labels = (try? await observed.ocr()) ?? []
                    }
                    (step, corrected) = try Local.reconcile(pair.0, pair.1, command: command, targets: labels)
                } else if let simple = try? Local.plan(command, targets: []) {
                    step = simple
                } else {
                    labels = try await observed.ocr()
                    try Task.checkCancellation()
                    if (try? Local.plan(command, targets: labels)) == nil {
                        bar.message("กำลังอ่านตัวอักษรละเอียด   ·   ขั้นที่ \(stepNumber+1)")
                        labels = try await observed.ocr(accurate: true)
                    }
                    step = try Local.plan(command, targets: labels)
                }
            }
            try Task.checkCancellation()
            var auto = smart && practice != nil && step.action == .click
            if smart, !corrected, step.action == .click, frame != nil, steps.indices.contains(stepNumber) {
                try Task.checkCancellation()
                auto = Local.navigation(steps[stepNumber], step: step, targets: labels)
            }
            work = nil
            if step.action == .done {
                finish(step.label)
                return
            }
            if step.action == .stop {
                fail(Blocked(step.label))
                return
            }
            let area = practice?.area ?? selected
            aim(step, area: area)
            if guide {
                bar.message("ชี้เท่านั้น   ·   ยังไม่ได้ลงมือ", detail: step.description)
                run { [self] in
                    try await Task.sleep(nanoseconds: 4_000_000_000)
                    cancel()
                }
                return
            }
            if step.action == .point || auto {
                execute(step, frame: frame)
                return
            }
            let app =
                frame.flatMap { NSRunningApplication(processIdentifier: $0.pid)?.localizedName } ?? mode.rawValue
            let owner = corrected ? "พิกัดต่างกัน ใช้ OCR   ·   " : (mode == .dual ? "ตรวจตรงกัน   ·   " : "")
            ask(
                "\(owner)ขั้นที่ \(stepNumber+1)   ·   \(app)", detail: step.description,
                button: "ยืนยัน  ·  \(step.action.title)"
            ) { [weak self] in
                self?.execute(step, frame: frame)
            }
        }
    }

    func execute(_ step: Step, frame: Frame?) {
        bar.message("กำลังทำ   ·   \(step.description)")
        bar.resignKey()
        run { [self] in
            try await Task.sleep(nanoseconds: step.action == .point ? 1_900_000_000 : 520_000_000)
            if guide { throw Blocked("กำลังใช้โหมดชี้เท่านั้น") }
            if step.action != .point {
                if let practice {
                    try practice.perform(step)
                } else if let frame {
                    // Always keep our panel out of the actual click or drag path.
                    let path = [step.position(in: selected), step.position(in: selected, end: true)].compactMap {
                        $0
                    }
                    if let a = path.first, let b = path.last {
                        let box = CGRect(
                            x: min(a.x, b.x), y: min(a.y, b.y), width: abs(a.x - b.x) + 1,
                            height: abs(a.y - b.y) + 1)
                        if bar.frame.intersects(display.cocoa(box)) {
                            throw Blocked("แถบควบคุมบังเป้าหมาย ลากแถบออกแล้วลองใหม่")
                        }
                    }
                    guard Input.permission() else {
                        throw Blocked("อนุญาต Waja ในการตั้งค่าระบบ › ความเป็นส่วนตัวและความปลอดภัย › การช่วยการเข้าถึง")
                    }
                    let current = try await capture(display, selected)
                    try Task.checkCancellation()
                    guard frame.unchanged(current, step) else {
                        throw Blocked("หน้าจอหรือแอปเปลี่ยนแล้ว ตรวจใหม่ก่อนทำต่อ")
                    }
                    try await Input.perform(step, region: selected, pid: frame.pid)
                } else {
                    throw Blocked("ไม่มีภาพอ้างอิง")
                }
            }
            try Task.checkCancellation()
            history.append(step.description)
            overlay?.orderOut(nil)
            overlay = nil
            try await Task.sleep(nanoseconds: 380_000_000)
            advance()
        }
    }

    func finish(_ summary: String) {
        cancel()
        bar.message("เสร็จแล้ว   ·   \(history.count) ขั้น", color: .systemGreen, detail: summary)
    }
}
