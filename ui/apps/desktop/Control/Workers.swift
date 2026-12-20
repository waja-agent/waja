import AppKit

// Only bundled binaries, no shell. Keep pictures and transcripts off argv and disk.
private let helpers = Bundle.main.bundleURL.resolvingSymlinksInPath().deletingLastPathComponent()

final class Worker: @unchecked Sendable {
    private let task = Process()
    private let input = Pipe()
    private let output = Pipe()
    private let lock = NSLock()
    private var cancelled = false

    init(_ name: String, _ args: [String]) {
        task.executableURL = helpers.appendingPathComponent(name)
        task.arguments = args
        task.standardInput = input
        task.standardOutput = output
        task.standardError = FileHandle.nullDevice
        task.currentDirectoryURL = URL(fileURLWithPath: "/")
    }

    func launch() throws {
        lock.lock()
        defer { lock.unlock() }
        if cancelled { throw CancellationError() }
        try task.run()
    }

    func stop() {
        lock.lock()
        defer { lock.unlock() }
        cancelled = true
        if task.isRunning { task.terminate() }
    }

    func write(_ data: Data) throws {
        try input.fileHandleForWriting.write(contentsOf: data)
    }

    func result(_ data: Data) async throws -> Step {
        try await withTaskCancellationHandler(
            operation: {
                try await withCheckedThrowingContinuation { continuation in
                    DispatchQueue.global(qos: .userInitiated).async { [self] in
                        do {
                            try launch()
                            DispatchQueue.global().asyncAfter(deadline: .now() + 55) { [weak self] in self?.stop()
                            }
                            try write(data)
                            try input.fileHandleForWriting.close()
                            let response = output.fileHandleForReading.readDataToEndOfFile()
                            task.waitUntilExit()
                            guard task.terminationStatus == 0 else {
                                throw Blocked(
                                    localized(
                                        "Check your connection and choose a vision model in Waja.",
                                        "วิเคราะห์ภาพไม่ได้ ตรวจโมเดลที่รองรับภาพและการเชื่อมต่อใน Waja"))
                            }
                            let step = try JSONDecoder().decode(Step.self, from: response).validated()
                            continuation.resume(returning: step)
                        } catch {
                            stop()
                            continuation.resume(throwing: error)
                        }
                    }
                }
            }, onCancel: { self.stop() })
    }

    static func plan(task: String, history: [String], jpeg: String, verify: Bool) async throws -> Step {
        let data =
            try JSONSerialization.data(withJSONObject: [
                "task": task, "history": history, "jpeg": jpeg, "verify": verify,
            ]) + Data([10])
        return try await Worker("waja", ["query", "steer"]).result(data)
    }

    static func listen(_ update: @escaping @MainActor ([String: Any]) -> Void) throws -> Worker {
        let root = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(
            "Library/Application Support/Waja")
        let settings =
            (try? JSONSerialization.jsonObject(with: Data(contentsOf: root.appendingPathComponent("voice.json"))))
            as? [String: Any]
        let model = settings?["model"] as? String == "zipformer" ? "zipformer" : "lomasub"
        let dir = root.appendingPathComponent("Models/\(model)").path
        guard FileManager.default.fileExists(atPath: dir) else {
            throw Blocked(localized("Install a voice model in Waja first.", "ติดตั้งโมเดลเสียงใน Waja ก่อน"))
        }
        let data =
            try JSONSerialization.data(withJSONObject: [
                "listen": true, "dir": dir, "model": model,
                "pause": settings?["pause"] as? Int ?? 1000,
            ]) + Data("\ntap\n".utf8)
        let worker = Worker("waja-speech", [])
        try worker.launch()
        try worker.write(data)
        DispatchQueue.global().async {
            var buffer = Data()
            let stream = worker.output.fileHandleForReading
            while true {
                let bytes = stream.availableData
                if bytes.isEmpty { break }
                buffer.append(bytes)
                while let newline = buffer.firstIndex(of: 10) {
                    let line = buffer.prefix(upTo: newline)
                    buffer.removeSubrange(...newline)
                    if let item = try? JSONSerialization.jsonObject(with: line) as? [String: Any] {
                        DispatchQueue.main.async { update(item) }
                    }
                }
            }
            worker.task.waitUntilExit()
            DispatchQueue.main.async { update(["error": "ended"]) }
        }
        return worker
    }
}
