package com.shazan.airbridge.widget

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.os.Bundle
import android.util.Log
import android.widget.RemoteViews
import com.shazan.airbridge.R
import com.shazan.airbridge.connection.Identity
import com.shazan.airbridge.phone.screentime.ScreenTimeReporter
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import kotlin.math.roundToInt

/**
 * Cross-device Screen Time home-screen widget rendered end-to-end as a matching frosted dark-glass
 * card with luminous trend curve, vs-average delta pill, and height-adaptive top apps list that
 * adapts smoothly across every launcher resize without clipping or dead space.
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
        private const val DEFAULT_WIDTH_DP = 320f
        private const val DEFAULT_HEIGHT_DP = 196f

        internal fun buildViews(ctx: Context, options: Bundle? = null): RemoteViews {
            val views = RemoteViews(ctx.packageName, R.layout.widget_screentime)
            views.setOnClickPendingIntent(R.id.widget_screentime_root, AirBridgeWidgets.openAppIntent(ctx, REQ_OPEN))

            val (wDp, hDp) = AirBridgeWidgets.resolveWidgetSizeDp(ctx, options, DEFAULT_WIDTH_DP, DEFAULT_HEIGHT_DP)
            val density = ctx.resources.displayMetrics.density
            val wPx = (wDp * density).roundToInt().coerceAtLeast(180)
            val hPx = (hDp * density).roundToInt().coerceAtLeast(100)

            val hasLocalPerm = ScreenTimeReporter.hasPermission(ctx)
            val peerSnapshots = PeerScreenTimeStore.readSnapshots(ctx)

            val todayLabel = ctx.getString(R.string.widget_screentime_today)
            val allDevicesLabel = ctx.getString(R.string.widget_screentime_all_devices)
            val vsAvgLabel = ctx.getString(R.string.widget_screentime_vs_avg)
            val titleLabel = ctx.getString(R.string.widget_screentime_title)
            val noPermLabel = ctx.getString(R.string.widget_screentime_no_permission)
            val emptyLabel = ctx.getString(R.string.widget_screentime_empty)

            val zone = ZoneId.systemDefault()
            val todayKey = LocalDate.now(zone).toString()
            val currentHour = LocalTime.now(zone).hour

            val combined: CombinedScreenTimeSummary? = if (!hasLocalPerm && peerSnapshots.isEmpty()) {
                null
            } else {
                val localDays = if (hasLocalPerm) {
                    ScreenTimeReporter.recentDays(ctx, maxDays = WidgetFormat.MAX_SCREEN_TIME_DAYS, maxApps = 12)
                        .map { WidgetFormat.fromDayOut(it) }
                } else emptyList()

                val localName = try {
                    Identity.name.takeIf { it.isNotBlank() }
                } catch (_: Throwable) { null } ?: ctx.getString(R.string.widget_battery_this_phone)

                WidgetFormat.combineScreenTime(
                    localName = localName,
                    localDays = localDays,
                    peerSnapshots = peerSnapshots,
                    todayKey = todayKey,
                    maxApps = WidgetFormat.MAX_APP_ROWS,
                    maxDays = WidgetFormat.MAX_SCREEN_TIME_DAYS,
                )
            }

            val bitmap = WidgetRenderer.renderScreenTimeWidget(
                summary = combined,
                widthDp = wDp,
                heightDp = hDp,
                widthPx = wPx,
                heightPx = hPx,
                currentHour = currentHour,
                todayLabel = todayLabel,
                allDevicesLabel = allDevicesLabel,
                vsAvgLabel = vsAvgLabel,
                titleLabel = titleLabel,
                noPermissionLabel = noPermLabel,
                emptyLabel = emptyLabel,
            )
            views.setImageViewBitmap(R.id.widget_screentime_image, bitmap)

            val a11y = if (combined == null) {
                "$titleLabel: $noPermLabel"
            } else {
                val total = WidgetFormat.formatDuration(combined.todaySeconds)
                val subtitle = WidgetFormat.formatDeviceSubtitle(todayLabel, allDevicesLabel, combined.deviceNames)
                val appsSummary = combined.topApps.take(3).joinToString(", ") {
                    "${it.name} ${WidgetFormat.formatDuration(it.seconds)}"
                }
                if (appsSummary.isBlank()) "$titleLabel $total, $subtitle"
                else "$titleLabel $total, $subtitle. $appsSummary"
            }
            views.setContentDescription(R.id.widget_screentime_image, a11y)
            return views
        }
    }
}
