package com.shazan.airbridge.control.screen

/**
 * Smooth playback of a streamed screen: each decoded frame is shown at its own moment on the display's refresh instead
 * of the instant it arrives, so Wi-Fi's uneven delivery doesn't become judder. It learns the offset between the
 * source's clock (frame `pts`) and this phone's clock from arrivals: down at once when frames come early, up slowly when
 * the network gets slower, plus a small playout delay (about 1.5 frames at 60 fps). Pure, tested.
 */
class FramePacer(private val delayNs: Long = 25_000_000L) {
    /** arrival − pts, in ns; Long.MIN_VALUE until the first frame. */
    private var base = Long.MIN_VALUE

    /** A frame arrived: `ptsUs` from the source, `arrivalNs` on [System.nanoTime]. */
    fun arrived(ptsUs: Long, arrivalNs: Long) {
        val d = arrivalNs - ptsUs * 1000
        base = when {
            base == Long.MIN_VALUE || d < base -> d // earlier than expected: less delay is enough
            else -> base + (d - base) / 32          // later: follow slowly, so one late frame doesn't add delay
        }
        // A source clock jump (new stream, a phone that slept) leaves the old offset far off: start over.
        if (d - base > 500_000_000L) base = d
    }

    /** When to show the frame `ptsUs`, on [System.nanoTime]; 0 before any frame arrived. */
    fun showAt(ptsUs: Long): Long = if (base == Long.MIN_VALUE) 0 else ptsUs * 1000 + base + delayNs

    fun reset() { base = Long.MIN_VALUE }
}
