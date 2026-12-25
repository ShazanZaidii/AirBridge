package com.shazan.airbridge.update

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import android.provider.Settings
import android.util.Log
import androidx.core.content.IntentCompat
import androidx.core.net.toUri
import com.shazan.airbridge.BuildConfig
import com.shazan.airbridge.R
import com.shazan.airbridge.connection.ConnectionHub
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * New versions without leaving the app: looks once per start, says so in a small card, and on "Update" downloads, checks and hands the
 * file to Android's installer. One request to GitHub, nothing about this phone in it, and a switch in Settings.
 * Not in the Play build: there Google Play updates the app.
 */
object Updater {
    sealed interface State {
        data object None : State
        data class Ready(val version: String, val notes: String, val size: Long) : State
        data class Loading(val version: String, val part: Float) : State
        data class Installing(val version: String) : State
        data class Failed(val version: String, val why: String) : State
    }

    private const val TAG = "AirBridge.Update"
    private const val PREF = "UPDATE_CHECK"
    private const val HOME = "https://raw.githubusercontent.com/ShazanZaidii/AirBridge/updates/"
    private val ctx get() = ConnectionHub.app
    private val prefs get() = ctx.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val _state = MutableStateFlow<State>(State.None)
    val state: StateFlow<State> = _state
    private var found: UpdateList.Release? = null
    private var job: Job? = null
    /** When it last looked (elapsed time; 0 = not yet, or the last try failed). */
    @Volatile private var lastLook = 0L
    /** "Not now" for this version: not offered again until the next start. */
    private var dismissed: String? = null
    /** The service keeps the app running for days: it looks again when the app is opened, at most this often. */
    private const val AGAIN_MS = 3 * 60 * 60 * 1000L

    var on: Boolean
        get() = prefs.getBoolean(PREF, true)
        set(v) { prefs.edit().putBoolean(PREF, v).apply(); if (!v) _state.value = State.None else { lastLook = 0L; look() } }

    /** Test builds carry another signature, so a release can't be installed over them: they look only where a test says. */
    private val home: String? get() = if (BuildConfig.DEBUG) prefs.getString("UPDATE_TEST_URL", null) else HOME

    /** The newer version in the signed list, or null when this one is the newest. Throws when the list can't be read or isn't ours. */
    private fun find(from: String): UpdateList.Release? {
        val list = read(from + "updates.json"); val signature = String(read(from + "updates.json.sig"))
        if (!UpdateList.genuine(list, signature)) { Log.w(TAG, "the list of versions is not signed by AirBridge: ignored"); throw java.io.IOException("not signed") }
        return UpdateList.newer(list, "android", BuildConfig.VERSION_NAME)
    }

    /** When the app is opened, at most every few hours. Quiet when there is nothing new or no internet. */
    fun look() {
        val from = home ?: return
        if (!on) return
        val now = android.os.SystemClock.elapsedRealtime()
        if (lastLook != 0L && now - lastLook < AGAIN_MS) return
        lastLook = now
        scope.launch {
            try {
                found = find(from)
                found?.takeIf { it.version != dismissed }?.let { r -> if (_state.value !is State.Loading && _state.value !is State.Installing) _state.value = State.Ready(r.version, r.notes, r.size) }
            } catch (e: Exception) { lastLook = 0L; Log.i(TAG, "no answer: ${e.javaClass.simpleName}") }
        }
    }

    /** What "Check for updates" in Settings found, for the line under it. */
    sealed interface Checked {
        data object Idle : Checked
        data object Looking : Checked
        data object Latest : Checked
        data object NoAnswer : Checked
        data class Found(val version: String) : Checked
    }
    private val _checked = MutableStateFlow<Checked>(Checked.Idle)
    val checked: StateFlow<Checked> = _checked
    /** A test build has nowhere to look (see [home]), so Settings has no "Check for updates" there. */
    val canCheck: Boolean get() = home != null

    /** Looks now, also with the switch off and after "Not now". A new version shows as the card on top of the devices. */
    fun check() {
        val from = home ?: return
        if (_checked.value == Checked.Looking || _state.value is State.Loading || _state.value is State.Installing) return
        _checked.value = Checked.Looking
        scope.launch {
            _checked.value = try {
                val r = find(from)
                lastLook = android.os.SystemClock.elapsedRealtime()
                if (r == null) Checked.Latest else {
                    if (_state.value !is State.Loading && _state.value !is State.Installing) { found = r; dismissed = null; _state.value = State.Ready(r.version, r.notes, r.size) }
                    Checked.Found(r.version)
                }
            } catch (e: Exception) { Log.i(TAG, "no answer: ${e.javaClass.simpleName}"); Checked.NoAnswer }
        }
    }

