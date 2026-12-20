import AppKit

@main enum Entry {
    @MainActor private static var controller: Controller?

    @MainActor private static func show(_ draft: String) {
        let thai = ControlLanguage.preference()
        if let current = controller {
            // Do not interrupt a task or replace a visible panel while the user is typing.
            if ControlLanguage.thai == thai || current.bar.isVisible || current.permissions != nil
                || current.work != nil || current.speech != nil || current.pending != nil
            {
                current.show(draft)
                return
            }
            current.exitPanel()
        }
        ControlLanguage.thai = thai
        controller = Controller()
        controller?.show(draft)
    }

    @MainActor static func main() {
        let application = NSApplication.shared
        application.setActivationPolicy(.accessory)
        DispatchQueue.global().async {
            while let line = readLine() {
                if let item = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: String],
                    let draft = item["draft"]
                {
                    DispatchQueue.main.async { show(draft) }
                }
            }
            DispatchQueue.main.async {
                controller?.exitPanel()
                application.terminate(nil)
            }
        }
        application.run()
    }
}
