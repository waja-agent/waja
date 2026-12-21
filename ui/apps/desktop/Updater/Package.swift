import CryptoKit
import Foundation

enum UpdateError: Error {
    case invalid, readOnly, failed
}

struct Package {
    let current: String
    let tag: String
    let version: String
    let digest: String

    init(current: String, tag: String, digest: String) throws {
        let version = tag.hasPrefix("v") ? String(tag.dropFirst()) : tag
        func numbers(_ value: String) throws -> [UInt64] {
            let fields = value.split(separator: ".", omittingEmptySubsequences: false)
            let result = fields.compactMap { UInt64($0) }
            guard result.count == 3, result.map(String.init).joined(separator: ".") == value else {
                throw UpdateError.invalid
            }
            return result
        }
        guard try numbers(current).lexicographicallyPrecedes(numbers(version)),
              digest.count == 64, digest.allSatisfy(\.isHexDigit) else { throw UpdateError.invalid }
        self.current = current
        self.version = version
        self.tag = tag
        self.digest = digest
    }

    // No shell, inherited credentials, curl configuration or release-provided URLs.
    @discardableResult
    private func run(_ name: String, _ args: [String], details: Bool = false) throws -> String {
        let job = Process()
        job.executableURL = URL(fileURLWithPath: "/usr/bin/" + name)
        job.arguments = args
        job.environment = ["PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C"]
        job.standardInput = FileHandle.nullDevice
        job.standardOutput = FileHandle.nullDevice
        let pipe = Pipe()
        job.standardError = details ? pipe : FileHandle.nullDevice
        try job.run()
        let data = details ? pipe.fileHandleForReading.readDataToEndOfFile() : Data()
        job.waitUntilExit()
        guard job.terminationStatus == 0 else { throw UpdateError.failed }
        return String(decoding: data, as: UTF8.self)
    }

    func download(to image: URL) throws {
        let url = "https://github.com/waja-agent/waja/releases/download/\(tag)/Waja-v\(version)-macos-arm64.dmg"
        try run("curl", ["-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https",
                         "--connect-timeout", "10", "--max-time", "900", "--max-filesize", "536870912",
                         "-A", "waja/\(current)", "-o", image.path, url])
    }

    func checkBundle(_ app: URL, version expected: String) throws {
        let info = try Data(contentsOf: app.appendingPathComponent("Contents/Info.plist"))
        let plist = try PropertyListSerialization.propertyList(from: info, format: nil) as? [String: Any]
        guard try app.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink == false,
              plist?["CFBundleIdentifier"] as? String == "app.waja.mac",
              plist?["CFBundleExecutable"] as? String == "Waja",
              plist?["CFBundleShortVersionString"] as? String == expected,
              plist?["CFBundleVersion"] as? String == expected else { throw UpdateError.invalid }
    }

    func prepare(image: URL, target: URL, staged: URL) throws {
        let data = try Data(contentsOf: image, options: .mappedIfSafe)
        let actual = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        guard actual == digest else { throw UpdateError.invalid }
        try checkBundle(target, version: current)
        let mount = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try run("hdiutil", ["attach", "-readonly", "-nobrowse", "-noautoopen",
                             "-mountpoint", mount.path, image.path])
        // Keep the mount outside the work directory even if macOS refuses to detach it.
        defer { _ = try? run("hdiutil", ["detach", mount.path]) }
        let source = mount.appendingPathComponent("Waja.app")
        try checkBundle(source, version: version)
        try run("ditto", [source.path, staged.path])
        try checkBundle(staged, version: version)

        // Ad-hoc builds rely on GitHub's asset digest. Never downgrade a team-signed install.
        let signature = try run("codesign", ["-dv", target.path], details: true)
        var args = ["--verify", "--deep", "--strict"]
        if !signature.contains("Signature=adhoc") {
            guard let line = signature.split(separator: "\n").first(where: { $0.hasPrefix("TeamIdentifier=") })
            else { throw UpdateError.invalid }
            let team = line.dropFirst("TeamIdentifier=".count)
            guard team.count == 10, team.allSatisfy({ $0.isLetter || $0.isNumber }) else {
                throw UpdateError.invalid
            }
            args += ["-R", "anchor apple generic and certificate leaf[subject.OU] = \"\(team)\""]
        }
        try run("codesign", args + [staged.path])
    }

    /// Keep the old bundle beside the target until Launch Services starts the new app.
    func install(target: URL, staged: URL, launch: (URL) async throws -> Void) async throws {
        let files = FileManager.default
        let backup = target.deletingLastPathComponent().appendingPathComponent(".Waja-\(UUID()).backup")
        try checkBundle(target, version: current)
        try checkBundle(staged, version: version)
        do {
            _ = try files.replaceItemAt(target, withItemAt: staged, backupItemName: backup.lastPathComponent,
                                        options: [.usingNewMetadataOnly, .withoutDeletingBackupItem])
            try await launch(target)
            try? files.removeItem(at: backup)
        } catch {
            if files.fileExists(atPath: backup.path) {
                if files.fileExists(atPath: target.path) {
                    _ = try files.replaceItemAt(target, withItemAt: backup, options: .usingNewMetadataOnly)
                } else {
                    try files.moveItem(at: backup, to: target)
                }
            }
            throw error
        }
    }
}
