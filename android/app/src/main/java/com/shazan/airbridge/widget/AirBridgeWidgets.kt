package com.shazan.airbridge.widget

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.util.Log
import com.shazan.airbridge.MainActivity
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/**
 * Coordinates home-screen widget refreshes across the app.
 * No-ops cheaply when no widget instances are placed on the home screen.
 */
object AirBridgeWidgets {
    private const val TAG = "AirBridge.Widgets"

    internal val executor: ExecutorService = Executors.newSingleThreadExecutor { r ->
        Thread(r, "airbridge-widgets").apply { isDaemon = true }
    }

    fun refreshAll(ctx: Context) {
        refreshBattery(ctx)
        refreshScreenTime(ctx)
    }

    fun refreshBattery(ctx: Context) {
        val app = ctx.applicationContext
        val mgr = AppWidgetManager.getInstance(app) ?: return
        val ids = mgr.getAppWidgetIds(ComponentName(app, BatteryWidgetProvider::class.java))
        if (ids.isEmpty()) return
        executor.execute {
            try {
                for (id in ids) {
                    val opts = try { mgr.getAppWidgetOptions(id) } catch (_: Throwable) { null }
                    mgr.updateAppWidget(id, BatteryWidgetProvider.buildViews(app, opts))
                }
            } catch (t: Throwable) {
                Log.w(TAG, "battery widget refresh failed", t)
            }
        }
    }

    fun refreshScreenTime(ctx: Context) {
        val app = ctx.applicationContext
        val mgr = AppWidgetManager.getInstance(app) ?: return
        val ids = mgr.getAppWidgetIds(ComponentName(app, ScreenTimeWidgetProvider::class.java))
        if (ids.isEmpty()) return
        executor.execute {
            try {
                for (id in ids) {
                    val opts = try { mgr.getAppWidgetOptions(id) } catch (_: Throwable) { null }
                    mgr.updateAppWidget(id, ScreenTimeWidgetProvider.buildViews(app, opts))
                }
            } catch (t: Throwable) {
                Log.w(TAG, "screen time widget refresh failed", t)
            }
        }
    }

    internal fun openAppIntent(ctx: Context, requestCode: Int): PendingIntent {
        val intent = Intent(ctx, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        return PendingIntent.getActivity(
            ctx,
            requestCode,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }
}
