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
    fun feed(dx: Float, dy: Float, cx: Float, cy: Float, phase: Phase, at: Long = pad.now()) {
        when (phase) {
            Phase.GLIDE -> return // Android glides by itself after a lift
            else -> {}
        }
        if (sideSpent) {
            // This swipe already flicked off the side; what is left of it moves nothing until the fingers lift.
            if (phase == Phase.END) sideSpent = false
            if (phase == Phase.MOVE || phase == Phase.END) return
            sideSpent = false
        }
        when (phase) {
            Phase.END -> { endAt = at; if (state == State.DOWN) { liftSpeed(); lift(fling = true) } else { pendX = 0f; pendY = 0f }; return }
            else -> {}
        }
        if (dx == 0f && dy == 0f) return
        atX = cx; atY = cy
        known = phase == Phase.MOVE
        notch = phase == Phase.NOTCH
        pendX += dx; pendY += dy
        fedAt = pad.now()
        if (state == State.UP && abs(pendX - dx) + abs(pendY - dy) < 0.01f) moves.clear() // a new touch
        if (known) { moves.addLast(Triple(at, dx, dy)); while (moves.size > 1 && at - moves.first().first >= SPEED_MS) moves.removeFirst() }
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
        regrab = false; sideSpent = false
        if (state == State.DOWN) lift(fling = false)
    }

    /** The touch is gone (screen off, service stopped). */
    fun forget() { state = State.UP; queued = 0; touchId++; ending = false; regrab = false; sideSpent = false; pendX = 0f; pendY = 0f; watch++ }

    private var sideSpent = false

    private fun lift(fling: Boolean) {
        ending = true
        this.fling = fling
        pump()
    }

    // ---------------------------------------------------------------- the finger

    // The fingers' speed as they came off the trackpad. Android glides on by the speed of the touch's last moments, and
    // ours reached it in steps that each wait for Android to say the one before is done (20 to 50 ms apart on a vivo),
    // so the touch had sat still before it lifted and nothing glided: the list stopped dead with the fingers. The last
    // step now keeps going at this speed and lifts at its end, the way a finger leaves the glass. Not faster: a quick
    // short scroll glides as far as a finger at that speed would, no further.
    private val moves = ArrayDeque<Triple<Long, Float, Float>>()
    private var liftVx = 0f
    private var liftVy = 0f

    /** The fingers' speed (px/ms) at [t], from when the moves arrived. */
    private fun speedAt(t: Long): Pair<Float, Float> {
        if (!known || notch || moves.isEmpty() || t - moves.last().first > STILL_MS) return 0f to 0f // resting
        // Over a fixed stretch of time, not between arrivals: Wi-Fi hands moves over in clumps, and ten arriving at once
        // read as a burst of speed the fingers never had. Shorter only for a swipe that is younger than that.
        val recent = moves.filter { t - it.first < SPEED_MS }
        if (recent.isEmpty()) return 0f to 0f
        val span = maxOf(t - recent.first().first, minOf(SPEED_MS, t - downAt)).coerceAtLeast(PIECE_MS).toFloat()
        return recent.sumOf { it.second.toDouble() }.toFloat() / span to recent.sumOf { it.third.toDouble() }.toFloat() / span
    }

    private fun liftSpeed() {
        val (vx, vy) = speedAt(endAt)
        liftVx = vx; liftVy = vy
        if (axis == Axis.Y) liftVx = 0f
        if (axis == Axis.X) liftVy = 0f
        if (hypot(liftVx, liftVy) < GLIDE_MIN) { liftVx = 0f; liftVy = 0f }
    }

    private var downAt = 0L
    private var endAt = 0L

    private fun put() {
        downAt = moves.firstOrNull()?.first ?: pad.now()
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
        // Room ahead only for up and down, where long lists are. Sideways targets are small (a screenshot's thumbnail, a
        // carousel, a row swiped away, a slider): moved half a screen, the finger missed them and scrolled what was under.
        val room = if (side) 0f else size * ROOM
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
            val v = hypot(liftVx, liftVy)
            if (!regrab && fling && v > 0f) {
                // The rest of the way and on, at the fingers' speed, lifting at the end.
                val mx = pendX + liftVx * GLIDE_MS; val my = pendY + liftVy * GLIDE_MS
                pendX = 0f; pendY = 0f; liftVx = 0f; liftVy = 0f
                ending = false
                state = State.LIFTING
                piece(x + mx, y + my, (hypot(mx, my) / v).toLong().coerceIn(GLIDE_MS.toLong(), 120L), first = false, last = true)
                return
            }
            if (!regrab && (abs(pendX) >= 0.5f || abs(pendY) >= 0.5f)) {
                // The rest of the way first: apps don't scroll by the touch that lifts.
                val mx = pendX; val my = pendY
                pendX = 0f; pendY = 0f
                piece(x + mx, y + my, PIECE_MS, first = false, last = false)
                return
            }
            ending = false
            state = State.LIFTING
            val since = t - pieceAt
            // Up at once keeps the speed; a finger that rested first has none.
            // The lift moves a hair (0.1 px): a whole pixel sideways in 1 ms is a sideways fling of its own.
            piece(if (x > LOW + 1f) x - 0.1f else x + 0.1f, y, if (fling || since >= STOPPED_MS) 1L else STOPPED_MS + 10, first = false, last = true)
            return
        }
        var mx = pendX; var my = pendY
        if (abs(mx) < 0.5f && abs(my) < 0.5f) { holdLater(); return }
        if (notch) { mx = ease(mx); my = ease(my) } // a wheel's step is spread out, or it would look like a flick
        // Each step lasts as long as the last one took to come round (Android confirms a step 3 to 50 ms after it ends,
        // and the finger can't go on before that), so the finger keeps moving instead of 10 ms on and the rest still.
        // And no faster than the fingers went in that time: what piled up while Android was slow catches up over the
        // next steps, where it went in one jump of hundreds of px before.
        val ms = (t - pieceAt).coerceIn(PIECE_MS, MAX_PIECE_MS)
        if (!notch) {
            val (vx, vy) = speedAt(t)
            val cap = hypot(vx, vy) * ms * CATCH_UP + 2f
            val len = hypot(mx, my)
            if (cap > 2f && len > cap) { mx *= cap / len; my *= cap / len }
        }
        val tx = (x + mx).coerceIn(LOW, pad.width - EDGE)
        val ty = (y + my).coerceIn(LOW, pad.height - EDGE)
        pendX -= mx; pendY -= my
        val stuckX = mx != 0f && tx != x + mx; val stuckY = my != 0f && ty != y + my
        if (stuckX && axis == Axis.X && known && !notch) {
            // A sideways finger that reaches the side of the screen flicks off it, as a thumb does: it lifts at the speed it
            // was going, and the rest of this swipe is not played. A new finger (what a long scroll up or down takes) would
            // catch the home screen page or the photo it had just set going, so the swipe snapped back instead of turning.
            val v = abs(speedAt(t).first).coerceAtLeast(GLIDE_MIN)
            pendX = 0f; pendY = 0f
            sideSpent = true
            state = State.LIFTING
            val dist = abs(tx - x)
            if (dist < 1f) piece(if (x > LOW + 1f) x - 0.1f else x + 0.1f, ty, 1L, first = false, last = true)
            else piece(tx, ty, (dist / v).toLong().coerceIn(1L, 120L), first = false, last = true) // at speed, however short
            return
        }
        if (stuckX || stuckY) {
            // Out of screen: the rest goes to a new finger, as a hand would do it.
            if (stuckX) pendX += x + mx - tx
            if (stuckY) pendY += y + my - ty
            regrab = true; ending = true; fling = false
            if (tx == x && ty == y) { pump(); return }
        }
        piece(tx, ty, ms, first = false, last = false)
    }

    private fun ease(v: Float) = if (abs(v) < 4f) v else v * 0.4f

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
        val tx = (if (toX == fx && toY == fy) (if (last) toX else nudge(toX)) else toX).coerceIn(LOW, pad.width - EDGE)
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
        /** The fingers' speed is read over this much of their last movement; older than [STILL_MS] they had stopped. */
        private const val SPEED_MS = 80L
        private const val MAX_PIECE_MS = 32L
        private const val CATCH_UP = 1.3f
        private const val STILL_MS = 40L
        /** The lifting step's length at the fingers' speed, and the slowest speed (px/ms) that glides at all. */
        private const val GLIDE_MS = 30f
        private const val GLIDE_MIN = 0.15f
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
        /** A scroll finger starts with at least this share of the screen ahead of it (half: from the middle). */
        private const val ROOM = 0.5f
    }
}
