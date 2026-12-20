import AVFoundation
import AppKit

struct ControlAccess: Equatable {
    let screen: Bool
    let accessibility: Bool
    let microphone: AVAuthorizationStatus

    static func current() -> Self {
        Self(
            screen: CGPreflightScreenCaptureAccess(), accessibility: AXIsProcessTrusted(),
            microphone: AVCaptureDevice.authorizationStatus(for: .audio))
    }

    var ready: Bool { screen && accessibility }

    func allows(_ mode: Mode, pointing: Bool) -> Bool {
        mode == .practice || (screen && (pointing || accessibility))
    }
}

enum AccessKind: Int, CaseIterable {
    case screen, accessibility, microphone

    var settings: String {
        switch self {
        case .screen: "Privacy_ScreenCapture"
        case .accessibility: "Privacy_Accessibility"
        case .microphone: "Privacy_Microphone"
        }
    }

    var title: String {
        switch self {
        case .screen: localized("Screen Recording", "การบันทึกหน้าจอ")
        case .accessibility: localized("Accessibility", "การช่วยการเข้าถึง")
        case .microphone: localized("Microphone", "ไมโครโฟน")
        }
    }

    var systemLabel: String {
        switch self {
        case .screen: "Screen Recording"
        case .accessibility: "Accessibility"
        case .microphone: "Microphone"
        }
    }

    var detail: String {
        switch self {
        case .screen:
            localized(
                "Find buttons and text on screen or in a selected area.", "อ่านหน้าจอหรือพื้นที่ที่เลือก เพื่อหาปุ่มและข้อความ")
        case .accessibility:
            localized("Click, drag, type and take over with the mouse.", "คลิก ลาก พิมพ์ และรับช่วงด้วยเมาส์ในแอปอื่น")
        case .microphone:
            localized(
                "Start after speaking. Skip this if you only type.", "พูดจบแล้วเริ่มงานอัตโนมัติ ถ้าพิมพ์อย่างเดียวไม่ต้องเปิด")
        }
    }

    var icon: String {
        switch self {
        case .screen: "display"
        case .accessibility: "cursorarrow.click.2"
        case .microphone: "mic"
        }
    }

    func granted(_ access: ControlAccess) -> Bool {
        switch self {
        case .screen: access.screen
        case .accessibility: access.accessibility
        case .microphone: access.microphone == .authorized
        }
    }
}

// Check status without prompting. Each system request is initiated by its own button.
@MainActor
final class PermissionPanel: NSPanel {
    weak var owner: Controller?
    private var timer: Timer?
    private var requested = Set<AccessKind>()
    private var rows: [AccessKind: NSButton] = [:]
    private let card = Card(CGRect(x: 0, y: 0, width: 574, height: 472), radius: 0)
    private var hint: NSTextField!
    private var proceed: NSButton!
    private var previous: ControlAccess?

