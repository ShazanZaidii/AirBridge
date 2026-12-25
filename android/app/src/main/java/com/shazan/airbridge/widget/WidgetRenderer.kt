package com.shazan.airbridge.widget

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.DashPathEffect
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.Typeface
import java.time.LocalDate
import java.time.format.TextStyle
import java.util.Locale
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sqrt

/**
 * High-DPI Canvas renderers for AirBridge's home-screen widgets:
 * - Native macOS-style circular Batteries widget (1 row of 4 slots, or 2 rows of 4 for 5..8 devices)
 * - Smooth AirBridge-blue Screen Time trend / hourly chart with gradient fill and average line
 */
object WidgetRenderer {
    private const val COLOR_BG = 0xFF1C1C1E.toInt()
    private const val COLOR_TRACK = 0xFF3A3A3C.toInt()
    private const val COLOR_GREEN = 0xFF30D158.toInt()
    private const val COLOR_RED = 0xFFFF453A.toInt()
    private const val COLOR_OFFLINE_ARC = 0xFF636366.toInt()
    private const val COLOR_ICON_ACTIVE = 0xFFEBEBF0.toInt()
    private const val COLOR_ICON_OFFLINE = 0xFF8E8E93.toInt()
    private const val COLOR_TEXT_ACTIVE = 0xFFF2F2F7.toInt()
    private const val COLOR_TEXT_OFFLINE = 0xFF8E8E93.toInt()
    private const val COLOR_WHITE = 0xFFFFFFFF.toInt()

    private const val COLOR_CHART_BLUE = 0xFF5C9EFF.toInt()
    private const val COLOR_CHART_FILL_TOP = 0x525C9EFF // 32% alpha
    private const val COLOR_CHART_FILL_BOTTOM = 0x005C9EFF
    private const val COLOR_CHART_HALO = 0x475C9EFF // 28% alpha
    private const val COLOR_CHART_AVG = 0x738E8E93 // 45% alpha
    private const val COLOR_CHART_LABEL = 0xFF8E8E93.toInt()
    private const val COLOR_WHITE_HIGHLIGHT = 0xD9FFFFFF.toInt()

    private const val MAX_BITMAP_PIXELS = 360_000

    /** Caps pixel area proportionally so RemoteViews bitmaps remain sharp while staying safe for Binder/memory limits. */
    internal fun clampBitmapSize(widthPx: Int, heightPx: Int): Pair<Int, Int> {
        var w = widthPx.coerceAtLeast(120)
        var h = heightPx.coerceAtLeast(64)
        val pixels = w.toLong() * h.toLong()
        if (pixels > MAX_BITMAP_PIXELS) {
            val scale = sqrt(MAX_BITMAP_PIXELS.toDouble() / pixels.toDouble())
            w = (w * scale).roundToInt().coerceAtLeast(120)
            h = (h * scale).roundToInt().coerceAtLeast(64)
        }
        return w to h
    }

    /**
     * Renders the native macOS-style Batteries widget transparently onto an ARGB_8888 bitmap.
     * - ≤ 4 entries: 1 row of 4 ring slots (remaining slots render subtle empty `#3A3A3C` ring tracks).
     * - 5..8 entries: 2 rows of 4 ring slots (remaining slots in row 2 render empty ring tracks).
     */
    fun renderBatteryWidget(
        ctx: Context,
        entries: List<BatteryEntry>,
        widthPx: Int,
        heightPx: Int,
    ): Bitmap {
        val (w, h) = clampBitmapSize(widthPx, heightPx)
        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)

        val density = ctx.resources.displayMetrics.density
        val effectiveScale = min(w.toFloat() / widthPx.coerceAtLeast(1), h.toFloat() / heightPx.coerceAtLeast(1))
        val d = (density * effectiveScale).coerceAtLeast(1f)

        val shown = entries.take(WidgetFormat.MAX_BATTERY_ROWS)
        val rows = if (shown.size > 4) 2 else 1
        val cols = 4

        val padX = (w * 0.055f).coerceAtLeast(8f * d)
        val padY = if (rows == 1) (h * 0.11f).coerceAtLeast(7f * d) else (h * 0.065f).coerceAtLeast(5f * d)
        val colGap = (w * 0.032f).coerceAtLeast(4f * d)
        val rowGap = if (rows == 2) (h * 0.055f).coerceAtLeast(4f * d) else 0f

