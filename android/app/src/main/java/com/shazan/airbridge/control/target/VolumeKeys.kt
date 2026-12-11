package com.shazan.airbridge.control.target

import android.app.Dialog
import android.content.Context
import android.media.AudioManager
import android.os.SystemClock
import android.util.Log
import android.view.ContextThemeWrapper
import android.view.KeyEvent

/**
 * A computer's volume keys as the phone's own volume buttons (#7).
 *
 * Volume changes an app asks for (`setStreamVolume`, `adjustStreamVolume`, `adjustSuggestedStreamVolume`, even
 * `cmd media_session volume`) are dropped without a word on some phones: on the vivo V2404 (Android 15) they stopped
 * working minutes after AirBridge went to the background, and other vivo phones ignore them even in front. Android's
 * "background audio hardening" (Android 17 everywhere, earlier on some makers' builds) drops the same calls from an
 * app in the background. Only real volume key presses keep working there.
 *
 * A volume key that no app uses is handed on by Android's own window code (PhoneWindow) to the media session service
 * "as the system" (`dispatchVolumeKeyEventAsSystemService`): the change is made the way a hardware key's is, on the
 * stream the keys would change (the call during a call, the ringer while ringing, media otherwise), with the system's
 * own volume slider. A window of AirBridge's own (an unshown dialog's) takes the key the same way, so the press goes
 * that path instead of an app call. If the level didn't move (an older or unusual build), the caller falls back to
 * setting it directly.
 */
object VolumeKeys {
    private const val TAG = "AirBridgeVolume"
    private var dialog: Dialog? = null

    private val streams = intArrayOf(AudioManager.STREAM_MUSIC, AudioManager.STREAM_VOICE_CALL, AudioManager.STREAM_RING, AudioManager.STREAM_NOTIFICATION)

    /** The levels and mutes the keys can change, to tell whether a press did anything. */
    fun snapshot(am: AudioManager): List<Pair<Int, Boolean>> = streams.map { s ->
        (try { am.getStreamVolume(s) } catch (_: Throwable) { -1 }) to (try { am.isStreamMute(s) } catch (_: Throwable) { false })
    }

    /** A press would change nothing anyway: the active stream is already at the end it moves towards. */
    fun atLimit(am: AudioManager, keyCode: Int): Boolean {
        val s = when (am.mode) {
            AudioManager.MODE_IN_CALL, AudioManager.MODE_IN_COMMUNICATION -> AudioManager.STREAM_VOICE_CALL
            AudioManager.MODE_RINGTONE -> AudioManager.STREAM_RING
            else -> AudioManager.STREAM_MUSIC
        }
        val v = am.getStreamVolume(s)
        return when (keyCode) {
            KeyEvent.KEYCODE_VOLUME_UP -> v >= am.getStreamMaxVolume(s)
            KeyEvent.KEYCODE_VOLUME_DOWN -> v <= (if (android.os.Build.VERSION.SDK_INT >= 28) am.getStreamMinVolume(s) else 0)
            else -> false
        }
    }

    /** One press of the key (down and up) through a window's fallback key handling. False when it couldn't be sent. */
    fun press(ctx: Context, keyCode: Int): Boolean = try {
        val d = dialog ?: Dialog(ContextThemeWrapper(ctx, android.R.style.Theme_DeviceDefault)).also { dialog = it }
        val decor = d.window?.decorView ?: throw IllegalStateException("no window")
        val now = SystemClock.uptimeMillis()
        decor.dispatchKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_DOWN, keyCode, 0))
        decor.dispatchKeyEvent(KeyEvent(now, SystemClock.uptimeMillis(), KeyEvent.ACTION_UP, keyCode, 0))
        true
    } catch (t: Throwable) {
        Log.w(TAG, "volume key through the window failed: $t")
        dialog = null
        false
    }
}
