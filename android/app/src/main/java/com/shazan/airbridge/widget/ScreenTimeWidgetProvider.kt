package com.shazan.airbridge.widget

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.content.res.Configuration
import android.os.Bundle
import android.util.Log
import android.view.View
import android.widget.RemoteViews
import com.shazan.airbridge.R
import com.shazan.airbridge.connection.Identity
import com.shazan.airbridge.phone.screentime.ScreenTimeReporter
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import kotlin.math.roundToInt

/**
 * Cross-device Screen Time home-screen widget showing combined screen time across this phone
 * and paired AirBridge devices, a smooth AirBridge-blue trend chart, vs-average delta, and
 * top 3 combined apps in a two-tone dark card.
 */
class ScreenTimeWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, appWidgetManager: AppWidgetManager, appWidgetIds: IntArray) {
        if (appWidgetIds.isEmpty()) return
        val app = context.applicationContext
        val pending = goAsync()
        AirBridgeWidgets.executor.execute {
            try {
                PeerScreenTimeStore.requestFresh(app)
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
        private const val TAG = "AirBridge.ScreenTimeWidget"
        private const val REQ_OPEN = 4002
        private const val DEFAULT_CHART_WIDTH_DP = 296
        private const val CHART_HEIGHT_DP = 56
        private const val COLOR_DELTA_DOWN = 0xFF30D158.toInt()
        private const val COLOR_DELTA_UP = 0xFFFF9F0A.toInt()
        private const val COLOR_DELTA_EVEN = 0xFF98989F.toInt()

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

        internal fun buildViews(ctx: Context, options: Bundle? = null): RemoteViews {
            val views = RemoteViews(ctx.packageName, R.layout.widget_screentime)
            views.setOnClickPendingIntent(R.id.widget_screentime_root, AirBridgeWidgets.openAppIntent(ctx, REQ_OPEN))

            val hasLocalPerm = ScreenTimeReporter.hasPermission(ctx)
            val peerSnapshots = PeerScreenTimeStore.readSnapshots(ctx)

            if (!hasLocalPerm && peerSnapshots.isEmpty()) {
                views.setViewVisibility(R.id.screentime_no_permission, View.VISIBLE)
                views.setViewVisibility(R.id.screentime_header_row, View.GONE)
                views.setViewVisibility(R.id.screentime_chart, View.GONE)
                views.setViewVisibility(R.id.screentime_divider, View.GONE)
                views.setViewVisibility(R.id.screentime_lower_band, View.GONE)
                return views
            }

            val zone = ZoneId.systemDefault()
            val todayKey = LocalDate.now(zone).toString()
            val currentHour = LocalTime.now(zone).hour

            val localDays = if (hasLocalPerm) {
                ScreenTimeReporter.recentDays(ctx, maxDays = WidgetFormat.MAX_SCREEN_TIME_DAYS, maxApps = 12)
                    .map { WidgetFormat.fromDayOut(it) }
            } else emptyList()

            val localName = try {
                Identity.name.takeIf { it.isNotBlank() }
            } catch (_: Throwable) { null } ?: ctx.getString(R.string.widget_battery_this_phone)

            val combined = WidgetFormat.combineScreenTime(
                localName = localName,
                localDays = localDays,
                peerSnapshots = peerSnapshots,
                todayKey = todayKey,
                maxApps = WidgetFormat.MAX_APP_ROWS,
                maxDays = WidgetFormat.MAX_SCREEN_TIME_DAYS,
            )

            views.setViewVisibility(R.id.screentime_no_permission, View.GONE)
            views.setViewVisibility(R.id.screentime_header_row, View.VISIBLE)
            views.setViewVisibility(R.id.screentime_chart, View.VISIBLE)
            views.setViewVisibility(R.id.screentime_divider, View.VISIBLE)
            views.setViewVisibility(R.id.screentime_lower_band, View.VISIBLE)

            views.setTextViewText(R.id.screentime_total, WidgetFormat.formatDuration(combined.todaySeconds))
            views.setTextViewText(
                R.id.screentime_subtitle,
                WidgetFormat.formatDeviceSubtitle(
                    todayLabel = ctx.getString(R.string.widget_screentime_today),
                    allDevicesLabel = ctx.getString(R.string.widget_screentime_all_devices),
                    deviceNames = combined.deviceNames,
                ),
            )

            val delta = combined.deltaPercent
            if (delta != null) {
                views.setViewVisibility(R.id.screentime_delta_container, View.VISIBLE)
                views.setTextViewText(R.id.screentime_delta_badge, WidgetFormat.formatDelta(delta))
                val deltaColor = when {
                    delta < 0 -> COLOR_DELTA_DOWN
                    delta > 0 -> COLOR_DELTA_UP
                    else -> COLOR_DELTA_EVEN
                }
                views.setTextColor(R.id.screentime_delta_badge, deltaColor)
            } else {
                views.setViewVisibility(R.id.screentime_delta_container, View.GONE)
            }

            val density = ctx.resources.displayMetrics.density
            val chartWidthPx = resolveChartWidthPx(ctx, options, density)
            val chartHeightPx = (CHART_HEIGHT_DP * density).roundToInt().coerceAtLeast(80)
            val chartBmp = WidgetRenderer.renderScreenTimeChart(
                widthPx = chartWidthPx,
                heightPx = chartHeightPx,
                dailySeconds = combined.dailySeconds,
                hourlySeconds = combined.hourlySeconds,
                averageSeconds = combined.averageSeconds,
                currentHour = currentHour,
                density = density,
            )
            views.setImageViewBitmap(R.id.screentime_chart, chartBmp)

            if (combined.topApps.isEmpty()) {
                views.setViewVisibility(R.id.screentime_apps_container, View.GONE)
                views.setViewVisibility(R.id.screentime_empty, View.VISIBLE)
            } else {
                views.setViewVisibility(R.id.screentime_empty, View.GONE)
                views.setViewVisibility(R.id.screentime_apps_container, View.VISIBLE)
                for (i in ROW_IDS.indices) {
                    val appRow = combined.topApps.getOrNull(i)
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

        private fun resolveChartWidthPx(ctx: Context, options: Bundle?, density: Float): Int {
            val isLand = ctx.resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
            val minW = options?.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH) ?: 0
            val maxW = options?.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_WIDTH) ?: 0
            val widgetWDp = (if (isLand) maxW.takeIf { it > 0 } ?: minW else minW.takeIf { it > 0 } ?: maxW)
                .takeIf { it > 0 } ?: (DEFAULT_CHART_WIDTH_DP + 32)
            val chartWDp = (widgetWDp - 32).coerceAtLeast(160)
            return (chartWDp * density).roundToInt()
        }
    }
}
