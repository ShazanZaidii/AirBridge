package com.shazan.airbridge.phone.notifications

import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import android.util.Log
import com.shazan.airbridge.phone.PhoneRelay

/**
 * "AirBridge Notifications": the system binds it once the user allows notification access. It only hands
 * events to [PhoneRelay], which does nothing unless "Show phone notifications on your computers" (or calls)
 * is on in AirBridge's Settings.
 */
class PhoneNotificationListener : NotificationListenerService() {

    override fun onListenerConnected() {
        instance = this
        Log.i(TAG, "listener connected")
        // Blocked ones already showing (one Android keeps, from before AirBridge started): away now too.
        try { NotifBlocks.init(applicationContext); activeNotifications?.filter { NotifBlocks.blocks(it) }?.forEach { remove(it) } } catch (_: Throwable) {}
        PhoneRelay.onListenerConnected()
    }

    override fun onListenerDisconnected() {
        if (instance === this) instance = null
        Log.i(TAG, "listener disconnected")
        PhoneRelay.onListenerDisconnected()
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?, rankingMap: RankingMap?) {
        sbn ?: return
        // A notification the user blocked (exact app, title and text): cleared at once, never forwarded.
        NotifBlocks.init(applicationContext)
        if (NotifBlocks.blocks(sbn)) {
            remove(sbn)
            Log.i(TAG, "blocked notification from ${sbn.packageName} cleared")
            return
        }
        PhoneRelay.onPosted(sbn, importanceOf(sbn, rankingMap))
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?, rankingMap: RankingMap?) {
        sbn ?: return
        try { NotifBlocks.noteGone(applicationContext, sbn) } catch (_: Throwable) {}
        PhoneRelay.onRemoved(sbn)
    }

    /** The shade's order or sections changed (a new notification, a channel's importance, a conversation promoted). */
    override fun onNotificationRankingUpdate(rankingMap: RankingMap?) {
        PhoneRelay.onRankingChanged()
    }

    override fun onDestroy() {
        if (instance === this) instance = null
        super.onDestroy()
    }

    /** All notifications on the phone now (empty if not connected). */
    fun snapshot(): List<Pair<StatusBarNotification, Int>> = try {
        val ranking = currentRanking
        (activeNotifications ?: emptyArray()).map { it to importanceOf(it, ranking) }
    } catch (t: Throwable) {
        Log.w(TAG, "activeNotifications", t); emptyList()
    }

    /** The shade's order now, top first: (Android key, importance). Empty if not connected. */
    fun shadeOrder(): List<Pair<String, Int>> = try {
        val ranking = currentRanking ?: return emptyList()
        val r = Ranking()
        ranking.orderedKeys.map { k -> k to (if (ranking.getRanking(k, r)) r.importance else NotifFilter.IMPORTANCE_DEFAULT) }
    } catch (t: Throwable) {
        Log.w(TAG, "ranking", t); emptyList()
    }

    /** Still in the shade (a clear may have been ignored). */
    fun isShowing(sbnKey: String): Boolean = try {
        activeNotifications?.any { it.key == sbnKey } == true
    } catch (_: Throwable) { false }

    fun dismiss(sbnKey: String): Boolean = try { cancelNotification(sbnKey); true } catch (t: Throwable) { Log.w(TAG, "cancel", t); false }

    /** Brings back the snoozed notifications [which] picks (an unblocked one). */
    fun unsnooze(which: (StatusBarNotification) -> Boolean) {
        try { snoozedNotifications?.filter(which)?.forEach { snoozeNotification(it.key, 1) } } catch (t: Throwable) { Log.w(TAG, "unsnooze", t) }
    }

    /** Takes a blocked notification off the phone. One Android won't let apps clear (USB debugging) is snoozed instead,
     *  for as long as Android allows: snoozing isn't refused the way clearing is. */
    fun remove(sbn: StatusBarNotification) {
        if (sbn.isClearable) { dismiss(sbn.key); return }
        try { snoozeNotification(sbn.key, SNOOZE_MS) } catch (t: Throwable) { Log.w(TAG, "snooze", t) }
    }

    companion object {
        private const val TAG = "AirBridge.NotifL"
        /** A long snooze: it comes back only if AirBridge's listener stops, and is snoozed again when it starts. */
        private const val SNOOZE_MS = 30L * 24 * 3600 * 1000

        @Volatile var instance: PhoneNotificationListener? = null
            private set

        private fun importanceOf(sbn: StatusBarNotification, map: RankingMap?): Int {
            if (map == null || android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.O) return NotifFilter.IMPORTANCE_DEFAULT
            val r = Ranking()
            return if (map.getRanking(sbn.key, r)) r.importance else NotifFilter.IMPORTANCE_DEFAULT
        }
    }
}
