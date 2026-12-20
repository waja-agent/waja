import AppKit

@main enum Entry {
    @MainActor static func main() {
        let application = NSApplication.shared
        application.setActivationPolicy(.accessory)
        let controller = Controller()
        DispatchQueue.global().async {
            while let line = readLine() {
                if let item = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: String],
                    let draft = item["draft"]
                {
                    DispatchQueue.main.async { controller.show(draft) }
                }
            }
            DispatchQueue.main.async {
                controller.exitPanel()
                application.terminate(nil)
            }
        }
        application.run()
    }
}
