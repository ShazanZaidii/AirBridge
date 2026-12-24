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
    private val sender by lazy { android.os.HandlerThread("debug-ptr").apply { start() } }
    private const val TAG = "AirBridge.DebugSend"
    const val ACTION = "com.shazan.airbridge.DEBUG_SEND"
    const val ACTION_TCP = "com.shazan.airbridge.DEBUG_TCP"
    const val ACTION_VOLUME = "com.shazan.airbridge.DEBUG_VOLUME"
    /** Debug builds: plays pointer messages as if a connected device sent them. Extra "seq": lines "DELAY_MS JSON", the
     *  delay counted from the line before ("0 {\"t\":\"ptr_abs\",\"x\":0.5,\"y\":0.5}"). For drag and hold tests. */
    const val ACTION_PTR = "com.shazan.airbridge.DEBUG_PTR"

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
        val ptr = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                val peer = i.getStringExtra("from") ?: ConnectionHub.readySessions().firstOrNull()?.peerId ?: return
                // From a thread of its own, as messages from the network come: the main thread may be busy drawing.
                val h = android.os.Handler(sender.looper)
                var at = 0L
                for (line in (i.getStringExtra("seq") ?: return).split("\n", ";").map { it.trim() }.filter { it.isNotEmpty() }) {
                    val sp = line.indexOf(' ')
                    at += line.substring(0, sp).toLong()
                    val msg = org.json.JSONObject(line.substring(sp + 1))
                    h.postDelayed({ com.shazan.airbridge.connection.PeerBus.controlHandler?.invoke(peer, msg) }, at)
                }
                Log.i(TAG, "playing pointer script for $peer over $at ms")
            }
        }
        ContextCompat.registerReceiver(ctx, ptr, IntentFilter(ACTION_PTR), ContextCompat.RECEIVER_EXPORTED)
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