        val cellW = (w - 2f * padX - colGap * (cols - 1)) / cols
        val cellH = (h - 2f * padY - rowGap * (rows - 1)) / rows

        // Reserve room above ring for 12-o'clock bolt + below ring for percentage text.
        val ringDia = min(cellW * 0.90f, cellH / 1.44f).coerceAtLeast(16f * d)
        val strokeW = (ringDia * 0.115f).coerceAtLeast(2.2f * d)
        val radius = (ringDia - strokeW) / 2f
        val textSize = (ringDia * 0.255f).coerceIn(
            if (rows == 1) 10.5f * d else 8.5f * d,
            if (rows == 1) 14.5f * d else 11.5f * d,
        )
        val textGap = (ringDia * 0.145f).coerceAtLeast(3f * d)
        val topBoltHeadroom = strokeW * 0.65f

        val textPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.textSize = textSize
            textAlign = Paint.Align.CENTER
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        }
        val fm = textPaint.fontMetrics
        val textHeight = fm.descent - fm.ascent
        val blockH = topBoltHeadroom + ringDia + textGap + textHeight

        val trackPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = strokeW
            color = COLOR_TRACK
        }
        val arcPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = strokeW
            strokeCap = Paint.Cap.ROUND
        }
        val oval = RectF()

        for (r in 0 until rows) {
            val cellTop = padY + r * (cellH + rowGap)
            val blockTop = cellTop + (cellH - blockH) / 2f
            val cy = blockTop + topBoltHeadroom + ringDia / 2f
            val textBaseline = blockTop + topBoltHeadroom + ringDia + textGap - fm.ascent

            for (c in 0 until cols) {
                val idx = r * cols + c
                val cellLeft = padX + c * (cellW + colGap)
                val cx = cellLeft + cellW / 2f
                oval.set(cx - radius, cy - radius, cx + radius, cy + radius)

                // Always draw the full dark ring track (filled slots & empty slots alike).
                canvas.drawCircle(cx, cy, radius, trackPaint)

                val entry = shown.getOrNull(idx) ?: continue
                val pct = WidgetFormat.clampPercent(entry.pct)
                val active = entry.isLocal || entry.connected

                arcPaint.color = when {
                    !active -> COLOR_OFFLINE_ARC
                    pct <= 20 && !entry.charging -> COLOR_RED
                    else -> COLOR_GREEN
                }
                if (pct >= 100) {
                    canvas.drawCircle(cx, cy, radius, arcPaint)
                } else if (pct > 0) {
                    val sweep = (360f * pct / 100f).coerceAtLeast(2f)
                    canvas.drawArc(oval, -90f, sweep, false, arcPaint)
                }

                // Centered minimalist vector device icon.
                val iconColor = if (active) COLOR_ICON_ACTIVE else COLOR_ICON_OFFLINE
                val innerR = radius - strokeW * 0.5f
                drawDeviceIcon(canvas, entry.resolvedKind(), cx, cy, innerR * 0.62f, iconColor, active)

                // 12-o'clock charging lightning bolt with dark cutout punching through the ring.
                if (entry.charging) {
                    drawChargingBolt(canvas, cx, cy - radius, strokeW * 2.15f, strokeW * 0.52f)
                }

                // Percentage directly beneath the ring.
                textPaint.color = if (active) COLOR_TEXT_ACTIVE else COLOR_TEXT_OFFLINE
                canvas.drawText(WidgetFormat.formatPercent(pct), cx, textBaseline, textPaint)
            }
        }

        return bmp
    }

    private fun drawChargingBolt(
        canvas: Canvas,
        cx: Float,
        cy: Float,
        boltHeight: Float,
        cutoutStroke: Float,
    ) {
        val h = boltHeight
        val w = boltHeight * 0.72f
        val path = Path().apply {
            moveTo(cx + w * 0.16f, cy - h * 0.52f)
            lineTo(cx - w * 0.44f, cy + h * 0.06f)
            lineTo(cx - w * 0.02f, cy + h * 0.06f)
            lineTo(cx - w * 0.18f, cy + h * 0.52f)
            lineTo(cx + w * 0.44f, cy - h * 0.06f)
            lineTo(cx + w * 0.02f, cy - h * 0.06f)
            close()
        }
        val cutoutPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = COLOR_BG
            style = Paint.Style.FILL_AND_STROKE
            strokeWidth = cutoutStroke
            strokeJoin = Paint.Join.ROUND
        }
        val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = COLOR_WHITE
            style = Paint.Style.FILL
        }
        canvas.drawPath(path, cutoutPaint)
        canvas.drawPath(path, fillPaint)
    }

    private fun withAlpha(color: Int, alpha: Int): Int =
        (color and 0x00FFFFFF) or ((alpha and 0xFF) shl 24)

    private fun drawDeviceIcon(
        canvas: Canvas,
        kind: String,
        cx: Float,
        cy: Float,
        s: Float,
        color: Int,
        active: Boolean = true,
    ) {
        val strokeW = (s * 0.135f).coerceAtLeast(1.4f)
        val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.color = color
            style = Paint.Style.STROKE
            strokeWidth = strokeW
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
        }
        val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.color = color
            style = Paint.Style.FILL
        }
        val rect = RectF()

        when (kind.lowercase()) {
            "laptop" -> {
                val screenFill = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    this.color = withAlpha(color, if (active) 0x38 else 0x1E)
                    style = Paint.Style.FILL
                }
                rect.set(cx - s * 0.72f, cy - s * 0.48f, cx + s * 0.72f, cy + s * 0.30f)
                val screenR = s * 0.10f
                canvas.drawRoundRect(rect, screenR, screenR, screenFill)
                canvas.drawRoundRect(rect, screenR, screenR, strokePaint)
                rect.set(cx - s * 0.14f, cy - s * 0.48f, cx + s * 0.14f, cy - s * 0.39f)
                canvas.drawRoundRect(rect, s * 0.04f, s * 0.04f, fillPaint)
                rect.set(cx - s * 0.96f, cy + s * 0.34f, cx + s * 0.96f, cy + s * 0.49f)
                canvas.drawRoundRect(rect, s * 0.075f, s * 0.075f, fillPaint)
            }
            "phone" -> {
                val screenFill = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    this.color = withAlpha(color, if (active) 0x22 else 0x14)
                    style = Paint.Style.FILL
                }
                rect.set(cx - s * 0.41f, cy - s * 0.76f, cx + s * 0.41f, cy + s * 0.76f)
                val phoneR = s * 0.18f
                canvas.drawRoundRect(rect, phoneR, phoneR, screenFill)
                canvas.drawRoundRect(rect, phoneR, phoneR, strokePaint)
                rect.set(cx - s * 0.14f, cy - s * 0.62f, cx + s * 0.14f, cy - s * 0.55f)
                canvas.drawRoundRect(rect, s * 0.035f, s * 0.035f, fillPaint)
                val homePaint = Paint(fillPaint).apply { this.color = withAlpha(color, 0xB8) }
                rect.set(cx - s * 0.17f, cy + s * 0.61f, cx + s * 0.17f, cy + s * 0.655f)
                canvas.drawRoundRect(rect, s * 0.025f, s * 0.025f, homePaint)
            }
            "headphones" -> {
                val bandPaint = Paint(strokePaint).apply { strokeWidth = strokeW * 1.18f }
                rect.set(cx - s * 0.61f, cy - s * 0.65f, cx + s * 0.61f, cy + s * 0.58f)
                canvas.drawArc(rect, 174f, 192f, false, bandPaint)
                val cupHalfW = s * 0.15f
                val cupHalfH = s * 0.285f
                val lx = cx - s * 0.465f
                val ly = cy + s * 0.34f
                canvas.save()
                canvas.rotate(-11f, lx, ly)
                rect.set(lx - cupHalfW, ly - cupHalfH, lx + cupHalfW, ly + cupHalfH)
                canvas.drawRoundRect(rect, s * 0.145f, s * 0.21f, fillPaint)
                canvas.restore()
                val rx = cx + s * 0.465f
                val ry = cy + s * 0.34f
                canvas.save()
                canvas.rotate(11f, rx, ry)
                rect.set(rx - cupHalfW, ry - cupHalfH, rx + cupHalfW, ry + cupHalfH)
                canvas.drawRoundRect(rect, s * 0.145f, s * 0.21f, fillPaint)
                canvas.restore()
            }
            "earbuds" -> {
                // Sleek left and right stem earbuds.
                // Left earbud
                rect.set(cx - s * 0.68f, cy - s * 0.56f, cx - s * 0.14f, cy - s * 0.06f)
                canvas.drawRoundRect(rect, s * 0.25f, s * 0.25f, fillPaint)
                rect.set(cx - s * 0.36f, cy - s * 0.20f, cx - s * 0.16f, cy + s * 0.64f)
                canvas.drawRoundRect(rect, s * 0.10f, s * 0.10f, fillPaint)
                // Right earbud
                rect.set(cx + s * 0.14f, cy - s * 0.56f, cx + s * 0.68f, cy - s * 0.06f)
                canvas.drawRoundRect(rect, s * 0.25f, s * 0.25f, fillPaint)
                rect.set(cx + s * 0.16f, cy - s * 0.20f, cx + s * 0.36f, cy + s * 0.64f)
                canvas.drawRoundRect(rect, s * 0.10f, s * 0.10f, fillPaint)
            }
            "watch" -> {
                // Rounded square watch face + top/bottom strap stubs + digital crown.
                rect.set(cx - s * 0.27f, cy - s * 0.78f, cx + s * 0.27f, cy - s * 0.44f)
                canvas.drawRoundRect(rect, s * 0.08f, s * 0.08f, fillPaint)
                rect.set(cx - s * 0.27f, cy + s * 0.44f, cx + s * 0.27f, cy + s * 0.78f)
                canvas.drawRoundRect(rect, s * 0.08f, s * 0.08f, fillPaint)
                rect.set(cx - s * 0.46f, cy - s * 0.46f, cx + s * 0.46f, cy + s * 0.46f)
                canvas.drawRoundRect(rect, s * 0.19f, s * 0.19f, strokePaint)
                rect.set(cx + s * 0.49f, cy - s * 0.22f, cx + s * 0.62f, cy + s * 0.06f)
                canvas.drawRoundRect(rect, s * 0.05f, s * 0.05f, fillPaint)
            }
            "speaker" -> {
                rect.set(cx - s * 0.46f, cy - s * 0.70f, cx + s * 0.46f, cy + s * 0.70f)
                canvas.drawRoundRect(rect, s * 0.18f, s * 0.18f, strokePaint)
                canvas.drawCircle(cx, cy - s * 0.32f, s * 0.11f, fillPaint)
                val wooferPaint = Paint(strokePaint).apply { strokeWidth = strokeW * 0.85f }
                canvas.drawCircle(cx, cy + s * 0.22f, s * 0.24f, wooferPaint)
            }
            "keyboard" -> {
                val kbPaint = Paint(strokePaint).apply { strokeWidth = strokeW * 0.92f }
                rect.set(cx - s * 0.80f, cy - s * 0.44f, cx + s * 0.80f, cy + s * 0.44f)
                canvas.drawRoundRect(rect, s * 0.14f, s * 0.14f, kbPaint)
                val dotR = s * 0.075f
                val xs = floatArrayOf(-0.46f, -0.15f, 0.15f, 0.46f)
                for (kx in xs) {
                    canvas.drawCircle(cx + s * kx, cy - s * 0.14f, dotR, fillPaint)
                }
                rect.set(cx - s * 0.38f, cy + s * 0.10f, cx + s * 0.38f, cy + s * 0.23f)
                canvas.drawRoundRect(rect, s * 0.06f, s * 0.06f, fillPaint)
            }
            "mouse" -> {
                rect.set(cx - s * 0.42f, cy - s * 0.68f, cx + s * 0.42f, cy + s * 0.68f)
                canvas.drawRoundRect(rect, s * 0.42f, s * 0.42f, strokePaint)
                rect.set(cx - s * 0.07f, cy - s * 0.42f, cx + s * 0.07f, cy - s * 0.14f)
                canvas.drawRoundRect(rect, s * 0.07f, s * 0.07f, fillPaint)
            }
            else -> {
                // Clean Bluetooth rune for generic accessories.
                val btPaint = Paint(strokePaint).apply { strokeWidth = strokeW * 0.92f }
                val path = Path().apply {
                    moveTo(cx - s * 0.34f, cy - s * 0.30f)
                    lineTo(cx + s * 0.34f, cy + s * 0.30f)
                    lineTo(cx, cy + s * 0.62f)
                    lineTo(cx, cy - s * 0.62f)
                    lineTo(cx + s * 0.34f, cy - s * 0.30f)
                    lineTo(cx - s * 0.34f, cy + s * 0.30f)
                }
                canvas.drawPath(path, btPaint)
            }
        }
    }

    /**
     * Renders a smooth AirBridge-blue Screen Time trend curve (multi-day) or today's cumulative
     * hourly curve with vertical gradient fill, dashed average reference line, glowing today dot,
     * and clean minimal axis labels.
     */
    fun renderScreenTimeChart(
        widthPx: Int,
        heightPx: Int,
        dailySeconds: List<Pair<String, Long>>,
        hourlySeconds: List<Long>,
        averageSeconds: Long?,
        currentHour: Int,
        density: Float = 3f,
    ): Bitmap {
        val (w, h) = clampBitmapSize(widthPx, heightPx)
        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)

        val effectiveScale = min(w.toFloat() / widthPx.coerceAtLeast(1), h.toFloat() / heightPx.coerceAtLeast(1))
        val d = (density * effectiveScale).coerceAtLeast(1f)

        val useDaily = dailySeconds.size >= 2
        val values: List<Float>
        val labels: List<String>

        if (useDaily) {
            values = dailySeconds.map { it.second.coerceAtLeast(0L).toFloat() }
            labels = dailySeconds.mapIndexed { idx, (dayKey, _) ->
                if (idx == dailySeconds.lastIndex) "Today" else weekdayAbbrev(dayKey)
            }
        } else {
            val endHour = currentHour.coerceIn(1, 23)
            var running = 0L
            val cum = ArrayList<Float>(endHour + 1)
            for (hr in 0..endHour) {
                running += hourlySeconds.getOrNull(hr)?.coerceAtLeast(0L) ?: 0L
                cum.add(running.toFloat())
            }
            values = cum
            labels = List(endHour + 1) { hr ->
                when {
                    hr == 0 -> "0h"
                    hr == endHour -> "Now"
                    endHour >= 6 && hr == endHour / 2 -> "${hr}h"
                    else -> ""
                }
            }
        }

        val labelPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = COLOR_CHART_LABEL
            textSize = (9.5f * d).coerceIn(8f, h * 0.22f)
            typeface = Typeface.create("sans-serif", Typeface.NORMAL)
        }
        val fm = labelPaint.fontMetrics
        val labelH = fm.descent - fm.ascent

        val padLeft = 8f * d
        val padRight = 10f * d
        val padTop = 8f * d
        val padBottom = labelH + 5f * d

        val chartLeft = padLeft
        val chartRight = (w - padRight).coerceAtLeast(chartLeft + 10f)
        val chartTop = padTop
        val chartBottom = (h - padBottom).coerceAtLeast(chartTop + 10f)
        val chartW = chartRight - chartLeft
        val chartH = chartBottom - chartTop

        val avgVal = if (useDaily) averageSeconds?.takeIf { it > 0L }?.toFloat() else null
        val maxVal = maxOf(
            values.maxOrNull() ?: 0f,
            avgVal ?: 0f,
            60f,
        ) * 1.12f

        val n = values.size
        val xs = FloatArray(n) { i ->
            if (n == 1) chartRight else chartLeft + chartW * i / (n - 1).toFloat()
        }
        val ys = FloatArray(n) { i ->
            val ratio = (values[i] / maxVal).coerceIn(0f, 1f)
            chartBottom - ratio * chartH
        }

        // Subtle baseline.
        val basePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = 0x268E8E93
            strokeWidth = 1f * d
        }
        canvas.drawLine(chartLeft, chartBottom, chartRight, chartBottom, basePaint)

        // Dashed horizontal average reference line (multi-day mode).
        if (avgVal != null) {
            val avgY = chartBottom - (avgVal / maxVal).coerceIn(0f, 1f) * chartH
            val avgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = COLOR_CHART_AVG
                style = Paint.Style.STROKE
                strokeWidth = 1.15f * d
                pathEffect = DashPathEffect(floatArrayOf(4f * d, 3.5f * d), 0f)
            }
            val avgPath = Path().apply {
                moveTo(chartLeft, avgY)
                lineTo(chartRight, avgY)
            }
            canvas.drawPath(avgPath, avgPaint)
        }

        // Smooth monotone cubic curve + vertical gradient fill.
        if (n >= 2) {
            val linePath = buildMonotonePath(xs, ys, chartTop, chartBottom)
            val fillPath = Path(linePath).apply {
                lineTo(xs[n - 1], chartBottom)
                lineTo(xs[0], chartBottom)
                close()
            }
            val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                style = Paint.Style.FILL
                shader = LinearGradient(
                    0f,
                    chartTop,
                    0f,
                    chartBottom,
                    COLOR_CHART_FILL_TOP,
                    COLOR_CHART_FILL_BOTTOM,
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawPath(fillPath, fillPaint)

            val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = COLOR_CHART_BLUE
                style = Paint.Style.STROKE
                strokeWidth = 2.4f * d
                strokeCap = Paint.Cap.ROUND
                strokeJoin = Paint.Join.ROUND
            }
            canvas.drawPath(linePath, strokePaint)
        }

        // Bright today / now dot with soft outer halo.
        if (n >= 1) {
            val endX = xs[n - 1]
            val endY = ys[n - 1]
            val haloPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = COLOR_CHART_HALO
                style = Paint.Style.FILL
            }
            val dotPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = COLOR_CHART_BLUE
                style = Paint.Style.FILL
            }
            val innerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = COLOR_WHITE_HIGHLIGHT
                style = Paint.Style.FILL
            }
            canvas.drawCircle(endX, endY, 5.8f * d, haloPaint)
            canvas.drawCircle(endX, endY, 3.1f * d, dotPaint)
            canvas.drawCircle(endX, endY, 1.15f * d, innerPaint)
        }

        // Minimal bottom axis labels.
        val labelY = h - fm.descent - 1f * d
        for (i in labels.indices) {
            val text = labels[i]
            if (text.isEmpty()) continue
            val halfW = labelPaint.measureText(text) / 2f
            val tx = xs[i].coerceIn(halfW + 2f * d, w - halfW - 2f * d)
            labelPaint.textAlign = Paint.Align.CENTER
            canvas.drawText(text, tx, labelY, labelPaint)
        }

        return bmp
    }

    /** Fritsch-Carlson monotone cubic Hermite spline so curves never overshoot below zero. */
    private fun buildMonotonePath(xs: FloatArray, ys: FloatArray, minY: Float, maxY: Float): Path {
        val n = xs.size
        val path = Path()
        path.moveTo(xs[0], ys[0])
        if (n == 2) {
            path.lineTo(xs[1], ys[1])
            return path
        }
        val dx = FloatArray(n - 1) { i -> (xs[i + 1] - xs[i]).coerceAtLeast(0.001f) }
        val slopes = FloatArray(n - 1) { i -> (ys[i + 1] - ys[i]) / dx[i] }
        val tangents = FloatArray(n)
        tangents[0] = slopes[0]
        tangents[n - 1] = slopes[n - 2]
        for (i in 1 until n - 1) {
            val s0 = slopes[i - 1]
            val s1 = slopes[i]
            tangents[i] = if (s0 * s1 <= 0f) 0f else (s0 + s1) * 0.5f
        }
        // Clamp tangents to preserve monotonicity.
        for (i in 0 until n - 1) {
            val m = slopes[i]
            if (abs(m) < 1e-5f) {
                tangents[i] = 0f
                tangents[i + 1] = 0f
            } else {
                val a = tangents[i] / m
                val b = tangents[i + 1] / m
                val h = a * a + b * b
                if (h > 9f) {
                    val t = 3f / sqrt(h)
                    tangents[i] = t * a * m
                    tangents[i + 1] = t * b * m
                }
            }
        }
        for (i in 0 until n - 1) {
            val step = dx[i] / 3f
            val c1x = xs[i] + step
            val c1y = (ys[i] + tangents[i] * step).coerceIn(minY, maxY)
            val c2x = xs[i + 1] - step
            val c2y = (ys[i + 1] - tangents[i + 1] * step).coerceIn(minY, maxY)
            path.cubicTo(c1x, c1y, c2x, c2y, xs[i + 1], ys[i + 1])
        }
        return path
    }

    private fun weekdayAbbrev(dayKey: String): String = try {
        LocalDate.parse(dayKey).dayOfWeek.getDisplayName(TextStyle.SHORT, Locale.getDefault())
    } catch (_: Throwable) {
        dayKey.takeLast(2)
    }
}
