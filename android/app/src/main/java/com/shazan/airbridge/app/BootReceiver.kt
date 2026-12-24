package com.shazan.airbridge.app

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import com.shazan.airbridge.connection.transport.WsClient

/**
 * Starts the connectedDevice foreground service after boot / app update. connectedDevice (unlike
 * dataSync) may be started from BOOT_COMPLETED on Android 15+.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED && intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        // #73: Android 15+ sends BOOT_COMPLETED to a force-stopped app the moment anything starts it again (its notification
        // listener, 0.1 s later). Long after the phone started, that is a Force stop: stay stopped until opened.
        if (intent.action == Intent.ACTION_BOOT_COMPLETED && AppQuit.bootIsAfterForceStop()) { AppQuit.markQuit(context); return }
        if (AppQuit.isQuit(context)) return
        val autoConnect = context.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE).getBoolean(WsClient.PREF_AUTO_CONNECT, true)
        if (autoConnect && AirBridgeService.shouldRun(context)) AirBridgeService.start(context)
    }
}
