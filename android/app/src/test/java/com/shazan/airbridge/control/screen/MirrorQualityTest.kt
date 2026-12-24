package com.shazan.airbridge.control.screen

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class MirrorQualityTest {
    @Test fun autoAsksForTheScreensOwnPixels() = assertEquals(2400 to 1080, MirrorQuality.fit(2400, 1080, "auto"))

    @Test fun aResolutionKeepsTheShape() {
        val (w, h) = MirrorQuality.fit(2400, 1080, "720p")
        assertTrue(w <= 1280 && h <= 720)
        assertEquals(2400.0 / 1080, w.toDouble() / h, 0.02)
        assertEquals(800 to 600, MirrorQuality.fit(800, 600, "1080p"))
    }

    @Test fun autoFrameRateIsTheDisplaysUpTo120() {
        assertEquals(120, MirrorQuality.fps(0, 120))
        assertEquals(120, MirrorQuality.fps(0, 144))
        assertEquals(60, MirrorQuality.fps(0, 0))
        assertEquals(30, MirrorQuality.fps(30, 120))
    }

    @Test fun bitrateFollowsSizeAndRate() {
        assertEquals(30_000_000, MirrorQuality.bitrate(1920, 1080, 60))
        assertEquals(60_000_000, MirrorQuality.bitrate(1920, 1080, 120))
        assertEquals(4_000_000, MirrorQuality.bitrate(854, 480, 30))
    }

    @Test fun unknownStoredValuesMeanAuto() {
        assertEquals("auto", MirrorQuality.resolution("8k"))
        assertEquals(0, MirrorQuality.rate(75))
    }
}
