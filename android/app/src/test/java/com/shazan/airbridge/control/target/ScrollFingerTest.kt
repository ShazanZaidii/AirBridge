package com.shazan.airbridge.control.target

import com.shazan.airbridge.control.keyboard.Hid
import com.shazan.airbridge.control.keyboard.Mods
import com.shazan.airbridge.control.target.ScrollFinger.Phase
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs
import kotlin.math.hypot

/** A phone screen that plays touches in pretend time and keeps every stroke. */
class ScrollFingerTest {
    private data class P(val t: Long, val x: Float, val y: Float)
    private class Stroke { val p = ArrayList<P>(); var up = false
        val travel get() = hypot(p.last().x - p.first().x, p.last().y - p.first().y)
        /** px per ms over the last 40 ms, as Android works out a glide: 0 after a rest. */
        val exit: Float get() { val e = p.last(); val s = p.filter { e.t - it.t in 1..40 }.minByOrNull { it.t } ?: return 0f; return hypot(e.x - s.x, e.y - s.y) / (e.t - s.t) } }

    private class Screen(override val width: Int = 1080, override val height: Int = 2400) : ScrollFinger.Pad {
        override val density = 3f; override val slop = 24f
        var t = 1000L
        private val jobs = ArrayList<Pair<Long, () -> Unit>>()
        val strokes = ArrayList<Stroke>()
        private var freeAt = 0L; private var sentX = 0f; private var sentY = 0f
        override fun now() = t
        override fun later(ms: Long, run: () -> Unit) { jobs += (t + ms) to run }
        override fun touch(x0: Float, y0: Float, x1: Float, y1: Float, ms: Long, first: Boolean, last: Boolean, done: (Boolean) -> Unit): Boolean {
            if (first) strokes += Stroke().apply { p += P(t, x0, y0) }
            val s = strokes.last()
            assertFalse("a lifted finger moves", s.up)
            if (!first) { assertEquals("the finger jumps", sentX, x0, 0.01f); assertEquals("the finger jumps", sentY, y0, 0.01f) }
            // Android plays a piece after the one before it and answers a little later.
            freeAt = maxOf(freeAt, t) + ms; sentX = x1; sentY = y1
            later(freeAt - t) { s.p += P(t, x1, y1); if (last) s.up = true }
            later(freeAt - t + 4) { done(true) }
            return true
        }
        fun run(ms: Long) { val end = t + ms; while (true) { val j = jobs.filter { it.first <= end }.minByOrNull { it.first } ?: break; jobs.remove(j); t = maxOf(t, j.first); j.second() }; t = end }
    }

    private val s = Screen(); private val f = ScrollFinger(s)
    private fun moves(n: Int, dy: Float, dx: Float = 0f, phase: Phase = Phase.MOVE, cx: Float = 540f, cy: Float = 1200f) = repeat(n) { f.feed(dx, dy, cx, cy, phase); s.run(8) }

    @Test fun theSlowestScrollIsNeverATap() {
        moves(6, -0.8f); f.feed(0f, 0f, 540f, 1200f, Phase.END); s.run(200)
        assertEquals(1, s.strokes.size)
        assertTrue("moved ${s.strokes[0].travel}", s.strokes[0].travel > s.slop)
        assertTrue(s.strokes[0].up)
    }

    @Test fun aTouchTooSmallToScrollTouchesNothing() {
        moves(1, -0.9f); f.feed(0f, 0f, 540f, 1200f, Phase.END); s.run(500)
        assertEquals(0, s.strokes.size)
    }

    @Test fun oneSwipeIsOneFingerThatGoesExactlyAsFar() {
        moves(40, -12f); f.feed(0f, 0f, 540f, 1200f, Phase.END); s.run(200)
        assertEquals(1, s.strokes.size)
        val extra = s.strokes[0].travel - s.slop - 480f
        assertTrue("off by $extra", extra > -2f && extra < 250f) // what is left over is the glide's start
        assertTrue("glides at ${s.strokes[0].exit}", s.strokes[0].exit > 1f)
    }

    @Test fun fingersLiftedMovingLeaveAtTheirOwnSpeed() {
        // 12 px every 8 ms is 1.5 px/ms: the touch lifts at that speed, so Android glides on as it would after a finger.
        moves(20, -12f); f.feed(0f, 0f, 540f, 1200f, Phase.END); s.run(300)
        assertEquals(1, s.strokes.size); assertTrue(s.strokes[0].up)
        val v = s.strokes[0].exit
        assertTrue("lifted at $v px/ms", v > 1.1f && v < 2.0f)
    }

