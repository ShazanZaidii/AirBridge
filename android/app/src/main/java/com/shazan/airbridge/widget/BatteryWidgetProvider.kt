package com.shazan.airbridge.widget

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.os.Bundle
import android.util.Log
import android.widget.RemoteViews
import com.shazan.airbridge.R
import kotlin.math.roundToInt

/**
 * Home-screen Batteries widget styled after the native macOS frosted dark-glass Batteries widget:
 * circular progress rings with centered vector device icons, 12-o'clock charging bolt with
 * transparent ring cutout, and percentage beneath each ring (1 row of 4 slots, expanding to 2 rows
 * for 5–8 devices).
 */
class BatteryWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, appWidgetManager: AppWidgetManager, appWidgetIds: IntArray) {
        if (appWidgetIds.isEmpty()) return
        val app = context.applicationContext
        val pending = goAsync()
        AirBridgeWidgets.executor.execute {
            try {
                for (id in appWidgetIds) {
                    val opts = try { appWidgetManager.getAppWidgetOptions(id) } catch (_: Throwable) { null }
                    appWidgetManager.updateAppWidget(id, buildViews(app, opts))
                }
            } catch (t: Throwable) {
                Log.w(TAG, "onUpdate failed", t)
            } finally {
                pending.finish()
            }
        }
    }

    override fun onAppWidgetOptionsChanged(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetId: Int,
        newOptions: Bundle,
    ) {
        val app = context.applicationContext
        val pending = goAsync()
        AirBridgeWidgets.executor.execute {
            try {
                appWidgetManager.updateAppWidget(appWidgetId, buildViews(app, newOptions))
            } catch (t: Throwable) {
                Log.w(TAG, "onAppWidgetOptionsChanged failed", t)
            } finally {
                pending.finish()
            }
        }
    }

    companion object {
        private const val TAG = "AirBridge.BatteryWidget"
        private const val REQ_OPEN = 4001
        private const val DEFAULT_WIDTH_DP = 320f
        private const val DEFAULT_HEIGHT_DP = 112f
        private const val DEFAULT_TWO_ROW_HEIGHT_DP = 184f

        internal fun buildViews(ctx: Context, options: Bundle? = null): RemoteViews {
            val views = RemoteViews(ctx.packageName, R.layout.widget_battery)
            views.setOnClickPendingIntent(R.id.widget_battery_root, AirBridgeWidgets.openAppIntent(ctx, REQ_OPEN))

            val local = PeerBatteryStore.readLocalBattery(ctx)
            val localAccessories = PeerBatteryStore.readLocalAccessories(ctx)
            val peers = PeerBatteryStore.readPeers(ctx)
            val entries = WidgetFormat.selectBatteryRows(
                local = local,
                localAccessories = localAccessories,
                peers = peers,
                nowMs = System.currentTimeMillis(),
                maxRows = WidgetFormat.MAX_BATTERY_ROWS,
            )

            val defaultH = if (entries.size > 4) DEFAULT_TWO_ROW_HEIGHT_DP else DEFAULT_HEIGHT_DP
            val (wDp, hDp) = AirBridgeWidgets.resolveWidgetSizeDp(ctx, options, DEFAULT_WIDTH_DP, defaultH)
            val density = ctx.resources.displayMetrics.density
            val wPx = (wDp * density).roundToInt().coerceAtLeast(180)
            val hPx = (hDp * density).roundToInt().coerceAtLeast(80)
            val bitmap = WidgetRenderer.renderBatteryWidget(ctx, entries, wPx, hPx)
            views.setImageViewBitmap(R.id.widget_battery_image, bitmap)

            val chargingWord = ctx.getString(R.string.widget_battery_charging)
            val a11y = if (entries.isEmpty()) {
                ctx.getString(R.string.widget_battery_desc)
            } else {
                entries.joinToString(", ") { e ->
                    "${e.name} ${WidgetFormat.formatBatteryStatus(e.pct, e.charging, chargingWord)}"
                }
            }
            views.setContentDescription(R.id.widget_battery_image, a11y)
            return views
        }
    }
}
