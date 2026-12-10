package com.shazan.airbridge.control.screen

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class FramePacerTest {
    private val frame = 16_667L // µs at 60 fps

    @Test fun jitteryArrivalsAreShownEvenlySpaced() {
        val p = FramePacer(delayNs = 25_000_000)
        // Arrivals wobble by up to 8 ms around a 40 ms network delay.
        val wobble = longArrayOf(0, 8, 2, 7, 1, 6, 0, 8)
        for (i in wobble.indices) p.arrived(i * frame, i * frame * 1000 + 40_000_000 + wobble[i] * 1_000_000)
        val times = (0 until 8).map { p.showAt(it * frame) }
        val gaps = times.zipWithNext { a, b -> b - a }
        assertTrue("every gap is one frame: $gaps", gaps.all { it == frame * 1000 })
        assertTrue("shown after it arrived", times.last() >= 7 * frame * 1000 + 40_000_000 + 8_000_000)
    }

    @Test fun earlyFramesLowerTheDelayAtOnceLateOnesSlowly() {
        val p = FramePacer(delayNs = 0)
        p.arrived(0, 50_000_000)
        assertEquals(50_000_000, p.showAt(0))
        p.arrived(frame, frame * 1000 + 30_000_000) // came earlier: 30 ms is enough
        assertEquals(frame * 1000 + 30_000_000, p.showAt(frame))
        p.arrived(2 * frame, 2 * frame * 1000 + 62_000_000) // one late frame: the offset barely moves
        assertTrue(p.showAt(2 * frame) - 2 * frame * 1000 < 32_000_000)
    }

    @Test fun aClockJumpStartsOver() {
        val p = FramePacer(delayNs = 0)
        p.arrived(0, 10_000_000)
        p.arrived(frame, 5_000_000_000)
        assertEquals(5_000_000_000, p.showAt(frame))
    }
}
