package com.shazan.airbridge.control.target

import kotlin.math.abs
import kotlin.math.hypot

/**
 * Scrolling as one real finger (docs/protocol.md §8.2): it goes down where the cursor is, follows the other device's
 * fingers, and lifts when they lift, at their speed, so every app scrolls, glides, swipes pages and pulls to refresh the way
 * it does for a hand. It never touches the screen without moving past the distance Android calls a tap.
 *
 * Pure: time, the screen and the touches themselves come from [Pad], so it can be tested.
 */
internal class ScrollFinger(private val pad: Pad) {

    interface Pad {
        val width: Int
        val height: Int
        val density: Float
        /** How far a finger moves before Android takes it for a scroll (px). */
        val slop: Float
        fun now(): Long
        /** One piece of a stroke: from (x0, y0) to (x1, y1) in [ms]. [first] puts the finger down, [last] lifts it.
         *  Calls [done] when it has been played (false = something cancelled the touch). Returns false if it can't be played. */
        fun touch(x0: Float, y0: Float, x1: Float, y1: Float, ms: Long, first: Boolean, last: Boolean, done: (Boolean) -> Unit): Boolean
        fun later(ms: Long, run: () -> Unit)
    }

    /** What the sender knows about the fingers; older senders and mouse wheels say nothing ([UNKNOWN], [NOTCH]). */
    enum class Phase { MOVE, END, GLIDE, UNKNOWN, NOTCH }

    val down: Boolean get() = state != State.UP

    private enum class State { UP, DOWN, LIFTING }
    private enum class Axis { X, Y, BOTH }

    private var state = State.UP
    private var axis = Axis.BOTH
    /** Pieces handed to Android and not played yet. One plays, one waits: Android joins them without a gap. */
    private var queued = 0
    private var touchId = 0
    private var x = 0f
    private var y = 0f
    private var pendX = 0f // where the finger still has to go
    private var pendY = 0f
    private var atX = 0f // the cursor
    private var atY = 0f
    private var ending = false
    private var fling = false
    private var regrab = false
    private var notch = false
    private var known = false // this scroll says when the fingers lift
    private var fedAt = 0L
    private var pieceAt = 0L
    private var watch = 0

    /** The fingers moved by ([dx], [dy]) px (finger movement, not content) with the cursor at ([cx], [cy]). */
    fun feed(dx: Float, dy: Float, cx: Float, cy: Float, phase: Phase) {
        when (phase) {
            Phase.GLIDE -> return // Android glides by itself after a lift
            Phase.END -> { if (state == State.DOWN) { flickIfMeant(); lift(fling = true) } else { pendX = 0f; pendY = 0f }; return }
            else -> {}
        }
        if (dx == 0f && dy == 0f) return
        atX = cx; atY = cy
        known = phase == Phase.MOVE
        notch = phase == Phase.NOTCH
        note(dx, dy)
        pendX += dx; pendY += dy
        fedAt = pad.now()
        watchIdle()
        when (state) {
            State.UP -> if (abs(pendX) + abs(pendY) >= START_PX) put()
            State.DOWN -> pump()
            State.LIFTING -> {} // starts again when it has lifted
        }
    }

    /** Something else happens now (a click, the cursor leaves): lift without gliding on. */
    fun stop() {
        pendX = 0f; pendY = 0f
        regrab = false
        if (state == State.DOWN) lift(fling = false)
    }

    /** The touch is gone (screen off, service stopped). */
    fun forget() { state = State.UP; queued = 0; touchId++; ending = false; regrab = false; pendX = 0f; pendY = 0f; watch++ }

    private fun lift(fling: Boolean) {
        ending = true
        this.fling = fling
        pump()
    }

    // ---------------------------------------------------------------- the finger

    private fun put() {
        downAt = pad.now(); peak = 0f; peakX = 0f; peakY = 0f; flick = false
        val ax = abs(pendX); val ay = abs(pendY)
        axis = if (ay >= ax * 1.5f) Axis.Y else if (ax >= ay * 1.5f) Axis.X else Axis.BOTH
        val mx = if (axis == Axis.Y) 0f else pendX
        val my = if (axis == Axis.X) 0f else pendY
        x = start(atX, mx, pad.width, side = true)
        y = start(atY, my, pad.height, side = false)
        // Past the tap distance in the first piece: the app takes exactly that off again, so nothing jumps and nothing is lost.
        val len = hypot(mx, my).coerceAtLeast(0.01f)
        val ex = (x + mx + mx / len * (pad.slop + 1f)).coerceIn(LOW, pad.width - EDGE)
        val ey = (y + my + my / len * (pad.slop + 1f)).coerceIn(LOW, pad.height - EDGE)
        pendX = 0f; pendY = 0f
        state = State.DOWN
        piece(ex, ey, PIECE_MS, first = true, last = false)
    }

