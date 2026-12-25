package com.shazan.airbridge.widget

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.util.SizeF
import com.shazan.airbridge.MainActivity
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import kotlin.math.abs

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

    /**
     * Resolves the live widget dimensions in dp from [AppWidgetManager.OPTION_APPWIDGET_SIZES]
     * (API 31+, matching current screen orientation) with portrait/landscape fallback to
     * `OPTION_APPWIDGET_MIN/MAX_WIDTH/HEIGHT`.
     */
    internal fun resolveWidgetSizeDp(
        ctx: Context,
        options: Bundle?,
        defaultWidthDp: Float,
        defaultHeightDp: Float,
    ): Pair<Float, Float> {
        val isLand = ctx.resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        val minW = options?.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH) ?: 0
        val maxW = options?.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_WIDTH) ?: 0
        val minH = options?.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT) ?: 0
        val maxH = options?.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT) ?: 0

        val fallbackW = (if (isLand) maxW.takeIf { it > 0 } ?: minW else minW.takeIf { it > 0 } ?: maxW)
            .takeIf { it > 0 }?.toFloat() ?: defaultWidthDp
        val fallbackH = (if (isLand) minH.takeIf { it > 0 } ?: maxH else maxH.takeIf { it > 0 } ?: minH)
            .takeIf { it > 0 }?.toFloat() ?: defaultHeightDp

        if (options != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val sizes: List<SizeF>? = try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    options.getParcelableArrayList(AppWidgetManager.OPTION_APPWIDGET_SIZES, SizeF::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    options.getParcelableArrayList(AppWidgetManager.OPTION_APPWIDGET_SIZES)
                }
            } catch (_: Throwable) {
                null
            }
            val valid = sizes?.filter { it.width > 10f && it.height > 10f }.orEmpty()
            if (valid.size == 1) {
                return valid[0].width to valid[0].height
            } else if (valid.size > 1) {
                val chosen = valid.minByOrNull { s ->
                    abs(s.width - fallbackW) + abs(s.height - fallbackH)
                } ?: if (isLand) valid.maxBy { it.width } else valid.minBy { it.width }
                return chosen.width to chosen.height
            }
        }
        return fallbackW to fallbackH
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
