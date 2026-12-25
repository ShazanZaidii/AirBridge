package com.shazan.airbridge.widget

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.util.Log
import android.view.View
import android.widget.RemoteViews
import com.shazan.airbridge.R

/**
 * Home-screen widget showing this phone's battery alongside connected and recently-seen
 * paired AirBridge devices in a monochrome charcoal card.
 */
class BatteryWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, appWidgetManager: AppWidgetManager, appWidgetIds: IntArray) {
        if (appWidgetIds.isEmpty()) return
        val app = context.applicationContext
        val pending = goAsync()
        AirBridgeWidgets.executor.execute {
            try {
                appWidgetManager.updateAppWidget(appWidgetIds, buildViews(app))
            } catch (t: Throwable) {
                Log.w(TAG, "onUpdate failed", t)
            } finally {
                pending.finish()
            }
        }
    }

    companion object {
        private const val TAG = "AirBridge.BatteryWidget"
        private const val REQ_OPEN = 4001
        private const val COLOR_ACTIVE = 0xFFF4F4F6.toInt()
        private const val COLOR_MUTED = 0xFFA1A1A8.toInt()

        private val ROW_IDS = intArrayOf(
            R.id.battery_row_1,
            R.id.battery_row_2,
            R.id.battery_row_3,
            R.id.battery_row_4,
        )
        private val NAME_IDS = intArrayOf(
            R.id.battery_name_1,
            R.id.battery_name_2,
            R.id.battery_name_3,
            R.id.battery_name_4,
        )
        private val PCT_IDS = intArrayOf(
            R.id.battery_pct_1,
            R.id.battery_pct_2,
            R.id.battery_pct_3,
            R.id.battery_pct_4,
        )
        private val BOLT_IDS = intArrayOf(
            R.id.battery_bolt_1,
            R.id.battery_bolt_2,
            R.id.battery_bolt_3,
            R.id.battery_bolt_4,
        )
        private val BAR_IDS = intArrayOf(
            R.id.battery_bar_1,
            R.id.battery_bar_2,
            R.id.battery_bar_3,
            R.id.battery_bar_4,
        )

        internal fun buildViews(ctx: Context): RemoteViews {
            val views = RemoteViews(ctx.packageName, R.layout.widget_battery)
            views.setOnClickPendingIntent(R.id.widget_battery_root, AirBridgeWidgets.openAppIntent(ctx, REQ_OPEN))

            val local = PeerBatteryStore.readLocalBattery(ctx)
            val peers = PeerBatteryStore.readPeers(ctx)
            val rows = WidgetFormat.selectBatteryRows(local, peers, System.currentTimeMillis())
            val chargingWord = ctx.getString(R.string.widget_battery_charging)

            for (i in ROW_IDS.indices) {
                val entry = rows.getOrNull(i)
                if (entry == null) {
                    views.setViewVisibility(ROW_IDS[i], View.GONE)
                    continue
                }
                views.setViewVisibility(ROW_IDS[i], View.VISIBLE)
                val textColor = if (entry.isLocal || entry.connected) COLOR_ACTIVE else COLOR_MUTED
                views.setTextViewText(NAME_IDS[i], entry.name)
                views.setTextColor(NAME_IDS[i], textColor)
                views.setTextViewText(PCT_IDS[i], WidgetFormat.formatPercent(entry.pct))
                views.setTextColor(PCT_IDS[i], textColor)
                views.setContentDescription(
                    PCT_IDS[i],
                    WidgetFormat.formatBatteryStatus(entry.pct, entry.charging, chargingWord),
                )
                views.setViewVisibility(BOLT_IDS[i], if (entry.charging) View.VISIBLE else View.GONE)
                views.setProgressBar(BAR_IDS[i], 100, entry.pct, false)
            }

            val hasPeerRows = rows.any { !it.isLocal }
            views.setViewVisibility(R.id.battery_empty_hint, if (hasPeerRows) View.GONE else View.VISIBLE)
            return views
        }
    }
}