    /** Where the finger goes down: at the cursor, but clear of the strips where Android's own gestures begin (back, home, the
     *  notification shade) and with room to move. With the cursor pushed right against an edge and the fingers moving away
     *  from it, it goes down on the edge instead, as a finger would: home or recents from the bottom, back from a side. */
    private fun start(at: Float, move: Float, size: Int, side: Boolean): Float {
        if (move == 0f) return at.coerceIn(LOW, size - EDGE)
        if (!notch) {
            val edge = (if (side) SIDE_EDGE_DP else BAR_EDGE_DP) * pad.density
            if (move < 0 && at >= size - edge) return size - EDGE
            if (move > 0 && at <= edge) return LOW
        }
        val keep = (if (side) SIDE_DP else BAR_DP) * pad.density
        val room = size * ROOM
        val lo = if (move < 0) maxOf(keep, room) else keep
        val hi = if (move > 0) minOf(size - keep, size - room) else size - keep
        return at.coerceIn(minOf(lo, size / 2f), maxOf(hi, size / 2f))
    }

    private fun pump() {
        if (state != State.DOWN || queued >= AHEAD) return
        if (axis == Axis.Y) pendX = 0f
        if (axis == Axis.X) pendY = 0f
        val t = pad.now()
        if (ending) {
            if (!regrab && (abs(pendX) >= 0.5f || abs(pendY) >= 0.5f)) {
                // The rest of the way first: apps don't scroll by the touch that lifts.
                val mx = pendX; val my = pendY
                pendX = 0f; pendY = 0f
                piece(x + mx, y + my, if (flick) FLICK_MS else PIECE_MS, first = false, last = false)
                flick = false
                return
            }
            ending = false
            state = State.LIFTING
            val since = t - pieceAt
            // Up at once keeps the speed; a finger that rested first has none.
            piece(nudge(x), y, if (fling || since >= STOPPED_MS) 1L else STOPPED_MS + 10, first = false, last = true)
            return
        }
        var mx = pendX; var my = pendY
        if (abs(mx) < 0.5f && abs(my) < 0.5f) { holdLater(); return }
        if (notch) { mx = ease(mx); my = ease(my) } // a wheel's step is spread out, or it would look like a flick
        val tx = (x + mx).coerceIn(LOW, pad.width - EDGE)
        val ty = (y + my).coerceIn(LOW, pad.height - EDGE)
        pendX -= mx; pendY -= my
        val stuckX = mx != 0f && tx != x + mx; val stuckY = my != 0f && ty != y + my
        if (stuckX || stuckY) {
            // Out of screen: the rest goes to a new finger, as a hand would do it.
            if (stuckX) pendX += x + mx - tx
            if (stuckY) pendY += y + my - ty
            regrab = true; ending = true; fling = false
            if (tx == x && ty == y) { pump(); return }
        }
        piece(tx, ty, PIECE_MS, first = false, last = false)
    }

    private fun ease(v: Float) = if (abs(v) < 4f) v else v * 0.4f

    // #33, swipes that mean the next page: a quick swipe slows as the fingers come off the trackpad, so the finger here
    // lifted slowly, read as a drag that didn't go far enough, and the photo, home screen page or video snapped back. A
    // real flick lifts at speed: a short, fast swipe still moving when the fingers lift ends at its top speed. Slow
    // scrolls, rests and long scrolls lift as they are.
    private var downAt = 0L
    private var lastMoveAt = 0L
    private val recent = ArrayDeque<Triple<Long, Float, Float>>()
    private var peak = 0f; private var peakX = 0f; private var peakY = 0f
    private var flick = false

    /** Speed over the last [WINDOW_MS], px/ms, and its direction. */
    private fun note(dx: Float, dy: Float) {
        if (notch || !known) return
        val t = pad.now()
        lastMoveAt = t
        recent.addLast(Triple(t, dx, dy))
        while (recent.isNotEmpty() && t - recent.first().first > WINDOW_MS) recent.removeFirst()
        val (vx, vy) = speedNow(t)
        val v = hypot(vx, vy)
        if (state == State.DOWN && v > peak) { peak = v; peakX = vx; peakY = vy }
    }

    private fun speedNow(t: Long): Pair<Float, Float> {
        val inWindow = recent.filter { t - it.first <= WINDOW_MS }
        if (inWindow.size < 2) return 0f to 0f
        val span = (t - inWindow.first().first).coerceAtLeast(8L).toFloat()
        return inWindow.sumOf { it.second.toDouble() }.toFloat() / span to inWindow.sumOf { it.third.toDouble() }.toFloat() / span
    }

