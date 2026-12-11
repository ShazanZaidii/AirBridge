package com.shazan.airbridge.debug

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.util.Log
import androidx.core.content.ContextCompat
import com.shazan.airbridge.connection.ConnectionHub
import java.io.File

/**
 * Debug builds only (registered when BuildConfig.DEBUG): start a file send from the command line, the same way the share
 * sheet does, to measure transfer speed.
 *   adb shell am broadcast -a com.shazan.airbridge.DEBUG_SEND --es path <file in this app's external files dir> [--es to <peer id>]
 * and a raw TCP upload from memory over [conns] parallel sockets (to tools on the computer that count the bytes):
 *   adb shell am broadcast -a com.shazan.airbridge.DEBUG_TCP --es host <ip> --ei port <first port> --ei conns 2 --ei mb 400
 * and one volume step, as a computer's volume key does it (key) or as an app call (direct), for #7:
 *   adb shell am broadcast -a com.shazan.airbridge.DEBUG_VOLUME --es how key|direct|stop --es dir up|down
 */
object DebugSend {
    private const val TAG = "AirBridge.DebugSend"
    const val ACTION = "com.shazan.airbridge.DEBUG_SEND"
    const val ACTION_TCP = "com.shazan.airbridge.DEBUG_TCP"
    const val ACTION_VOLUME = "com.shazan.airbridge.DEBUG_VOLUME"