    @Test fun aQuickShortScrollIsNotThrownFasterThanItWent() {
        moves(5, -20f); f.feed(0f, 0f, 540f, 1200f, Phase.END); s.run(300)
        val v = s.strokes[0].exit
        assertTrue("lifted at $v px/ms (it went 2.5)", v > 1.5f && v < 3.2f)
    }

    @Test fun movesHandedOverInAClumpDoNotThrowTheList() {
        // 1.5 px/ms, but the main thread was busy and got to the last ten moves at once: the speed comes from when
        // they arrived, so the lift is no faster than the fingers.
        repeat(10) { f.feed(0f, -12f, 540f, 1200f, Phase.MOVE); s.run(8) }
        val at = s.t
        s.run(80)
        for (k in 1..10) f.feed(0f, -12f, 540f, 1200f, Phase.MOVE, at = at + k * 8L)
        f.feed(0f, 0f, 540f, 1200f, Phase.END, at = at + 81)
        s.run(300)
        val p = s.strokes.last().p.takeLast(2)
        val v = hypot(p[1].x - p[0].x, p[1].y - p[0].y) / (p[1].t - p[0].t)
        assertTrue("lifted at $v px/ms (it went 1.5)", v > 1.0f && v < 2.0f)
    }

    @Test fun restingBeforeLiftingDoesNotGlide() {
        moves(30, -12f); s.run(400)
        assertTrue("the finger stays while the hand rests", f.down)
        f.feed(0f, 0f, 540f, 1200f, Phase.END); s.run(200)
        assertEquals(1, s.strokes.size); assertTrue(s.strokes[0].up)
        assertTrue("exit ${s.strokes[0].exit}", s.strokes[0].exit < 0.1f)
    }

    @Test fun theMacsOwnGlideIsIgnored() {
        moves(20, -12f); f.feed(0f, 0f, 540f, 1200f, Phase.END); s.run(100)
        moves(60, -10f, phase = Phase.GLIDE); s.run(200)
        assertEquals(1, s.strokes.size)
    }

    @Test fun aLongScrollTakesANewFingerWithoutFlinging() {
        moves(300, -14f); f.feed(0f, 0f, 540f, 1200f, Phase.END); s.run(400)
        assertTrue("${s.strokes.size} fingers", s.strokes.size in 2..6)
        for (k in s.strokes.dropLast(1)) assertTrue("a glide in the middle: ${k.exit}", k.exit < 0.3f)
        for (k in s.strokes) assertTrue(k.travel > s.slop)
        val far = s.strokes.sumOf { (it.travel - s.slop).toDouble() }
        assertTrue("went $far of 4200", far > 4000 && far < 4600)
    }

    @Test fun sendersWithoutPhasesLiftByThemselves() {
        moves(30, -10f, phase = Phase.UNKNOWN); s.run(300)
        assertFalse(f.down); assertEquals(1, s.strokes.size); assertTrue("exit ${s.strokes[0].exit}", s.strokes[0].exit < 0.1f)
    }

    @Test fun aWheelNotchScrollsOneStepWithoutFlinging() {
        f.feed(0f, -96f, 540f, 1200f, Phase.NOTCH); s.run(600)
        assertEquals(1, s.strokes.size)
        assertEquals(96f, s.strokes[0].travel - s.slop, 3f)
        assertTrue("exit ${s.strokes[0].exit}", s.strokes[0].exit < 0.1f)
    }

    @Test fun startsClearOfAndroidsOwnGestures() {
        // Near an edge but not against it: an ordinary scroll, nothing of Android's.
        moves(20, -12f, cx = 540f, cy = 2400f - 40 * 3); f.feed(0f, 0f, 540f, 2280f, Phase.END); s.run(200)
        assertTrue("home gesture at ${s.strokes[0].p[0].y}", s.strokes[0].p[0].y <= 2400 - 56 * 3)
        moves(20, 0f, dx = 12f, cx = 30f * 3); f.feed(0f, 0f, 90f, 1200f, Phase.END); s.run(200)
        assertTrue("back gesture at ${s.strokes[1].p[0].x}", s.strokes[1].p[0].x >= 40 * 3)
    }

