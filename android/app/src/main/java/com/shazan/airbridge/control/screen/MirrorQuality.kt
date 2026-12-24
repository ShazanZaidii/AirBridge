package com.shazan.airbridge.control.screen

import android.content.SharedPreferences
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * How sharp and how smooth a shown screen is (protocol.md §8.7 `mirror_start`), chosen in Screen mode's picture menu and
 * kept for every computer. Auto: as sharp as the screen shows it, as smooth as this phone's display (up to 120 a second).
 * A lower choice helps a slow Wi-Fi. The same rules as the computers' MirrorQuality.
 */
object MirrorQuality {
    val RESOLUTIONS = listOf("auto", "1080p", "720p", "480p")
    /** The standard rates to choose from; 0 is Auto. */
    val RATES = listOf(0, 120, 60, 30)
    private const val KEY_RES = "mirror_resolution"
    private const val KEY_FPS = "mirror_fps"

    data class Choice(val resolution: String = "auto", val fps: Int = 0)

    private val _choice = MutableStateFlow(Choice())
    val choice: StateFlow<Choice> = _choice

    fun load(prefs: SharedPreferences) {
        _choice.value = Choice(resolution(prefs.getString(KEY_RES, null)), rate(prefs.getInt(KEY_FPS, 0)))
    }

    fun set(prefs: SharedPreferences, c: Choice) {
        val clean = Choice(resolution(c.resolution), rate(c.fps))
        prefs.edit().putString(KEY_RES, clean.resolution).putInt(KEY_FPS, clean.fps).apply()
        _choice.value = clean
    }

    fun resolution(r: String?): String = if (r in RESOLUTIONS) r!! else "auto"
    fun rate(r: Int): Int = if (r in RATES) r else 0

    /** The long and short side a resolution may have at most; null for Auto. */
    fun bounds(r: String): Pair<Int, Int>? = when (r) {
        "1080p" -> 1920 to 1080
        "720p" -> 1280 to 720
        "480p" -> 854 to 480
        else -> null
    }

    /** `w×h` (the picture's pixels here) made no larger than the resolution, keeping its shape. */
    fun fit(w: Int, h: Int, r: String): Pair<Int, Int> {
        val (long, short) = bounds(r) ?: return w to h
        if (w <= 0 || h <= 0) return w to h
        val k = minOf(1.0, long.toDouble() / maxOf(w, h), short.toDouble() / minOf(w, h))
        return ((w * k).toInt() and 1.inv()) to ((h * k).toInt() and 1.inv())
    }

    /** Pictures a second to ask for: the chosen rate, or Auto's, the display's own (60, or 120 on a faster one). */
    fun fps(chosen: Int, displayHz: Int): Int = if (chosen > 0) chosen else (if (displayHz > 1) displayHz else 60).coerceIn(30, 120)

    /** The bitrate to allow: 30 Mbit/s for a 1080p-sized picture at 60 a second, more for smoother, less for smaller. */
    fun bitrate(w: Int, h: Int, fps: Int): Int {
        val pixels = minOf(1.0, w.toDouble() * h / (1920.0 * 1080.0))
        return (30_000_000 * pixels * fps / 60).coerceIn(4_000_000.0, 60_000_000.0).toInt()
    }
}
