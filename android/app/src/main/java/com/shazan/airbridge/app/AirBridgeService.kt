package com.shazan.airbridge.app

import android.app.Notification
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.provider.Settings
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import com.shazan.airbridge.R
import com.shazan.airbridge.clipboard.ClipboardSync
import com.shazan.airbridge.clipboard.SyncActivity
import com.shazan.airbridge.clipboard.bubble.BubbleController
import com.shazan.airbridge.clipboard.bubble.FloatingBubble
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.DeviceOrder
import com.shazan.airbridge.connection.PeerStatus
import com.shazan.airbridge.connection.pairing.PairStore
import com.shazan.airbridge.connection.pairing.PairedPeer
import com.shazan.airbridge.connection.transport.NearbyTransport
import com.shazan.airbridge.connection.transport.WsClient
import com.shazan.airbridge.share.DirectShare
import com.shazan.airbridge.ui.common.toast
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/**
 * Foreground service (type connectedDevice) that keeps sessions alive. All protocol logic
 * lives in the `net` package; this class only owns lifetime, the status notification, the
 * clipboard bubble and Direct Share shortcuts.
 */
class AirBridgeService : Service() {

    companion object {
        private const val TAG = "AirBridge.Service"
        const val ACTION_STOP = "com.shazan.airbridge.action.STOP"
        const val ACTION_CANCEL_XFER = "com.shazan.airbridge.action.CANCEL_XFER"
        const val ACTION_SEND_FILES = "com.shazan.airbridge.action.SEND_FILES"
        const val ACTION_REFRESH_BUBBLE = "com.shazan.airbridge.action.REFRESH_BUBBLE"
        /** How long no device has to be connected before the bubble hides. */
        private const val BUBBLE_HIDE_DELAY_MS = 3_000L
        /** How long after the last change the service checks whether anything is left to wait for. */
        private const val STOP_WHEN_IDLE_MS = 2_000L

        /** How long no device has to be connected before the share sheet stops offering the last one. */
        private const val SHARE_TARGETS_GAP_MS = 5_000L
        private const val PREF_BUBBLE_OFFLINE_EXPLAINED = "bubble_offline_explained"
        const val EXTRA_PEER = "peer"
        /** [ACTION_SEND_FILES]: every device to send the same files to (String array). */
        const val EXTRA_PEERS = "peers"

        @Volatile var isRunning = false
            private set

        /**
         * Run while a paired device may connect, a connection is open or being set up (a first pairing, over Wi-Fi or
         * Nearby), or the phone is visible to nearby phones. A device the user disconnected on purpose waits for Connect,
         * so when every paired device is like that there is nothing to wait for. Stopping closes every connection, so a
         * phone with nothing paired yet must not stop in the middle of pairing.
         */
        fun shouldRun(ctx: Context): Boolean =
            PairStore.anyWanted() || ConnectionHub.isPairing() || ConnectionHub.hasLiveSessions() || NearbyTransport.isBusy() ||
                ctx.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE).getBoolean(NearbyTransport.PREF_VISIBLE, false)

        fun start(ctx: Context, action: String? = null) {
            // Quit (#73): nothing starts it until an AirBridge screen is opened (which ends the quit first).
            if (AppQuit.isQuit(ctx)) { Log.i(TAG, "quit: not starting"); return }
            try {
                val i = Intent(ctx, AirBridgeService::class.java).setAction(action)
                if (isRunning) ctx.startService(i) else ContextCompat.startForegroundService(ctx, i)
            } catch (e: Exception) {
                // e.g. ForegroundServiceStartNotAllowedException when started from the background.
                Log.w(TAG, "cannot start service", e)
            }
        }

        fun stopIfIdle(ctx: Context) {
            if (!shouldRun(ctx)) ctx.stopService(Intent(ctx, AirBridgeService::class.java))
        }
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var bubble: FloatingBubble? = null