    fun register(ctx: Context) {
        val r = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                val path = i.getStringExtra("path") ?: return
                val s = i.getStringExtra("to")?.let { ConnectionHub.readySession(it) } ?: ConnectionHub.readySessions().firstOrNull()
                if (s == null) { Log.w(TAG, "no connected device"); return }
                Log.i(TAG, "sending $path (${File(path).length()} bytes)")
                s.xfer.send(listOf(Uri.fromFile(File(path))))
            }
        }
        ContextCompat.registerReceiver(ctx, r, IntentFilter(ACTION), ContextCompat.RECEIVER_EXPORTED)
        val tcp = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                val host = i.getStringExtra("host") ?: return
                val port = i.getIntExtra("port", 5001)
                val conns = i.getIntExtra("conns", 1).coerceIn(1, 8)
                val mb = i.getIntExtra("mb", 400)
                Thread({ tcpUpload(host, port, conns, mb) }, "airbridge-debug-tcp").start()
            }
        }
        ContextCompat.registerReceiver(ctx, tcp, IntentFilter(ACTION_TCP), ContextCompat.RECEIVER_EXPORTED)
        val vol = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                if (i.getStringExtra("how") == "stop") {
                    // No foreground service any more: what Android's audio hardening checks for.
                    c.stopService(Intent(c, com.shazan.airbridge.app.AirBridgeService::class.java))
                    return
                }
                val am = c.getSystemService(Context.AUDIO_SERVICE) as android.media.AudioManager
                val up = i.getStringExtra("dir") != "down"
                val before = am.getStreamVolume(android.media.AudioManager.STREAM_MUSIC)
                if (i.getStringExtra("how") == "direct") {
                    am.setStreamVolume(android.media.AudioManager.STREAM_MUSIC, before + if (up) 1 else -1, 0)
                } else {
                    com.shazan.airbridge.control.target.VolumeKeys.press(c, if (up) android.view.KeyEvent.KEYCODE_VOLUME_UP else android.view.KeyEvent.KEYCODE_VOLUME_DOWN)
                }
                android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({
                    Log.i(TAG, "volume ${i.getStringExtra("how")}: music $before -> ${am.getStreamVolume(android.media.AudioManager.STREAM_MUSIC)}")
                }, 400)
            }
        }
        ContextCompat.registerReceiver(ctx, vol, IntentFilter(ACTION_VOLUME), ContextCompat.RECEIVER_EXPORTED)
        // §16 test: --es allow true|false sets the switch; otherwise logs the lock state and runs one request.
        val unlock = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                val U = com.shazan.airbridge.phone.unlock.PhoneUnlock
                i.getStringExtra("allow")?.let { U.setAllowed(c, it == "true"); Log.i(TAG, "unlock allowed=$it"); return }
                val l = U.read(c)
                val en = com.shazan.airbridge.phone.unlock.UnlockVault.has(c, com.shazan.airbridge.phone.unlock.UnlockVault.Slot.SCREEN)
                Log.i(TAG, "unlock state $l enrolled=$en plan=${U.plan(U.allowed(c), en, l)}")
                if (i.getStringExtra("go") == "1") U.onMessage("debug", org.json.JSONObject().put("t", "unlock_request").put("id", "dbg"))
            }
        }
        ContextCompat.registerReceiver(ctx, unlock, IntentFilter("com.shazan.airbridge.DEBUG_UNLOCK"), ContextCompat.RECEIVER_EXPORTED)

        // §16 feasibility: does the keyguard pattern view accept an accessibility gesture?
        // am broadcast -a com.shazan.airbridge.DEBUG_PATTERN --es pts "x1,y1;x2,y2;x3,y3"
        val pat = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                val pts = (i.getStringExtra("pts") ?: "270,1100;540,1100;810,1100").split(";").map {
                    val (x, y) = it.split(","); x.trim().toFloat() to y.trim().toFloat()
                }
                com.shazan.airbridge.control.accessibility.ControlAccessibilityService.debugStroke(pts) { r ->
                    Log.i(TAG, "pattern gesture: $r")
                }
            }
        }
        ContextCompat.registerReceiver(ctx, pat, IntentFilter("com.shazan.airbridge.DEBUG_PATTERN"), ContextCompat.RECEIVER_EXPORTED)

        // §16: can the (screen-reading) typing service see the keyguard grid at runtime?
        // am broadcast -a com.shazan.airbridge.DEBUG_FINDPATTERN
        val find = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                com.shazan.airbridge.control.accessibility.TypingAccessibilityService.debugFindPattern { r ->
                    Log.i(TAG, "findpattern: $r")
                }
            }
        }
        ContextCompat.registerReceiver(ctx, find, IntentFilter("com.shazan.airbridge.DEBUG_FINDPATTERN"), ContextCompat.RECEIVER_EXPORTED)

        // §16: enrol a pattern into the vault. am broadcast -a com.shazan.airbridge.DEBUG_ENROLL --es seq "1,2,4,5,7,3"
        val enroll = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                val seq = (i.getStringExtra("seq") ?: "1,2,4,5,7,3").split(",").mapNotNull { it.trim().toIntOrNull() }
                val ok = com.shazan.airbridge.phone.unlock.UnlockVault.set(c,
                    com.shazan.airbridge.phone.unlock.UnlockVault.Slot.SCREEN,
                    com.shazan.airbridge.phone.unlock.UnlockVault.Cred(com.shazan.airbridge.phone.unlock.UnlockVault.Kind.PATTERN, seq))
                Log.i(TAG, "enroll pattern $seq -> $ok")
            }
        }
        ContextCompat.registerReceiver(ctx, enroll, IntentFilter("com.shazan.airbridge.DEBUG_ENROLL"), ContextCompat.RECEIVER_EXPORTED)

        // §16: run the real driver on the enrolled screen credential. am broadcast -a com.shazan.airbridge.DEBUG_REPLAY
        val replay = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                val cred = com.shazan.airbridge.phone.unlock.UnlockVault.get(c, com.shazan.airbridge.phone.unlock.UnlockVault.Slot.SCREEN)
                if (cred == null) { Log.i(TAG, "replay: no credential enrolled"); return }
                com.shazan.airbridge.phone.unlock.UnlockDriver.openLockScreen(c, cred) { r ->
                    Log.i(TAG, "replay result: ok=${r.ok} reason=${r.reason}")
                }
            }
        }
        ContextCompat.registerReceiver(ctx, replay, IntentFilter("com.shazan.airbridge.DEBUG_REPLAY"), ContextCompat.RECEIVER_EXPORTED)

        // §16: enrol an app-lock PIN. am broadcast -a com.shazan.airbridge.DEBUG_ENROLL_APP --es pin "1234"
        val enrollApp = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                val pin = i.getStringExtra("pin") ?: "0000"
                val ok = com.shazan.airbridge.phone.unlock.UnlockVault.set(c,
                    com.shazan.airbridge.phone.unlock.UnlockVault.Slot.APPS,
                    com.shazan.airbridge.phone.unlock.UnlockVault.Cred(com.shazan.airbridge.phone.unlock.UnlockVault.Kind.PIN, secret = pin))
                Log.i(TAG, "enroll app pin(len=${pin.length}) -> $ok")
            }
        }
        ContextCompat.registerReceiver(ctx, enrollApp, IntentFilter("com.shazan.airbridge.DEBUG_ENROLL_APP"), ContextCompat.RECEIVER_EXPORTED)

        // §16: run the app-lock driver (the app-lock screen must be in front). am broadcast -a com.shazan.airbridge.DEBUG_REPLAY_APP
        val replayApp = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                Log.i(TAG, "appLock inFront=${com.shazan.airbridge.phone.unlock.AppLockWatch.inFront()}")
                val cred = com.shazan.airbridge.phone.unlock.UnlockVault.get(c, com.shazan.airbridge.phone.unlock.UnlockVault.Slot.APPS)
                if (cred == null) { Log.i(TAG, "replay app: no app credential enrolled"); return }
                com.shazan.airbridge.phone.unlock.UnlockDriver.openAppLock(c, cred) { r ->
                    Log.i(TAG, "replay app result: ok=${r.ok} reason=${r.reason}")
                }
            }
        }
        ContextCompat.registerReceiver(ctx, replayApp, IntentFilter("com.shazan.airbridge.DEBUG_REPLAY_APP"), ContextCompat.RECEIVER_EXPORTED)

        // §16: start a calibration watcher. am broadcast -a com.shazan.airbridge.DEBUG_CALIB --es kind app|screen
        val calib = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                val sc = com.shazan.airbridge.phone.unlock.UnlockCalibration.Kind.SCREEN
                val ap = com.shazan.airbridge.phone.unlock.UnlockCalibration.Kind.APPS
                val kinds = when (i.getStringExtra("kind")) {
                    "screen" -> setOf(sc); "app" -> setOf(ap); else -> setOf(sc, ap)
                }
                com.shazan.airbridge.phone.unlock.UnlockCalibration.start(c, kinds)
                Log.i(TAG, "calibration started: $kinds")
            }
        }
        ContextCompat.registerReceiver(ctx, calib, IntentFilter("com.shazan.airbridge.DEBUG_CALIB"), ContextCompat.RECEIVER_EXPORTED)
    }

    private fun tcpUpload(host: String, port: Int, conns: Int, mb: Int) {
        val buf = ByteArray(1 shl 20)
        val per = mb / conns
        val t0 = System.nanoTime()
        val threads = (0 until conns).map { k ->
            Thread {
                try {
                    java.net.Socket().use { s ->
                        s.tcpNoDelay = true
                        s.connect(java.net.InetSocketAddress(host, port + k), 3000)
                        val out = s.getOutputStream()
                        repeat(per) { out.write(buf) }
                        out.flush()
                    }
                } catch (e: Exception) { Log.w(TAG, "tcp $k: ${e.message}") }
            }.apply { start() }
        }
        threads.forEach { it.join() }
        val secs = (System.nanoTime() - t0) / 1e9
        Log.i(TAG, String.format(java.util.Locale.US, "tcp upload %d conn: %d MiB in %.2f s = %.1f MiB/s", conns, per * conns, secs, per * conns / secs))
    }
}
