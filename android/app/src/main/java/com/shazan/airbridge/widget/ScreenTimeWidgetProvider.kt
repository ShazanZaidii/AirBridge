package com.shazan.airbridge.widget

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.util.Log
import android.view.View
import android.widget.RemoteViews
import com.shazan.airbridge.R
import com.shazan.airbridge.phone.screentime.ScreenTimeReporter

/**
 * Home-screen widget showing today's screen time total and top 3 apps on this phone
 * in a monochrome charcoal card.
 */
class ScreenTimeWidgetProvider : AppWidgetProvider() {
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
        private const val TAG = "AirBridge.ScreenTimeWidget"
        private const val REQ_OPEN = 4002

        private val ROW_IDS = intArrayOf(
            R.id.screentime_app_row_1,
            R.id.screentime_app_row_2,
            R.id.screentime_app_row_3,
        )
        private val NAME_IDS = intArrayOf(
            R.id.screentime_app_name_1,
            R.id.screentime_app_name_2,
            R.id.screentime_app_name_3,
        )
        private val DUR_IDS = intArrayOf(
            R.id.screentime_app_dur_1,
            R.id.screentime_app_dur_2,
            R.id.screentime_app_dur_3,
        )
        private val BAR_IDS = intArrayOf(
            R.id.screentime_app_bar_1,
            R.id.screentime_app_bar_2,
            R.id.screentime_app_bar_3,
        )

        internal fun buildViews(ctx: Context): RemoteViews {
            val views = RemoteViews(ctx.packageName, R.layout.widget_screentime)
            views.setOnClickPendingIntent(R.id.widget_screentime_root, AirBridgeWidgets.openAppIntent(ctx, REQ_OPEN))

            if (!ScreenTimeReporter.hasPermission(ctx)) {
                views.setViewVisibility(R.id.screentime_no_permission, View.VISIBLE)
                views.setViewVisibility(R.id.screentime_total, View.GONE)
                views.setViewVisibility(R.id.screentime_apps_container, View.GONE)
                views.setViewVisibility(R.id.screentime_empty, View.GONE)
                return views
            }

            val day = ScreenTimeReporter.todaySummary(ctx, maxApps = WidgetFormat.MAX_APP_ROWS)
            val summary = WidgetFormat.buildScreenTimeSummary(day, maxApps = WidgetFormat.MAX_APP_ROWS)

            views.setViewVisibility(R.id.screentime_no_permission, View.GONE)
            views.setViewVisibility(R.id.screentime_total, View.VISIBLE)
            views.setTextViewText(R.id.screentime_total, WidgetFormat.formatDuration(summary.totalSeconds))

            if (summary.topApps.isEmpty()) {
                views.setViewVisibility(R.id.screentime_apps_container, View.GONE)
                views.setViewVisibility(R.id.screentime_empty, View.VISIBLE)
            } else {
                views.setViewVisibility(R.id.screentime_empty, View.GONE)
                views.setViewVisibility(R.id.screentime_apps_container, View.VISIBLE)
                for (i in ROW_IDS.indices) {
                    val appRow = summary.topApps.getOrNull(i)
                    if (appRow == null) {
                        views.setViewVisibility(ROW_IDS[i], View.GONE)
                        continue
                    }
                    views.setViewVisibility(ROW_IDS[i], View.VISIBLE)
                    views.setTextViewText(NAME_IDS[i], appRow.name)
                    views.setTextViewText(DUR_IDS[i], WidgetFormat.formatDuration(appRow.seconds))
                    views.setProgressBar(BAR_IDS[i], 100, appRow.barPercent, false)
                }
            }
            return views
        }
    }
}