    @Suppress("DEPRECATION")
    override fun onCreate() {
        super.onCreate()
        if (!enterForeground(buildNotification(emptyList(), emptyMap()))) {
            stopSelf()
            return
        }
        isRunning = true
        ConnectionHub.start()
        ClipboardSync.startListening()
        bubble = FloatingBubble(this)
        BubbleController.onChange = { refreshBubble() }
        refreshBubble()
        // Nothing to push the clipboard to while no device is connected: hide the bubble, and bring it back as soon as one
        // connects (the user's own "Floating bubble" setting still decides). Hiding waits a few seconds so a session being
        // replaced (reconnect, link upgrade) doesn't make it blink.
        scope.launch {
            ConnectionHub.status.map { st -> st.values.any { it == PeerStatus.CONNECTED } }.distinctUntilChanged()
                .collectLatest { connected ->
                    if (!connected) delay(BUBBLE_HIDE_DELAY_MS)
                    val wasShown = bubble?.isShown == true
                    BubbleController.setSuppressed(BubbleController.REASON_OFFLINE, !connected)
                    if (!connected && wasShown) explainBubbleHiddenOnce()
                }
        }
        scope.launch { ClipboardSync.pending.collect { bubble?.setPending(it) } }

        scope.launch {
            combine(PairStore.peers, ConnectionHub.status) { p, s -> p to s }.collect { (peers, status) ->
                // Swiped away to stop looking (#43): it stays away until something connects.
                if (WsClient.quiet && status.values.none { it == PeerStatus.CONNECTED }) return@collect
                Notifs.notify(Notifs.ID_SERVICE, buildNotification(peers, status))
            }
        }
        // Every paired device disconnected on purpose (and nothing pairing or visible): nothing left to wait for, so no
        // notification either. Connect, a new pairing or opening the app starts it again. The wait lets closing sessions end.
        scope.launch {
            combine(PairStore.peers, ConnectionHub.status) { _, _ -> Unit }.collectLatest {
                delay(STOP_WHEN_IDLE_MS)
                if (!shouldRun(this@AirBridgeService)) { Log.i(TAG, "every device was disconnected on purpose: stopping"); stopSelf() }
            }
        }
        scope.launch {
            PairStore.peers.map { list -> list.map { Triple(it.id, it.name, it.plat) } }
                .distinctUntilChanged()
                .collect { NearbyTransport.refresh() } // Nearby-paired peers keep discovery on
        }
        // The system's share sheet offers the devices that are connected, and only those. A short gap (a reconnect) doesn't count.
        scope.launch {
            combine(PairStore.peers, ConnectionHub.status) { p, s -> DeviceOrder.connected(p, s) }
                .distinctUntilChanged { a, b -> a.map { Triple(it.id, it.name, it.plat) } == b.map { Triple(it.id, it.name, it.plat) } }
                .collectLatest { now ->
                    delay(if (now.isEmpty()) SHARE_TARGETS_GAP_MS else 1_000)
                    DirectShare.publish(this@AirBridgeService, now)
                }
        }
    }

    private fun enterForeground(n: Notification): Boolean = try {
        val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE else 0
        ServiceCompat.startForeground(this, Notifs.ID_SERVICE, n, type)
        true
    } catch (e: Exception) {
        Log.e(TAG, "startForeground failed", e)
        false
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (!isRunning) return START_NOT_STICKY
        // Every startForegroundService() must be answered with startForeground().
        enterForeground(buildNotification(PairStore.all(), ConnectionHub.status.value))
        when (intent?.action) {
            ACTION_STOP -> { stopSelf(); return START_NOT_STICKY }
            ACTION_CANCEL_XFER -> {
                val peer = intent.getStringExtra(EXTRA_PEER)
                if (peer != null) ConnectionHub.readySession(peer)?.xfer?.cancelLocal(intent.getIntExtra("id", -1), intent.getBooleanExtra("incoming", false))
            }
            ACTION_SEND_FILES -> {
                val peers = intent.getStringArrayExtra(EXTRA_PEERS)?.toList()
                    ?: listOfNotNull(intent.getStringExtra(EXTRA_PEER))
                val clip = intent.clipData
                val uris = (0 until (clip?.itemCount ?: 0)).mapNotNull { clip?.getItemAt(it)?.uri }
                // Each device gets its own transfer; they run side by side.
                val gone = peers.filter { id ->
                    val session = ConnectionHub.readySession(id)
                    session?.xfer?.send(uris)
                    session == null
                }
                if (gone.isNotEmpty()) {
                    val names = gone.map { id -> PairStore.all().firstOrNull { it.id == id }?.name ?: getString(R.string.plat_device) }
                    ConnectionHub.toast(resources.getQuantityString(R.plurals.svc_not_connected, names.size, names.joinToString(", ")))
                }
            }
            ACTION_REFRESH_BUBBLE -> refreshBubble()
            else -> {
                if (!shouldRun(this)) { stopSelf(); return START_NOT_STICKY }
                // Null intent = START_STICKY restart after the system killed us: copies made meanwhile were missed.
                if (intent == null) ClipboardSync.markPending("service restarted")
                WsClient.retryAllNow(unpause = true)
            }
        }
        return START_STICKY
    }

