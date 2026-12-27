import AppKit
import Darwin
@testable import ViewerMarkdown

/// Milliseconds that only go forward.
func milliseconds() -> Double { Double(DispatchTime.now().uptimeNanoseconds) / 1e6 }

func percentile(_ values: [Double], _ share: Double) -> Double {
    let sorted = values.sorted()
    return sorted.isEmpty ? 0 : sorted[min(sorted.count - 1, Int((Double(sorted.count - 1) * share).rounded()))]
}

/// Calls back right before Core Animation commits, so that a gap of one frame
/// is seen. What is measured after things have settled misses it.
@MainActor
final class CommitObserver {
    private var observer: CFRunLoopObserver?

    init(_ body: @escaping @MainActor () -> Void) {
        let activities = CFRunLoopActivity.beforeWaiting.rawValue | CFRunLoopActivity.exit.rawValue
        // Core Animation's own observer runs at 2,000,000.
        observer = CFRunLoopObserverCreateWithHandler(nil, activities, true, 1_999_000) { _, _ in
            MainActor.assumeIsolated(body)
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
    }

    func stop() {
        if let observer { CFRunLoopObserverInvalidate(observer) }
        observer = nil
    }
}

/// How long parts were visible without being painted.
struct Blanks {
    private(set) var longest = 0.0
    private(set) var total = 0.0
    private(set) var mostSeen = 0
    private var since: Double?

    mutating func sample(_ coverage: (seen: Int, blank: Int)) {
        let now = milliseconds()
        mostSeen = max(mostSeen, coverage.seen)
        if coverage.blank > 0 {
            if since == nil { since = now }
            longest = max(longest, now - since!)
        } else if let start = since {
            longest = max(longest, now - start)
            total += now - start
            since = nil
        }
    }
}

// MARK: - Wheel events

/// Events made in this process and handed to its own window. A CGEvent that is
/// never posted reaches nobody else and moves no pointer.
@MainActor
enum Wheel {
    private static let setLocation: (@convention(c) (CGEvent, CGPoint) -> Void)? = {
        guard let symbol = dlsym(dlopen(nil, RTLD_NOW), "CGEventSetWindowLocation") else { return nil }
        return unsafeBitCast(symbol, to: (@convention(c) (CGEvent, CGPoint) -> Void).self)
    }()

    /// As from a mouse: without phases, so that each event is looked at anew.
    static func turn(_ window: NSWindow, at point: NSPoint, down: Double, right: Double = 0) {
        guard let event = CGEvent(
            scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: Int32(-down), wheel2: Int32(-right), wheel3: 0
        ) else { return }
        event.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
        // The window's number, which the window server fills in for a real one.
        event.setIntegerValueField(CGEventField(rawValue: 51)!, value: Int64(window.windowNumber))
        setLocation?(event, CGPoint(x: point.x, y: window.frame.height - point.y))
        if let event = NSEvent(cgEvent: event) { window.sendEvent(event) }
    }
}

// MARK: - Memory

@_silgen_name("responsibility_get_pid_responsible_for_pid")
private func responsiblePID(_ pid: pid_t) -> pid_t

enum Memory {
    static func megabytes(of pid: pid_t) -> Double {
        var info = rusage_info_v4()
        let result = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) }
        }
        return result == 0 ? Double(info.ri_phys_footprint) / 1_048_576 : 0
    }

    private static let started = Date.now.timeIntervalSince1970

    /// All WebKit processes that work for this one: the pages', also of pages
    /// that are gone, and the shared ones for graphics and network.
    static func webKit() -> (total: Double, pages: Int, largest: Double) {
        let boss = responsiblePID(getpid())
        var pids = [pid_t](repeating: 0, count: 8_192)
        let count = Int(proc_listallpids(&pids, Int32(pids.count * MemoryLayout<pid_t>.size)))
        var path = [CChar](repeating: 0, count: 4_096)
        var pages: [Double] = []
        var rest = 0.0
        for pid in pids.prefix(max(0, count)) where pid > 0 {
            guard proc_pidpath(pid, &path, UInt32(path.count)) > 0 else { continue }
            let name = String(decoding: path.prefix { $0 != 0 }.map(UInt8.init(bitPattern:)), as: UTF8.self)
            guard name.contains("com.apple.WebKit"), responsiblePID(pid) == boss else { continue }
            var info = proc_bsdinfo()
            let size = Int32(MemoryLayout<proc_bsdinfo>.size)
            guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size,
                  Double(info.pbi_start_tvsec) >= started - 5
            else { continue }
            if name.contains("WebContent") { pages.append(megabytes(of: pid)) } else { rest += megabytes(of: pid) }
        }
        return (pages.reduce(0, +) + rest, pages.count, pages.max() ?? 0)
    }

    static func report() -> String {
        let webKit = webKit()
        return "\(Int(webKit.total + megabytes(of: getpid()))) MB in all, \(webKit.pages) page processes, the largest \(Int(webKit.largest)) MB"
    }
}