    /** Until the next start. */
    fun later() { job?.cancel(); dismissed = found?.version; _state.value = State.None }

    fun update() {
        val r = found ?: return
        if (!ctx.packageManager.canRequestPackageInstalls()) {
            ctx.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, "package:${ctx.packageName}".toUri()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            return
        }
        if (job?.isActive == true) return
        job = scope.launch {
            try {
                val file = File(ctx.cacheDir, "update.apk")
                if (!(file.length() == r.size && hash(file) == r.sha256)) download(r, file)
                _state.value = State.Installing(r.version)
                install(file)
            } catch (e: kotlinx.coroutines.CancellationException) { throw e }
            catch (e: Exception) { Log.w(TAG, "update", e); fail(ctx.getString(if (e is WrongFile) R.string.upd_wrong else R.string.upd_no_net)) }
        }
    }

    private class WrongFile : Exception()

    private fun CoroutineScope.download(r: UpdateList.Release, file: File) {
        _state.value = State.Loading(r.version, 0f)
        val c = open(r.url)
        val sum = MessageDigest.getInstance("SHA-256")
        var done = 0L
        c.inputStream.use { i -> file.outputStream().use { o ->
            val b = ByteArray(1 shl 16)
            while (isActive) {
                val n = i.read(b); if (n < 0) break
                done += n
                if (done > r.size) throw WrongFile()
                o.write(b, 0, n); sum.update(b, 0, n)
                _state.value = State.Loading(r.version, done.toFloat() / r.size)
            }
        } }
        if (!isActive) throw kotlinx.coroutines.CancellationException()
        if (done != r.size || hex(sum.digest()) != r.sha256) { file.delete(); throw WrongFile() }
    }

    private fun install(file: File) {
        val pi = ctx.packageManager.packageInstaller
        pi.mySessions.forEach { try { pi.abandonSession(it.sessionId) } catch (_: Exception) {} }
        val p = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(ctx.packageName); setSize(file.length())
            if (Build.VERSION.SDK_INT >= 31) setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        }
        pi.openSession(pi.createSession(p)).use { s ->
            s.openWrite("base.apk", 0, file.length()).use { o -> file.inputStream().use { it.copyTo(o) }; s.fsync(o) }
            val back = PendingIntent.getBroadcast(ctx, 0, Intent(ctx, UpdateReceiver::class.java),
                PendingIntent.FLAG_UPDATE_CURRENT or if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
            s.commit(back.intentSender)
        }
    }

    internal fun answer(i: Intent) {
        when (val code = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION ->
                IntentCompat.getParcelableExtra(i, Intent.EXTRA_INTENT, Intent::class.java)?.let { ctx.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            PackageInstaller.STATUS_SUCCESS -> File(ctx.cacheDir, "update.apk").delete()
            PackageInstaller.STATUS_FAILURE_ABORTED -> found?.let { _state.value = State.Ready(it.version, it.notes, it.size) }
            else -> {
                Log.w(TAG, "installer: $code ${i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)}")
                fail(ctx.getString(if (code == PackageInstaller.STATUS_FAILURE_STORAGE) R.string.upd_no_room else R.string.upd_no_install))
            }
        }
    }

    private fun fail(why: String) { _state.value = State.Failed(found?.version ?: "", why) }

    private fun open(url: String): HttpURLConnection = (URL(url).openConnection() as HttpURLConnection).apply {
        connectTimeout = 10_000; readTimeout = 20_000
        setRequestProperty("User-Agent", "AirBridge")
        if (responseCode != 200) throw java.io.IOException("HTTP $responseCode")
    }

    private fun read(url: String): ByteArray = open(url).inputStream.use { i -> i.readNBytesUpTo(256 * 1024) }

    private fun java.io.InputStream.readNBytesUpTo(max: Int): ByteArray {
        val o = java.io.ByteArrayOutputStream(); val b = ByteArray(8192)
        while (o.size() <= max) { val n = read(b); if (n < 0) return o.toByteArray(); o.write(b, 0, n) }
        throw java.io.IOException("too long")
    }

    private fun hash(f: File): String {
        val d = MessageDigest.getInstance("SHA-256")
        f.inputStream().use { i -> val b = ByteArray(1 shl 16); while (true) { val n = i.read(b); if (n < 0) break; d.update(b, 0, n) } }
        return hex(d.digest())
    }

    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }
}

/** What Android's installer says. */
class UpdateReceiver : BroadcastReceiver() { override fun onReceive(c: Context, i: Intent) = Updater.answer(i) }
