import AppKit

@main
struct Updater {
    static func report(_ state: String) {
        FileHandle.standardOutput.write(Data((state + "\n").utf8))
    }

    @MainActor
    static func launch(_ app: URL) async throws {
        let config = NSWorkspace.OpenConfiguration()
        config.arguments = ["--waja-updated"]
        config.createsNewApplicationInstance = true
        let running = try await NSWorkspace.shared.openApplication(at: app, configuration: config)
        // Catch immediate launch failures before discarding the old bundle.
        let monitor = ExitMonitor(running.processIdentifier)
        guard !running.isTerminated, !monitor.exited(within: 2),
              NSRunningApplication(processIdentifier: running.processIdentifier) != nil else {
            throw UpdateError.failed
        }
    }

    @MainActor
    static func main() async {
        let args = CommandLine.arguments
        guard args.count == 5, let pid = Int32(args[1]),
              let parent = NSRunningApplication(processIdentifier: pid),
              let executable = parent.executableURL?.resolvingSymlinksInPath(),
              let package = try? Package(current: args[2], tag: args[3], digest: args[4]) else { return }
        let monitor = ExitMonitor(pid)
        let contents = executable.deletingLastPathComponent().deletingLastPathComponent()
        let target = contents.deletingLastPathComponent()
        guard target.pathExtension == "app",
              executable.path == contents.appendingPathComponent("MacOS/Waja").path,
              URL(fileURLWithPath: args[0]).resolvingSymlinksInPath().path ==
                contents.appendingPathComponent("Helpers/waja-update").path else { return }

        let files = FileManager.default
        let folder = target.deletingLastPathComponent()
        let work = folder.appendingPathComponent(".waja-update-\(UUID().uuidString)")
        do {
            guard files.isWritableFile(atPath: target.path) else { throw UpdateError.readOnly }
            try files.createDirectory(at: work, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        } catch {
            report("readonly")
            return
        }
        defer { try? files.removeItem(at: work) }
        let image = work.appendingPathComponent("update.dmg")
        let staged = work.appendingPathComponent("Waja.app")
        do {
            try package.download(to: image)
            guard !monitor.exited(within: 0) else { return }
            report("verifying")
            try package.prepare(image: image, target: target, staged: staged)
        } catch {
            return // EOF before ready tells the still-running app to offer a retry.
        }
        guard !monitor.exited(within: 0) else { return }
        report("ready")
        guard readLine() == "install", monitor.exited(within: 30) else { return }
        do {
            try await package.install(target: target, staged: staged, launch: launch)
        } catch {
            if (try? package.checkBundle(target, version: package.current)) != nil {
                try? await launch(target)
            }
            let alert = NSAlert()
            alert.messageText = "Waja — Update failed / อัปเดตไม่สำเร็จ"
            alert.informativeText = "Please try again later. กรุณาลองอีกครั้งภายหลัง"
            alert.runModal()
        }
    }
}