    /** The first time ever the bubble hides because nothing is connected, say why, once. Never again, and nothing when it
     *  comes back (seeing it return is enough). */
    private fun explainBubbleHiddenOnce() {
        val prefs = getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE)
        if (prefs.getBoolean(PREF_BUBBLE_OFFLINE_EXPLAINED, false)) return
        prefs.edit().putBoolean(PREF_BUBBLE_OFFLINE_EXPLAINED, true).apply()
        ConnectionHub.toast(getString(R.string.bubble_hidden_offline), long = true)
    }

    /** Show the bubble only if the user wants it and nothing suppresses it (lease, trackpad, mirror - §5). */
    private fun refreshBubble() {
        val b = bubble ?: return
        // Never on a TV (#52): the bubble is something to tap on a phone's screen.
        val enabled = !Tv.isTv(this) && getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE).getBoolean(FloatingBubble.PREF_ENABLED, true)
        if (enabled && !BubbleController.isSuppressed && Settings.canDrawOverlays(this)) b.show() else b.hide()
    }

    private fun buildNotification(peers: List<PairedPeer>, status: Map<String, PeerStatus>): Notification {
        val connected = peers.filter { status[it.id] == PeerStatus.CONNECTED }.map { it.name }
        val (title, text) = when {
            connected.isNotEmpty() -> getString(R.string.st_connected) to connected.joinToString(", ")
            peers.any { it.disconnectedBy == null } -> getString(R.string.svc_waiting) to resources.getQuantityString(R.plurals.svc_paired_none, peers.size, peers.size)
            // Nothing to wait for: what still keeps it running is being visible to nearby phones (or a pairing).
            else -> getString(R.string.visible_nearby) to getString(if (peers.isEmpty()) R.string.svc_open_to_pair else R.string.visible_nearby_sub)
        }
        val push = PendingIntent.getActivity(
            this, 1,
            Intent(this, SyncActivity::class.java).putExtra(ClipboardSync.EXTRA_REASON, "manual")
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, Notifs.CH_BACKGROUND)
            .setSmallIcon(R.drawable.ic_stat_name)
            .setContentTitle(title)
            .setContentText(text)
            .setOngoing(true)
            .setSilent(true)
            .setPriority(NotificationCompat.PRIORITY_MIN)
            .setContentIntent(Notifs.openAppIntent(this))
            .setDeleteIntent(PendingIntent.getBroadcast(this, 3, Intent(this, Dismissed::class.java), PendingIntent.FLAG_IMMUTABLE))
            .apply { if (connected.isNotEmpty()) addAction(0, getString(R.string.bubble_send), push) }
            // Quit only while nothing is connected (waiting, or visible to nearby phones), and it asks first.
            .apply {
                if (connected.isEmpty()) addAction(0, getString(R.string.svc_quit), PendingIntent.getActivity(this@AirBridgeService, 4,
                    Intent(this@AirBridgeService, QuitConfirmActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION),
                    PendingIntent.FLAG_IMMUTABLE))
            }
            .build()
    }

    /**
     * #43: "Waiting for devices" swiped away (Android 14+ lets you). With nothing connected that means stop looking:
     * no more retrying on a timer and no Nearby scan ([WsClient.setQuiet]). A computer that shows up on the network
     * still connects, and so does anything that dials this phone; opening the app or Connect looks again.
     */
    class Dismissed : android.content.BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (ConnectionHub.status.value.values.none { it == PeerStatus.CONNECTED }) WsClient.setQuiet(true)
        }
    }

    /** Android 15+ FGS timeout; connectedDevice has none today, but never get killed for ignoring it. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        Log.w(TAG, "FGS timeout (type $fgsType)")
        stopSelf()
    }

    @Suppress("DEPRECATION")
    override fun onDestroy() {
        scope.cancel()
        BubbleController.onChange = null
        bubble?.hide()
        bubble = null
        if (isRunning) {
            ClipboardSync.stopListening()
            ConnectionHub.stop()
        }
        isRunning = false
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
