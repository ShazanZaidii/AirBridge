package com.shazan.airbridge.control.trackpad

import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.min

/** One raw pointer event fed to the recognisers (no Android/Compose types). */
enum class TouchAction { DOWN, MOVE, UP, CANCEL }

/** One pointer position sample inside a batched input frame move. */
data class PointerMove(val id: Long, val x: Float, val y: Float, val pressure: Float = Float.NaN)

enum class SwipeDir { UP, DOWN, LEFT, RIGHT }

/** What the trackpad recogniser wants the sender to do. Deltas are raw phone pixels. */
sealed interface GestureIntent {
    data class Move(val dx: Float, val dy: Float) : GestureIntent
    /** Content motion (§8.2): positive dy = content moves up. Natural-scroll is already applied. */
    data class Scroll(val dx: Float, val dy: Float) : GestureIntent
    data class Click(val button: Int, val count: Int) : GestureIntent
    data object DragStart : GestureIntent
    data object DragEnd : GestureIntent
    /** Four- or five-finger swipe: direction the fingers moved on screen; same meaning for both counts. */
    data class Swipe(val dir: SwipeDir, val fingers: Int = 4) : GestureIntent
    /** Four- or five-finger pinch: [spread] = fingers moved apart (show desktop), else together (Launchpad). */
    data class Pinch(val spread: Boolean) : GestureIntent
    /** Two-finger pinch: one zoom step each time the fingers have moved [Config.zoomStepPx] apart/together. */
    data class Zoom(val inward: Boolean) : GestureIntent
    /** One finger pressed down firmly without moving (Mac: force click). Replaces the tap. */
    data object FirmPress : GestureIntent
    /** The machine dropped all state (cancel / watchdog / external reset). Release anything held. */
    data object ResetAll : GestureIntent
}

/**
 * The trackpad gesture recogniser as a pure state machine, fed one pointer event at a time and
 * driven by [tick] for time-based transitions (long-press, watchdog). Deterministic and unit-tested
 * (TrackpadGestureMachineTest); [TrackpadSender] adapts Compose pointer events to it.
 *
 * Rules (all thresholds in [Config]):
 * - Finger count is the number of pointers currently down, tracked by id. Classification on release
 *   uses the **maximum** number of fingers that were down at once during the touch sequence.
 * - Tap: max 1 finger, ≤ [Config.tapMaxMs], movement < slop → `Click(0, n)`; n counts taps that start
 *   within [Config.doubleTapMs] of the previous tap's release (1, 2, 3).
 * - Long-press (stationary ≥ [Config.longPressMs]) → `DragStart`, moves, `DragEnd` on release.
 * - Two-finger tap: max 2 fingers, both lifted within [Config.twoFingerLiftSpreadMs] of each other,
 *   whole gesture ≤ [Config.twoFingerTapMaxMs], centroid moved < slop → `Click(1, 1)`.
 * - Two-finger move → `Scroll` of the centroid, unless the distance between the two fingers changes by
 *   [Config.zoomStartPx] and more than the centroid travelled: then it is a pinch and emits one `Zoom`
 *   per [Config.zoomStepPx] of distance change. Once any finger of a scroll/zoom lifts, the sequence is
 *   finished: nothing else happens (no click, no move) until every finger is up.
 * - Firm press: one finger, not moved, touch pressure ≥ [firmPressAt] → `FirmPress` once, and the
 *   touch then does nothing else (no tap, no drag). Off while [firmPressAt] is infinite.
 * - Three-finger tap: max 3 fingers, all lifted within [Config.twoFingerLiftSpreadMs] of each other,
 *   whole gesture ≤ [Config.twoFingerTapMaxMs], centroid moved < slop → `Click(2, 1)` (middle-click).
 *   Three-finger swipes still wait for four or five fingers (Android skins take them for screenshots / split screen).
 * - Four or five fingers: `Swipe` or `Pinch` exactly once per touch, see [MultiFingerGesture].
 * - Taps beginning within [Config.multiCooldownMs] of the end of a multi-finger sequence are ignored.
 * - CANCEL, the watchdog (no event for a pointer that is down) and [reset] emit `DragEnd` if a drag
 *   was active, then `ResetAll`, and never click. A pointer the machine has forgotten (after a reset)
 *   that keeps moving is adopted as a fresh, tap-less sequence so the pad never feels dead.
 */
