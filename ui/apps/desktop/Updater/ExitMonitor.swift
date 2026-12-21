import Foundation

// A command-line helper has no AppKit event loop to refresh NSRunningApplication.isTerminated.
final class ExitMonitor {
    private let source: DispatchSourceProcess
    private let stopped = DispatchSemaphore(value: 0)

    init(_ pid: pid_t) {
        source = DispatchSource.makeProcessSource(identifier: pid, eventMask: .exit, queue: .global())
        source.setEventHandler { [stopped] in stopped.signal() }
        source.activate()
    }

    func exited(within seconds: Int) -> Bool {
        stopped.wait(timeout: .now() + .seconds(seconds)) == .success
    }

    deinit { source.cancel() }
}