    @Test fun againstAnEdgeItIsAndroidsGestureFromThatEdge() {
        // Pushed down onto the bottom and swiping up: from the very bottom (home, or recents with a pause).
        moves(20, -12f, cx = 540f, cy = 2399f); f.feed(0f, 0f, 540f, 2399f, Phase.END); s.run(200)
        assertTrue("home from ${s.strokes[0].p[0].y}", s.strokes[0].p[0].y >= 2400 - 3)
        // Against the left side and swiping right: back, from the very edge.
        moves(20, 0f, dx = 12f, cx = 0f); f.feed(0f, 0f, 0f, 1200f, Phase.END); s.run(200)
        assertTrue("back from ${s.strokes[1].p[0].x}", s.strokes[1].p[0].x <= 2f)
        // And from the right side, swiping left.
        moves(20, 0f, dx = -12f, cx = 1079f); f.feed(0f, 0f, 1079f, 1200f, Phase.END); s.run(200)
        assertTrue("back from ${s.strokes[2].p[0].x}", s.strokes[2].p[0].x >= 1080 - 3)
    }

    @Test fun aMouseWheelAgainstAnEdgeStillScrolls() {
        f.feed(0f, -96f, 540f, 2399f, Phase.NOTCH); s.run(600)
        assertTrue("wheel from ${s.strokes[0].p[0].y}", s.strokes[0].p[0].y <= 2400 - 56 * 3)
    }

    @Test fun aShakyHandStaysOnOneAxis() {
        repeat(40) { f.feed(if (it % 2 == 0) 1.5f else -1f, -12f, 540f, 1200f, Phase.MOVE); s.run(8) }
        f.feed(0f, 0f, 540f, 1200f, Phase.END); s.run(200)
        // Only the 1 px steps that keep the finger down (Android cancels on sub-pixel ones), never the hand's shake.
        assertTrue(s.strokes[0].p.all { abs(it.x - 540f) <= 1.01f })
    }

    @Test fun windowsTextKeys() {
        assertEquals(listOf(Hid.Z to (Mods.CTRL or Mods.SHIFT)), TextKeys.fromPc(Hid.Y, Mods.CTRL))
        for ((h, m) in listOf(Hid.BACKSPACE to Mods.CTRL, Hid.LEFT to Mods.CTRL, Hid.HOME to 0, Hid.Z to Mods.CTRL, Hid.Y to 0)) assertNull(TextKeys.fromPc(h, m))
    }

    @Test fun macTextKeys() {
        assertEquals(listOf(Hid.BACKSPACE to Mods.CTRL), TextKeys.fromMac(Hid.BACKSPACE, Mods.ALT))
        assertEquals(listOf(Hid.HOME to Mods.SHIFT, Hid.BACKSPACE to 0), TextKeys.fromMac(Hid.BACKSPACE, Mods.GUI))
        assertEquals(listOf(Hid.HOME to Mods.SHIFT), TextKeys.fromMac(Hid.LEFT, Mods.GUI or Mods.SHIFT))
        assertNull("plain Delete deletes", TextKeys.fromMac(Hid.BACKSPACE, 0))
        assertNull("Windows' Ctrl+Left already is Android's", TextKeys.fromMac(Hid.LEFT, Mods.CTRL))
    }

    @Test fun aSidewaysSwipeStartsUnderTheCursor() {
        // A screenshot's thumbnail in the lower left: swiped left to dismiss, the finger must go down on it.
        moves(10, 0f, dx = -12f, cx = 200f, cy = 2000f); f.feed(0f, 0f, 200f, 2000f, Phase.END); s.run(300)
        assertEquals(200f, s.strokes[0].p.first().x, 1f)
    }

    @Test fun aSidewaysSwipeThatReachesTheSideFlicksOffIt() {
        // A home screen page turned from the right part of the screen: the finger runs out of room, and lifts moving.
        moves(30, 0f, dx = 20f, cx = 810f, cy = 1200f); f.feed(0f, 0f, 810f, 1200f, Phase.END); s.run(400)
        assertEquals("one finger, no second one to catch the page", 1, s.strokes.size)
        assertTrue(s.strokes[0].up)
        val p = s.strokes[0].p.takeLast(2)
        val v = hypot(p[1].x - p[0].x, p[1].y - p[0].y) / maxOf(1L, p[1].t - p[0].t)
        assertTrue("left the side at $v px/ms: ${s.strokes[0].p.takeLast(5)}", v > 1f)
    }
}