    private fun flickIfMeant() {
        if (notch || !known) return
        val t = pad.now()
        val (vx, vy) = speedNow(t)
        val still = t - lastMoveAt > WINDOW_MS
        if (t - downAt > SWIPE_MS || still || peak < SWIPE_MIN_DP * pad.density || hypot(vx, vy) > peak * 0.7f) return
        var fx = peakX; var fy = peakY
        if (axis == Axis.Y) fx = 0f
        if (axis == Axis.X) fy = 0f
        pendX += fx * FLICK_MS; pendY += fy * FLICK_MS
        flick = true
    }

    // Android ends an injected finger that isn't continued, so a hand resting on the trackpad (a swipe up that waits for
    // Recents, a drag paused) lifted it here. Resting, it stays down with 1 px steps there and back. Sub-pixel steps don't
    // do: Android cancels the touch after one.
    private var holdFlip = false
    private fun holdLater() {
        if (!known || queued > 0) return
        val mine = touchId
        pad.later(HOLD_MS) {
            if (mine != touchId || state != State.DOWN || ending || queued > 0 || abs(pendX) + abs(pendY) >= 0.5f) return@later
            holdFlip = !holdFlip
            piece(x + if (holdFlip) -1f else 1f, y, PIECE_MS, first = false, last = false)
        }
    }

    private fun nudge(v: Float) = if (v > LOW + 1f) v - 1f else v + 1f

    private fun piece(toX: Float, toY: Float, ms: Long, first: Boolean, last: Boolean) {
        val fx = x; val fy = y
        val tx = (if (toX == fx && toY == fy) nudge(toX) else toX).coerceIn(LOW, pad.width - EDGE)
        val ty = toY.coerceIn(LOW, pad.height - EDGE)
        val t = pad.now()
        pieceAt = t
        x = tx; y = ty
        if (first) { touchId++; queued = 0 }
        val mine = touchId
        queued++
        val ok = pad.touch(fx, fy, tx, ty, ms, first, last) { played ->
            if (mine != touchId) return@touch
            queued--
            when {
                !played -> forget()
                last -> lifted()
                else -> pump()
            }
        }
        if (!ok) forget()
    }

    private fun lifted() {
        state = State.UP
        val again = regrab || pad.now() - fedAt < IDLE_MS
        regrab = false
        if (again && abs(pendX) + abs(pendY) >= START_PX) put() else { pendX = 0f; pendY = 0f }
    }

    /** Senders that don't say when the fingers lift: no news means they did, and what moved last was already slow. */
    private fun watchIdle() {
        val mine = ++watch
        fun look() {
            if (mine != watch || state == State.UP) return
            val quiet = pad.now() - fedAt
            val limit = if (known) LOST_MS else if (notch) NOTCH_MS else IDLE_MS
            if (quiet < limit) { pad.later(limit - quiet + 1) { look() }; return }
            if (abs(pendX) + abs(pendY) >= 1f && quiet < LOST_MS) { pad.later(20) { look() }; return } // still on its way
            lift(fling = false)
        }
        pad.later((if (known) LOST_MS else IDLE_MS) + 1) { look() }
    }

    companion object {
        const val PIECE_MS = 10L
        private const val AHEAD = 2
        private const val START_PX = 2f
        private const val IDLE_MS = 70L
        private const val NOTCH_MS = 140L
        private const val LOST_MS = 4_000L
        /** Android calls a finger that rested this long stopped: no glide. */
        private const val STOPPED_MS = 45L
        /** A swipe this short and at least this fast (dp/ms), slowing at the end, is a flick (#33). */
        private const val SWIPE_MS = 400L
        private const val SWIPE_MIN_DP = 0.5f
        private const val WINDOW_MS = 40L
        /** The flick's last stretch, at its top speed: Android reads a lift's speed over its last 40 ms or so. */
        private const val FLICK_MS = 30L
        /** How long a resting finger waits before its next keep-down step. */
        private const val HOLD_MS = 20L
        private const val LOW = 1f
        private const val EDGE = 2f
        private const val SIDE_DP = 40f
        private const val BAR_DP = 56f
        /** The cursor this close to the bottom or a side, pushed against it, means Android's own gesture from that edge. */
        private const val BAR_EDGE_DP = 20f
        private const val SIDE_EDGE_DP = 12f
        /** At least this much of the screen lies ahead of the finger when it goes down. */
        private const val ROOM = 0.3f
    }
}
