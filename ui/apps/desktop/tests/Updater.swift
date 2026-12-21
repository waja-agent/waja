// Offline exercise of the production verifier and replacement, with a simulated launch.
import Foundation

@main
struct UpdaterTests {
    static func main() async throws {
        // A parent can exit before the helper starts waiting for it.
        let parent = Process()
        let input = Pipe()
        parent.executableURL = URL(fileURLWithPath: "/bin/cat")
        parent.standardInput = input
        try parent.run()
        let monitor = ExitMonitor(parent.processIdentifier)
        precondition(!monitor.exited(within: 0))
        try input.fileHandleForWriting.close()
        parent.waitUntilExit()
        precondition(monitor.exited(within: 5))

        let args = CommandLine.arguments
        let folder = URL(fileURLWithPath: args[1])
        let target = folder.appendingPathComponent("Waja.app")
        let staged = folder.appendingPathComponent("Staged.app")
        let image = URL(fileURLWithPath: args[2])
        let digest = args[3]
        let package = try Package(current: "0.2.0", tag: "v0.2.1", digest: digest)
        for tag in ["v0.2.0", "0.1.9", "v0.2.1/bad", "v0.2.2-beta"] {
            precondition((try? Package(current: "0.2.0", tag: tag, digest: digest)) == nil)
        }
        let wrong = try Package(current: "0.2.0", tag: "v0.2.1", digest: String(repeating: "0", count: 64))
        do {
            try wrong.prepare(image: image, target: target, staged: staged)
            fatalError("wrong digest accepted")
        } catch UpdateError.invalid {}
        try package.prepare(image: image, target: target, staged: staged)
        do {
            try await package.install(target: target, staged: staged) { app in
                try package.checkBundle(app, version: "0.2.1")
                throw UpdateError.failed
            }
            fatalError("failed launch accepted")
        } catch UpdateError.failed {}
        try package.checkBundle(target, version: "0.2.0")
        try package.prepare(image: image, target: target, staged: staged)
        try await package.install(target: target, staged: staged) { app in
            try package.checkBundle(app, version: "0.2.1")
        }
        try package.checkBundle(target, version: "0.2.1")
        let files = try FileManager.default.contentsOfDirectory(atPath: folder.path)
        precondition(!files.contains(where: { $0.hasSuffix(".backup") }))
    }
}