class TrackpadGestureMachine(
    private val config: Config,
    private val emit: (GestureIntent) -> Unit,
) {
    data class Config(
        val slopPx: Float = 16f,
        val swipePx: Float = 120f,
        val pinchPx: Float = 80f,
        /** Two-finger pinch: distance change that starts zooming, and the change per zoom step. */
        val zoomStartPx: Float = 44f,
        val zoomStepPx: Float = 36f,
        /** Multiplier applied to emitted [GestureIntent.Scroll] deltas (set to `0.9f / density` on screen). */
        val scrollScale: Float = 1f,
        val tapMaxMs: Long = 180,
        val doubleTapMs: Long = 300,
        val doubleTapSlopPx: Float = 100f,
        val longPressMs: Long = 500,
        val twoFingerLiftSpreadMs: Long = 250,
        val twoFingerTapMaxMs: Long = 400,
        val multiCooldownMs: Long = 150,
        /** A 3+ finger touch the phone took away still counts if it had moved / pinched this far. */
        val recoverSwipePx: Float = 40f,
        val recoverPinchPx: Float = 30f,
        /** Reset if a pointer is down and nothing arrives for this long. */
        val watchdogMs: Long = 1500,
        /** Same while a drag holds the button: users legitimately hold still mid-drag. */
        val dragWatchdogMs: Long = 6000,
        val naturalScroll: Boolean = true,
    )

    enum class State { Idle, Pending, Moving, Dragging, MultiPending, Scrolling, Zooming, Multi, Finished }

    private class Ptr(
        override var x: Float,
        override var y: Float,
        var multiStartX: Float = x,
        var multiStartY: Float = y,
    ) : FingerPos

    var naturalScroll: Boolean = config.naturalScroll

    /** Touch pressure at which a still finger counts as a firm press; infinite = off. */
    var firmPressAt: Float = Float.POSITIVE_INFINITY

    /** Highest pressure seen on the primary finger of the current / last one-finger touch. */
    var peakPressure: Float = 0f; private set

    /** The last touch ended in a firm press (the calibrator must not learn from it). */
    var lastWasFirm: Boolean = false; private set

    /** Most fingers down at once in the last finished touch. */
    var lastTouchFingers: Int = 0; private set

    private val multi = MultiFingerGesture(config.swipePx, config.pinchPx)
    /** Diagnostics for the last touch (see [GestureTrace]). */
    val multiDiag: MultiFingerGesture get() = multi

    var state: State = State.Idle; private set
    private val ptrs = LinkedHashMap<Long, Ptr>()
    private var primary: Long = -1
    private var maxFingers = 0
    private var seqStart = 0L
    private var lastEvent = 0L
    private var startX = 0f
    private var startY = 0f
    private var travelX = 0f // primary finger travel while Pending
    private var travelY = 0f
    private var multiX = 0f // accumulated centroid travel (two/three fingers)
    private var multiY = 0f
    private var zoomBase = 0f     // distance between the two fingers at the last zoom step (or when they landed)
    private var lastZoomDir = 0   // +1 = outward (zoom_in), -1 = inward (zoom_out), 0 = none
    private var scrollEmaX = 0f   // short EMA of |dx| during Scrolling for dominant-axis stabilization
    private var scrollEmaY = 0f   // short EMA of |dy| during Scrolling for dominant-axis stabilization
    private var tapAllowed = true
    private var firstLiftAt = -1L
    private var lastLiftAt = -1L
    private var lastTapUp = Long.MIN_VALUE / 2
    private var lastTapX = 0f
    private var lastTapY = 0f
    private var tapCount = 0
    private var lastMultiEnd = Long.MIN_VALUE / 2

    val fingersDown: Int get() = ptrs.size
    val isIdle: Boolean get() = state == State.Idle && ptrs.isEmpty()

    /**
     * Earliest time at which [tick] could change something (long-press or watchdog), or null when
     * idle. The adapter uses it to schedule its next wake-up.
     */
    fun nextDeadline(): Long? {
        if (ptrs.isEmpty()) return null
        val wd = lastEvent + if (state == State.Dragging) config.dragWatchdogMs else config.watchdogMs
        return if (state == State.Pending) min(seqStart + config.longPressMs, wd) else wd
    }

    /** [pressure]: the touch's reported pressure (NaN when unknown). */
    fun onTouch(id: Long, action: TouchAction, x: Float, y: Float, t: Long, pressure: Float = Float.NaN) {
        when (action) {
            TouchAction.DOWN -> down(id, x, y, t)
            TouchAction.MOVE -> move(id, x, y, t)
            TouchAction.UP -> up(id, x, y, t)
            TouchAction.CANCEL -> cancel(t)
        }
        if (action != TouchAction.CANCEL && action != TouchAction.UP) pressed(id, pressure, t)
    }

    /**
     * Batched frame moves: updates all pointers from one input frame together so multi-finger
     * scroll emits a single centroid delta per frame and pinch/zoom evaluates end-of-frame geometry.
     */
    fun onMoves(moves: List<PointerMove>, t: Long) {
        if (moves.isEmpty()) return
        if (ptrs.isEmpty()) {
            val first = moves[0]
            startSequence(first.id, first.x, first.y, t, adopted = true)
            pressed(first.id, first.pressure, t)
            return
        }
        var sumDx = 0f
        var sumDy = 0f
        var primaryDx = 0f
        var primaryDy = 0f
        var anyKnown = false
        var anyMoved = false
        for (m in moves) {
            val p = ptrs[m.id] ?: continue
            anyKnown = true
            val dx = m.x - p.x
            val dy = m.y - p.y
            p.x = m.x; p.y = m.y
            if (dx != 0f || dy != 0f) {
                anyMoved = true
                sumDx += dx; sumDy += dy
                if (m.id == primary) { primaryDx += dx; primaryDy += dy }
            }
        }
        if (anyKnown) lastEvent = t
        if (anyMoved) processMovedFrame(sumDx, sumDy, primaryDx, primaryDy)
        for (m in moves) pressed(m.id, m.pressure, t)
    }

    /** Pressure of the only finger down, from the raw event stream ([PressureFeed]); [t] = its event time. */
    fun onPressure(pressure: Float, t: Long = lastEvent) {
        if (ptrs.size == 1) pressed(primary, pressure, t)
    }

    private var downPressure = Float.NaN

    /**
     * Firm press = the finger stays put for at least [FIRM_MIN_MS] and its pressure *rises* clearly
     * after landing ([FIRM_RISE] × the landing pressure, and at least [firmPressAt]). A hard landing
     * alone is never a firm press, so taps, drags and swipes are never eaten.
     */
    private fun pressed(id: Long, pressure: Float, t: Long = lastEvent) {
        if (pressure.isNaN() || id != primary || ptrs.size != 1) return
        if (downPressure.isNaN()) downPressure = pressure
        if (pressure > peakPressure) peakPressure = pressure
        if (t - seqStart < FIRM_MIN_MS || pressure < downPressure * FIRM_RISE) return
        if (state == State.Pending && pressure >= firmPressAt && hypot(travelX, travelY) < config.slopPx) {
            state = State.Finished
            tapCount = 0
            lastWasFirm = true
            emit(GestureIntent.FirmPress)
        }
    }

    /** Time-based transitions. Call whenever [nextDeadline] passes (calling more often is harmless). */
    fun tick(t: Long) {
        if (ptrs.isEmpty()) return
        val limit = if (state == State.Dragging) config.dragWatchdogMs else config.watchdogMs
        if (t - lastEvent >= limit) { cancel(t); return }
        if (state == State.Pending && t - seqStart >= config.longPressMs &&
            hypot(travelX, travelY) < config.slopPx
        ) {
            state = State.Dragging
            tapCount = 0
            emit(GestureIntent.DragStart)
        }
    }

    /** External reset (activity paused, target peer changed, mode switch). */
    fun reset(t: Long) = cancel(t)

    // ------------------------------------------------------------------------------------------

    private fun down(id: Long, x: Float, y: Float, t: Long) {
        lastEvent = t
        if (ptrs.containsKey(id)) { ptrs[id]!!.x = x; ptrs[id]!!.y = y; return } // duplicate DOWN
        if (ptrs.isEmpty()) {
            startSequence(id, x, y, t, adopted = false)
            return
        }
        ptrs[id] = Ptr(x, y)
        maxFingers = maxOf(maxFingers, ptrs.size)
        when (state) {
            State.Pending, State.Moving -> {
                state = State.MultiPending
                multiX = 0f; multiY = 0f
                scrollEmaX = 0f; scrollEmaY = 0f
                lastZoomDir = 0
                firstLiftAt = -1L; lastLiftAt = -1L
                zoomBase = pairDistance()
                for (p in ptrs.values) { p.multiStartX = p.x; p.multiStartY = p.y }
            }
            // A third finger ends scroll / zoom; from then on only 4- and 5-finger gestures count.
            State.MultiPending, State.Scrolling, State.Zooming -> if (ptrs.size >= 3) {
                state = State.Multi
                multi.fingersChanged(ptrs.values)
            }
            State.Multi -> multi.fingersChanged(ptrs.values)
            State.Finished -> if (ptrs.size >= 3 && !multi.fired && !lastWasFirm) {
                state = State.Multi
                multi.fingersChanged(ptrs.values)
            }
            // Dragging keeps following the primary finger.
            else -> Unit
        }
    }

    private fun startSequence(id: Long, x: Float, y: Float, t: Long, adopted: Boolean) {
        ptrs.clear()
        ptrs[id] = Ptr(x, y)
        primary = id
        maxFingers = 1
        seqStart = t
        lastEvent = t
        startX = x; startY = y
        travelX = 0f; travelY = 0f
        multiX = 0f; multiY = 0f
        scrollEmaX = 0f; scrollEmaY = 0f
        lastZoomDir = 0
        firstLiftAt = -1L; lastLiftAt = -1L
        tapAllowed = !adopted && t - lastMultiEnd >= config.multiCooldownMs
        multi.reset()
        peakPressure = 0f
        downPressure = Float.NaN
        lastWasFirm = false
        state = if (adopted) State.Moving else State.Pending
    }

    private fun move(id: Long, x: Float, y: Float, t: Long) {
        val p = ptrs[id]
        if (p == null) {
            // A finger we dropped (watchdog/reset) is still moving: adopt it, without tap rights.
            if (ptrs.isEmpty()) startSequence(id, x, y, t, adopted = true)
            return
        }
        lastEvent = t
        val dx = x - p.x
        val dy = y - p.y
        p.x = x; p.y = y
        if (dx == 0f && dy == 0f) return
        val pDx = if (id == primary) dx else 0f
        val pDy = if (id == primary) dy else 0f
        processMovedFrame(dx, dy, pDx, pDy)
    }

    private fun processMovedFrame(sumDx: Float, sumDy: Float, primaryDx: Float, primaryDy: Float) {
        val n = ptrs.size.toFloat()
        when (state) {
            State.Pending -> if (primaryDx != 0f || primaryDy != 0f) {
                travelX += primaryDx; travelY += primaryDy
                if (hypot(travelX, travelY) >= config.slopPx) {
                    state = State.Moving
                    tapCount = 0
                    emit(GestureIntent.Move(travelX, travelY))
                }
            }
            State.Moving, State.Dragging -> if (primaryDx != 0f || primaryDy != 0f) {
                emit(GestureIntent.Move(primaryDx, primaryDy))
            }
            State.MultiPending -> {
                multiX += sumDx / n; multiY += sumDy / n
                val travel = hypot(multiX, multiY)
                val pinchDelta = if (ptrs.size == 2) pairDistance() - zoomBase else 0f
                if (shouldStartZoom(pinchDelta, travel)) {
                    state = State.Zooming
                    zoomSteps()
                } else if (travel >= config.slopPx) {
                    if (ptrs.size >= 2) {
                        state = State.Scrolling
                        scroll(multiX, multiY)
                    } else {
                        state = State.Finished // one finger of a two-finger touch wandering off
                    }
                }
            }
            State.Scrolling -> if (sumDx != 0f || sumDy != 0f) scroll(sumDx / n, sumDy / n)
            State.Zooming -> if (ptrs.size == 2) zoomSteps()
            State.Multi -> when (val r = multi.onMove(sumDx, sumDy, ptrs.values)) {
                is MultiFingerResult.Swipe -> { state = State.Finished; emit(GestureIntent.Swipe(r.dir, r.fingers.coerceAtMost(5))) }
                is MultiFingerResult.Pinch -> { state = State.Finished; emit(GestureIntent.Pinch(r.spread)) }
                null -> Unit
            }
            State.Finished, State.Idle -> Unit
        }
    }

    private fun up(id: Long, x: Float, y: Float, t: Long) {
        val p = ptrs.remove(id) ?: return // unknown pointer (already reset): ignore
        lastEvent = t
        p.x = x; p.y = y
        val remaining = ptrs.size

        when (state) {
            State.Pending -> if (remaining == 0) {
                if (tapAllowed && t - seqStart <= config.tapMaxMs && hypot(travelX, travelY) < config.slopPx) {
                    tapCount = if (seqStart - lastTapUp <= config.doubleTapMs &&
                        hypot(startX - lastTapX, startY - lastTapY) < config.doubleTapSlopPx
                    ) min(tapCount + 1, 3) else 1
                    lastTapUp = t
                    lastTapX = startX; lastTapY = startY
                    emit(GestureIntent.Click(0, tapCount))
                } else tapCount = 0
            }
            State.Moving -> if (id == primary) tapCount = 0
            State.Dragging -> if (id == primary) {
                emit(GestureIntent.DragEnd)
                state = State.Finished
            }
            State.MultiPending -> {
                if (firstLiftAt < 0) firstLiftAt = t
                lastLiftAt = t
                if (remaining == 0 && maxFingers == 2 && tapAllowed &&
                    lastLiftAt - firstLiftAt <= config.twoFingerLiftSpreadMs &&
                    t - seqStart <= config.twoFingerTapMaxMs &&
                    hypot(multiX, multiY) < config.slopPx
                ) {
                    emit(GestureIntent.Click(1, 1))
                }
            }
            State.Scrolling, State.Zooming -> state = State.Finished // lifting one finger never clicks or moves
            State.Multi -> {
                if (firstLiftAt < 0) firstLiftAt = t
                lastLiftAt = t
                multi.fingersChanged(ptrs.values)
                if (remaining == 0 && maxFingers == 3 && !multi.fired && tapAllowed &&
                    lastLiftAt - firstLiftAt <= config.twoFingerLiftSpreadMs &&
                    t - seqStart <= config.twoFingerTapMaxMs &&
                    multi.maxTravel < config.slopPx
                ) {
                    emit(GestureIntent.Click(2, 1))
                }
            }
            State.Finished, State.Idle -> Unit
        }

        if (remaining == 0) endSequence(t)
    }

    private fun endSequence(t: Long) {
        lastTouchFingers = maxFingers
        if (maxFingers >= 2) {
            lastMultiEnd = t
            tapCount = 0
        }
        scrollEmaX = 0f; scrollEmaY = 0f
        lastZoomDir = 0
        state = State.Idle
        primary = -1
        maxFingers = 0
    }

    private fun cancel(t: Long) {
        val wasActive = ptrs.isNotEmpty() || state != State.Idle
        if (state == State.Dragging) emit(GestureIntent.DragEnd)
        // The system took a multi-finger touch (vivo & co.): use the motion we saw before it did.
        if (state == State.Multi) when (val r = multi.recover(config.recoverSwipePx, config.recoverPinchPx)) {
            is MultiFingerResult.Swipe -> emit(GestureIntent.Swipe(r.dir, r.fingers.coerceAtMost(5)))
            is MultiFingerResult.Pinch -> emit(GestureIntent.Pinch(r.spread))
            null -> Unit
        }
        ptrs.clear()
        scrollEmaX = 0f; scrollEmaY = 0f
        lastZoomDir = 0
        state = State.Idle
        primary = -1
        maxFingers = 0
        tapCount = 0
        lastMultiEnd = t // a cancelled sequence is treated like a multi-finger one: no stray tap after it
        if (wasActive) emit(GestureIntent.ResetAll)
    }

    private fun pairDistance(): Float {
        if (ptrs.size != 2) return 0f
        val it = ptrs.values.iterator()
        val a = it.next()
        val b = it.next()
        return hypot(a.x - b.x, a.y - b.y)
    }

    /**
     * Requires significant spread/pinch exceeding centroid travel AND rejects parallel finger motion
     * (two fingers scrolling together with slight splay never hijack into pinch-to-zoom).
     */
    private fun shouldStartZoom(pinchDelta: Float, travel: Float): Boolean {
        if (ptrs.size != 2) return false
        val absPinch = abs(pinchDelta)
        if (absPinch < config.zoomStartPx) return false
        if (absPinch <= travel * ZOOM_TO_TRAVEL_RATIO) return false
        val it = ptrs.values.iterator()
        val a = it.next()
        val b = it.next()
        val dx1 = a.x - a.multiStartX
        val dy1 = a.y - a.multiStartY
        val dx2 = b.x - b.multiStartX
        val dy2 = b.y - b.multiStartY
        val m1 = hypot(dx1, dy1)
        val m2 = hypot(dx2, dy2)
        if (m1 > PINCH_MIN_FINGER_MOVE_PX && m2 > PINCH_MIN_FINGER_MOVE_PX) {
            val cos = (dx1 * dx2 + dy1 * dy2) / (m1 * m2)
            if (cos >= PINCH_MAX_COS) return false
        }
        return true
    }

    /**
     * Emits one [GestureIntent.Zoom] per [Config.zoomStepPx] of change in the two-finger distance,
     * with reversal hysteresis and base reset after stepping so step-boundary jitter cannot flip
     * `zoom_in` into `zoom_out` milliseconds later.
     */
    private fun zoomSteps() {
        val d = pairDistance()
        val step = config.zoomStepPx.coerceAtLeast(1f)
        var stepped = false
        while (true) {
            val outThreshold = if (lastZoomDir < 0) step * ZOOM_REVERSE_MULT else step
            val inThreshold = if (lastZoomDir > 0) step * ZOOM_REVERSE_MULT else step
            when {
                d - zoomBase >= outThreshold -> {
                    emit(GestureIntent.Zoom(inward = false))
                    zoomBase += outThreshold
                    lastZoomDir = 1
                    stepped = true
                }
                zoomBase - d >= inThreshold -> {
                    emit(GestureIntent.Zoom(inward = true))
                    zoomBase -= inThreshold
                    lastZoomDir = -1
                    stepped = true
                }
                else -> break
            }
        }
        if (stepped) zoomBase = d
    }

    private fun scroll(fingerDx: Float, fingerDy: Float) {
        val ax = abs(fingerDx)
        val ay = abs(fingerDy)
        if (scrollEmaX == 0f && scrollEmaY == 0f) {
            scrollEmaX = ax
            scrollEmaY = ay
        } else {
            scrollEmaX = scrollEmaX * SCROLL_EMA_KEEP + ax * SCROLL_EMA_NEW
            scrollEmaY = scrollEmaY * SCROLL_EMA_KEEP + ay * SCROLL_EMA_NEW
        }
        var dx = fingerDx
        var dy = fingerDy
        when {
            scrollEmaY > scrollEmaX * SCROLL_AXIS_RATIO -> dx = 0f
            scrollEmaX > scrollEmaY * SCROLL_AXIS_RATIO -> dy = 0f
        }
        // §8.2: positive dy = content moves up. Natural scrolling: content follows the fingers.
        val s = (if (naturalScroll) -1f else 1f) * config.scrollScale
        val sx = dx * s
        val sy = dy * s
        if (sx != 0f || sy != 0f) emit(GestureIntent.Scroll(sx, sy))
    }

    private companion object {
        const val FIRM_MIN_MS = 120L
        const val FIRM_RISE = 1.25f
        const val ZOOM_TO_TRAVEL_RATIO = 1.6f
        const val PINCH_MIN_FINGER_MOVE_PX = 8f
        const val PINCH_MAX_COS = 0.25f
        const val ZOOM_REVERSE_MULT = 1.5f
        const val SCROLL_AXIS_RATIO = 2.2f
        const val SCROLL_EMA_KEEP = 0.6f
        const val SCROLL_EMA_NEW = 0.4f
    }
}
