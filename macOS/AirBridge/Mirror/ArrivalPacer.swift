import Foundation

/// Smooth playback without source timestamps: frames are shown one refresh apart even when Wi-Fi delivers them in
/// bursts, at most about one frame later than they arrive; a growing backlog (the stream sped up, a long stall)
/// starts over at the newest frame. Times in seconds on one clock. Pure, tested.
nonisolated struct ArrivalPacer: Sendable {
    /// One frame at 60 fps, and the playout delay (about one frame).
    var interval: Double = 1.0 / 60
    var delay: Double = 1.0 / 60
    private var last: Double = -.infinity

    init(interval: Double = 1.0 / 60, delay: Double = 1.0 / 60) {
        self.interval = interval
        self.delay = delay
    }

    /// When to show a frame that arrived at `arrival`.
    mutating func showAt(arrival: Double) -> Double {
        var t = max(arrival + delay * 0.25, last + interval * 0.9)
        if t - arrival > delay + 2 * interval { t = arrival + delay * 0.25 } // backlog: catch up
        last = t
        return t
    }
}
