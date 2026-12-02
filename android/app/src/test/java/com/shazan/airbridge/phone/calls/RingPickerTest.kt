package com.shazan.airbridge.phone.calls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RingPickerTest {
    private fun c(wants: Boolean, input: Long?, near: Boolean = false) = RingPicker.Claim(wants, input, near)

    @Test fun theComputerInUseRings() {
        val p = RingPicker()
        p.claim("c1", "mac", c(true, 40_000, near = true), 0)
        assertEquals("mac", p.winner)
        assertTrue(p.claim("c1", "pc", c(true, 1_200), 100))
        assertEquals("the one typed on just now wins over the nearer one", "pc", p.winner)
    }

    @Test fun onlyOneEvenIfBothAreInUse() {
        val p = RingPicker()
        p.claim("c1", "mac", c(true, 3_000), 0)
        p.claim("c1", "pc", c(true, 800), 10)
        assertEquals("pc", p.winner)
        assertEquals(setOf("mac", "pc"), p.claimants())
    }

    @Test fun idleComputersFallBackToNearest() {
        val p = RingPicker()
        p.claim("c1", "mac", c(true, 50_000), 0)
        p.claim("c1", "pc", c(true, 50_000, near = true), 0)
        assertEquals("pc", p.winner)
    }

    @Test fun nobodyWantsIt() {
        val p = RingPicker()
        p.claim("c1", "mac", c(false, 2_000), 0)
        assertNull(p.winner)
    }

    @Test fun movesOnlyEarly() {
        val p = RingPicker()
        p.claim("c1", "mac", c(true, 5_000), 0)
        p.claim("c1", "pc", c(false, null), 0)
        assertEquals("mac", p.winner)
        p.claim("c1", "pc", c(true, 100), 5_000)
        assertEquals("after 3 s the ringing one keeps it", "mac", p.winner)
        assertTrue(p.claim("c1", "mac", c(false, 5_000), 6_000))
        assertNull("it withdrew late: nobody starts", p.winner)
    }

    @Test fun withdrawEarlyHandsOver() {
        val p = RingPicker()
        p.claim("c1", "mac", c(true, 1_000), 0)
        p.claim("c1", "pc", c(true, 20_000), 0)
        p.claim("c1", "mac", c(false, 1_000), 1_000)
        assertEquals("pc", p.winner)
        assertTrue(p.gone("pc", 1_500))
        assertNull(p.winner)
    }

    @Test fun aNewCallStartsOver() {
        val p = RingPicker()
        p.claim("c1", "mac", c(true, 1_000), 0)
        p.claim("c2", "pc", c(true, 9_000), 60_000)
        assertEquals("pc", p.winner)
        assertEquals(setOf("pc"), p.claimants())
        assertFalse(p.isCall("c1"))
    }
}