    init(_ owner: Controller) {
        self.owner = owner
        super.init(
            contentRect: card.bounds, styleMask: [.titled, .closable, .nonactivatingPanel],
            backing: .buffered, defer: false)
        title = "Waja Control"
        appearance = NSAppearance(named: .aqua)
        hidesOnDeactivate = false
        isReleasedWhenClosed = false
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        contentView = card
        let heading = card.label(
            localized("Screen control permissions", "ตั้งค่าสิทธิ์ควบคุมหน้าจอ"),
            CGRect(x: 26, y: 20, width: 420, height: 34), 22)
        heading.font = .systemFont(ofSize: 22, weight: .semibold)
        card.label(
            localized(
                "Allow the first two permissions to control other apps or try Practice now.",
                "เปิดสองสิทธิ์แรกเพื่อควบคุมแอปอื่น หรือทดลองในสนามฝึกได้ทันที"), CGRect(x: 26, y: 58, width: 530, height: 24),
            13,
            muted)
        let refresh = card.button(
            localized("Check again", "ตรวจอีกครั้ง"), CGRect(x: 435, y: 22, width: 112, height: 30), self,
            #selector(refreshNow), color: blue,
            fill: blue.withAlphaComponent(0.07))
        refresh.keyEquivalent = "r"
        refresh.keyEquivalentModifierMask = .command
        for kind in AccessKind.allCases {
            let y = CGFloat(97 + kind.rawValue * 78)
            let box = Card(
                CGRect(x: 24, y: y, width: 526, height: 72), color: ink.withAlphaComponent(0.022), radius: 12)
            card.addSubview(box)
            let icon = NSImageView(frame: CGRect(x: 16, y: 23, width: 26, height: 26))
            icon.image = NSImage(systemSymbolName: kind.icon, accessibilityDescription: nil)
            icon.symbolConfiguration = .init(pointSize: 19, weight: .medium)
            icon.contentTintColor = blue
            box.addSubview(icon)
            let title = box.label(kind.title, CGRect(x: 55, y: 11, width: 162, height: 25), 15)
            title.font = .systemFont(ofSize: 15, weight: .semibold)
            let badge = kind == .microphone ? localized("Optional", "ไม่บังคับ") : localized("Required", "จำเป็น")
            box.label(
                localized(badge, kind.systemLabel + "  ·  " + badge),
                CGRect(x: ceil(title.intrinsicContentSize.width) + 64, y: 14, width: 225, height: 21), 12,
                muted)
            box.label(kind.detail, CGRect(x: 55, y: 38, width: 348, height: 25), 12, muted)
            let button = box.button(
                "", CGRect(x: 406, y: 19, width: 106, height: 34), self, #selector(request(_:)))
            button.tag = kind.rawValue
            rows[kind] = button
        }
        hint = card.label("", CGRect(x: 26, y: 341, width: 525, height: 24), 13)
        card.label(
            localized(
                "If the status does not change, quit Waja and open it again.",
                "หากเปิดสิทธิ์แล้วสถานะยังไม่เปลี่ยน ให้ปิด Waja แล้วเปิดอีกครั้ง"), CGRect(x: 26, y: 365, width: 527, height: 23),
            12,
            muted)
        card.button(
            localized("Try Practice", "ลองสนามฝึก"), CGRect(x: 24, y: 408, width: 130, height: 38), self,
            #selector(practice), color: ink,
            fill: ink.withAlphaComponent(0.055))
        proceed = card.button(
            "", CGRect(x: 372, y: 408, width: 178, height: 38), self, #selector(next), color: .white, fill: blue)
    }

    func present(on display: NSScreen) {
        let safe = display.visibleFrame
        if !isVisible { setFrameOrigin(CGPoint(x: safe.midX - frame.width / 2, y: safe.midY - frame.height / 2)) }
        refreshNow()
        makeKeyAndOrderFront(nil)
        orderFrontRegardless()
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 1.5, repeats: true) { [weak self] _ in
            Task { @MainActor in
                guard let self, self.isVisible, let owner = self.owner else { return }
                let state = owner.readAccess()
                if state != self.previous { self.render(state) }
            }
        }
    }

    func dismiss() {
        timer?.invalidate()
        timer = nil
        orderOut(nil)
    }

    override func cancelOperation(_ sender: Any?) { performClose(sender) }
    override func close() {
        dismiss()
        owner?.dismissPermissions()
    }

    @objc func refreshNow() {
        if let owner { render(owner.readAccess()) }
    }

    private func update(
        _ button: NSButton, _ title: String, color: NSColor, fill: NSColor, enabled: Bool, label: String? = nil
    ) {
        button.attributedTitle = NSAttributedString(
            string: title,
            attributes: [.foregroundColor: color, .font: NSFont.systemFont(ofSize: 13, weight: .semibold)])
        button.layer?.backgroundColor = fill.cgColor
        button.isEnabled = enabled
        button.setAccessibilityLabel(label ?? title)
        button.toolTip = label ?? title
    }

    func render(_ state: ControlAccess) {
        previous = state
        let green = NSColor(srgbRed: 0.02, green: 0.44, blue: 0.30, alpha: 1)
        for (kind, button) in rows {
            let allowed = kind.granted(state)
            let restricted = kind == .microphone && state.microphone == .restricted
            let settings = requested.contains(kind) || (kind == .microphone && state.microphone == .denied)
            let title =
                allowed
                ? localized("✓ Allowed", "✓ เปิดแล้ว")
                : restricted
                    ? localized("Restricted", "ถูกจำกัด")
                    : settings ? localized("Open Settings", "เปิดการตั้งค่า") : localized("Allow", "ขอสิทธิ์")
            let color = allowed ? green : restricted ? muted : blue
            update(
                button, title, color: color, fill: color.withAlphaComponent(0.09),
                enabled: !allowed && !restricted, label: kind.title + " · " + title)
        }
        hint.stringValue =
            state.ready
            ? localized(
                "Ready to control apps. Choose a region in the control bar.",
                "พร้อมควบคุมแอปแล้ว เลือกพื้นที่ก่อนเริ่มงานได้ที่แถบควบคุม")
            : localized(
                "Enable Waja or Waja Control in System Settings › Privacy & Security.",
                "ในการตั้งค่าระบบ › ความเป็นส่วนตัวและความปลอดภัย ให้เปิด Waja หรือ Waja Control")
        hint.textColor = state.ready ? green : ink
        update(
            proceed,
            state.screen && !state.accessibility
                ? localized("Point only", "ใช้โหมดชี้เท่านั้น") : localized("Open controls", "เปิดแถบควบคุม"),
            color: .white,
            fill: state.screen ? blue : muted.withAlphaComponent(0.45), enabled: state.screen)
    }

    @objc private func request(_ sender: NSButton) {
        guard let kind = AccessKind(rawValue: sender.tag), let state = owner?.readAccess() else { return }
        guard !kind.granted(state) else {
            render(state)
            return
        }
        if requested.contains(kind) || (kind == .microphone && state.microphone != .notDetermined) {
            let path = "x-apple.systempreferences:com.apple.preference.security?" + kind.settings
            guard let url = URL(string: path), NSWorkspace.shared.open(url) else {
                hint.stringValue =
                    localized(
                        "Open System Settings › Privacy & Security › ",
                        "เปิดการตั้งค่าระบบ › ความเป็นส่วนตัวและความปลอดภัย › ") + kind.title
                return
            }
            return
        }
        requested.insert(kind)
        switch kind {
        case .screen: _ = CGRequestScreenCaptureAccess()
        case .accessibility: _ = Input.permission()
        case .microphone:
            AVCaptureDevice.requestAccess(for: .audio) { [weak self] _ in
                DispatchQueue.main.async { self?.refreshNow() }
            }
        }
        refreshNow()
    }

    @objc private func practice() { owner?.finishPermissions(practice: true) }
    @objc private func next() { owner?.finishPermissions(practice: false) }
}
