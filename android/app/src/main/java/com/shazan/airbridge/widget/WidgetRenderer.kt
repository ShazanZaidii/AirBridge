package com.shazan.airbridge.widget

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.DashPathEffect
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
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
 * - Native macOS frosted dark-glass circular Batteries widget (1 row of 4 slots, or 2 rows for 5–8 devices)
 * - Matching frosted dark-glass Screen Time widget with luminous trend curve, monogram app rows,
 *   and height-adaptive layout math guaranteed never to clip or leave dead space.
 */
object WidgetRenderer {
    // Frosted dark glass palette (matches macOS dark vibrancy glass so wallpaper softly glows through).
    private const val GLASS_TOP = 0xC228282C.toInt()
    private const val GLASS_MID = 0xB81E1E22.toInt()
    private const val GLASS_BOTTOM = 0xC417171A.toInt()
    private const val GLASS_SHEEN_START = 0x22FFFFFF
    private const val GLASS_SHEEN_MID = 0x09FFFFFF
    private const val GLASS_SHEEN_END = 0x00FFFFFF
    private const val GLASS_RIM_TOP = 0x44FFFFFF
    private const val GLASS_RIM_MID = 0x18FFFFFF
    private const val GLASS_RIM_BOTTOM = 0x10FFFFFF
    private const val GLASS_LOWER_WASH = 0x30000000
    private const val GLASS_HAIRLINE = 0x24FFFFFF

    // Batteries widget colors.
    private const val COLOR_TRACK = 0x8A48484D.toInt()
    private const val COLOR_GREEN = 0xFF30D158.toInt()
    private const val COLOR_RED = 0xFFFF453A.toInt()
    private const val COLOR_OFFLINE_ARC = 0xFF636366.toInt()
    private const val COLOR_ICON_ACTIVE = 0xFFEBEBF0.toInt()
    private const val COLOR_ICON_OFFLINE = 0xFF8E8E93.toInt()
    private const val COLOR_TEXT_ACTIVE = 0xFFF5F5F7.toInt()
    private const val COLOR_TEXT_OFFLINE = 0xFF8E8E93.toInt()
    private const val COLOR_WHITE = 0xFFFFFFFF.toInt()

    // Screen Time widget colors.
    private const val COLOR_HEADLINE = 0xFFF5F5F7.toInt()
    private const val COLOR_SUBTITLE = 0xFFAEAEB2.toInt()
    private const val COLOR_MUTED = 0xFF8E8E93.toInt()
    private const val COLOR_APP_NAME = 0xFFF2F2F7.toInt()
    private const val COLOR_BAR_TRACK = 0x1EFFFFFF

    private const val COLOR_DELTA_DOWN_TEXT = 0xFF34D759.toInt()
    private const val COLOR_DELTA_DOWN_BG = 0x2930D158
    private const val COLOR_DELTA_DOWN_BORDER = 0x4030D158
    private const val COLOR_DELTA_UP_TEXT = 0xFFFF9F0A.toInt()
    private const val COLOR_DELTA_UP_BG = 0x29FF9F0A
    private const val COLOR_DELTA_UP_BORDER = 0x40FF9F0A
    private const val COLOR_DELTA_EVEN_TEXT = 0xFFAEAEB2.toInt()
    private const val COLOR_DELTA_EVEN_BG = 0x24AEAEB2
    private const val COLOR_DELTA_EVEN_BORDER = 0x38AEAEB2

    private const val COLOR_CHART_BLUE = 0xFF5C9EFF.toInt()
    private const val COLOR_CHART_BLUE_LIGHT = 0xFF82B6FF.toInt()
    private const val COLOR_CHART_GLOW = 0x305C9EFF
    private const val COLOR_CHART_FILL_TOP = 0x545C9EFF
    private const val COLOR_CHART_FILL_MID = 0x0A5C9EFF
    private const val COLOR_CHART_FILL_BOTTOM = 0x005C9EFF
    private const val COLOR_CHART_HALO = 0x455C9EFF
    private const val COLOR_CHART_GRID = 0x18FFFFFF
    private const val COLOR_CHART_AVG = 0x66AEAEB2
    private const val COLOR_CHART_AVG_TAG = 0x80AEAEB2.toInt()
    private const val COLOR_CHART_TODAY_LABEL = 0xFFD1D1D6.toInt()
    private const val COLOR_WHITE_HIGHLIGHT = 0xF0FFFFFF.toInt()

    private val APP_ACCENT_PALETTE = intArrayOf(
        0xFF5C9EFF.toInt(), // AirBridge blue
        0xFFBF5AF2.toInt(), // Purple
        0xFFFF375F.toInt(), // Rose
        0xFF30D158.toInt(), // Green
        0xFFFF9F0A.toInt(), // Amber
        0xFF64D2FF.toInt(), // Cyan
    )

    private const val MAX_BITMAP_PIXELS = 580_000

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

    private data class GlassFrame(
        val rect: RectF,
        val path: Path,
        val radius: Float,
    )

    private fun drawFrostedGlassBackground(canvas: Canvas, w: Int, h: Int, d: Float): GlassFrame {
        val inset = 0.5f * d
        val radius = (26f * d).coerceAtMost(min(w, h) * 0.44f)
        val rect = RectF(inset, inset, w - inset, h - inset)
        val path = Path().apply { addRoundRect(rect, radius, radius, Path.Direction.CW) }

        val basePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            shader = LinearGradient(
                0f,
                rect.top,
                0f,
                rect.bottom,
                intArrayOf(GLASS_TOP, GLASS_MID, GLASS_BOTTOM),
                floatArrayOf(0f, 0.50f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawPath(path, basePaint)

        // Subtle diagonal top-left glass specular sheen across upper 42% of the card.
        val save = canvas.save()
        canvas.clipPath(path)
        val sheenPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            shader = LinearGradient(
                rect.left,
                rect.top,
                rect.left + rect.width() * 0.35f,
                rect.top + rect.height() * 0.42f,
                intArrayOf(GLASS_SHEEN_START, GLASS_SHEEN_MID, GLASS_SHEEN_END),
                floatArrayOf(0f, 0.48f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawRect(rect, sheenPaint)
        canvas.restoreToCount(save)

        return GlassFrame(rect, path, radius)
    }

    private fun drawFrostedGlassRim(canvas: Canvas, frame: GlassFrame, d: Float) {
        val strokeW = (1f * d).coerceAtLeast(1f)
        val half = strokeW * 0.5f
        val rimRect = RectF(
            frame.rect.left + half,
            frame.rect.top + half,
            frame.rect.right - half,
            frame.rect.bottom - half,
        )
        val rimPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = strokeW
            shader = LinearGradient(
                0f,
                rimRect.top,
                0f,
                rimRect.bottom,
                intArrayOf(GLASS_RIM_TOP, GLASS_RIM_MID, GLASS_RIM_BOTTOM),
                floatArrayOf(0f, 0.45f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawRoundRect(rimRect, (frame.radius - half).coerceAtLeast(0f), (frame.radius - half).coerceAtLeast(0f), rimPaint)
    }

    /**
     * Renders the native macOS frosted dark-glass Batteries widget onto an ARGB_8888 bitmap.
     * - <= 4 entries: 1 row of 4 ring slots (remaining slots render subtle empty frosted ring tracks).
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

        val glass = drawFrostedGlassBackground(canvas, w, h, d)

        val shown = entries.take(WidgetFormat.MAX_BATTERY_ROWS)
        val rows = if (shown.size > 4) 2 else 1
        val cols = 4

        val padX = (w * 0.048f).coerceAtLeast(10f * d)
        val padY = if (rows == 1) (h * 0.08f).coerceAtLeast(6f * d) else (h * 0.05f).coerceAtLeast(4f * d)
        val colGap = (w * 0.032f).coerceAtLeast(5f * d)
        val rowGap = if (rows == 2) (h * 0.045f).coerceAtLeast(4f * d) else 0f

        val cellW = (w - 2f * padX - colGap * (cols - 1)) / cols
        val cellH = (h - 2f * padY - rowGap * (rows - 1)) / rows

        var ringDia = min(cellW * 0.90f, cellH * 0.66f).coerceAtLeast(18f * d)
        var strokeW = (ringDia * 0.118f).coerceAtLeast(2.4f * d)
        var textSize = (ringDia * 0.27f).coerceIn(
            if (rows == 1) 11f * d else 9f * d,
            if (rows == 1) 16f * d else 12.5f * d,
        )
        var textGap = (ringDia * 0.11f).coerceAtLeast(3f * d)
        var topBoltHeadroom = strokeW * 0.55f

        val textPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.textSize = textSize
            textAlign = Paint.Align.CENTER
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            fontFeatureSettings = "tnum"
        }
        var fm = textPaint.fontMetrics
        var textHeight = fm.descent - fm.ascent
        var blockH = topBoltHeadroom + ringDia + textGap + textHeight
        if (blockH > cellH && cellH > 0f) {
            val shrink = (cellH / blockH).coerceIn(0.62f, 1f)
            ringDia *= shrink
            strokeW = (ringDia * 0.118f).coerceAtLeast(2.1f * d)
            textSize = (textSize * shrink).coerceAtLeast(8.5f * d)
            textGap = (ringDia * 0.105f).coerceAtLeast(2.5f * d)
            topBoltHeadroom = strokeW * 0.52f
            textPaint.textSize = textSize
            fm = textPaint.fontMetrics
            textHeight = fm.descent - fm.ascent
            blockH = topBoltHeadroom + ringDia + textGap + textHeight
        }
        val radius = (ringDia - strokeW) / 2f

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

                val entry = shown.getOrNull(idx)
                if (entry == null) {
                    canvas.drawCircle(cx, cy, radius, trackPaint)
                    continue
                }

                val pct = WidgetFormat.clampPercent(entry.pct)
                val active = entry.isLocal || entry.connected
                arcPaint.color = when {
                    !active -> COLOR_OFFLINE_ARC
                    pct <= 20 && !entry.charging -> COLOR_RED
                    else -> COLOR_GREEN
                }

                if (entry.charging) {
                    // Punch a clean transparent gap through ONLY the ring layer so frosted glass stays visible behind the bolt.
                    val layerPad = radius + strokeW * 2.5f
                    val save = canvas.saveLayer(cx - layerPad, cy - layerPad, cx + layerPad, cy + layerPad, null)
                    canvas.drawCircle(cx, cy, radius, trackPaint)
                    drawProgressArc(canvas, oval, cx, cy, radius, pct, arcPaint)
                    punchChargingBoltCutout(canvas, cx, cy - radius, strokeW * 2.22f, strokeW * 0.56f)
                    canvas.restoreToCount(save)
                    drawChargingBoltFill(canvas, cx, cy - radius, strokeW * 2.22f)
                } else {
                    canvas.drawCircle(cx, cy, radius, trackPaint)
                    drawProgressArc(canvas, oval, cx, cy, radius, pct, arcPaint)
                }

                // Centered native macOS vector device icon.
                val iconColor = if (active) COLOR_ICON_ACTIVE else COLOR_ICON_OFFLINE
                val innerR = radius - strokeW * 0.5f
                drawDeviceIcon(canvas, entry.resolvedKind(), cx, cy, innerR * 0.62f, iconColor, active)

                // Percentage closely tucked beneath the ring.
                textPaint.color = if (active) COLOR_TEXT_ACTIVE else COLOR_TEXT_OFFLINE
                canvas.drawText(WidgetFormat.formatPercent(pct), cx, textBaseline, textPaint)
            }
        }

        drawFrostedGlassRim(canvas, glass, d)
        return bmp
    }

    private fun drawProgressArc(
        canvas: Canvas,
        oval: RectF,
        cx: Float,
        cy: Float,
        radius: Float,
        pct: Int,
        paint: Paint,
    ) {
        if (pct >= 100) {
            canvas.drawCircle(cx, cy, radius, paint)
        } else if (pct > 0) {
            val sweep = (360f * pct / 100f).coerceAtLeast(2f)
            canvas.drawArc(oval, -90f, sweep, false, paint)
        }
    }

    private fun buildBoltPath(cx: Float, cy: Float, boltHeight: Float): Path {
        val h = boltHeight
        val w = boltHeight * 0.70f
        return Path().apply {
            moveTo(cx + w * 0.18f, cy - h * 0.54f)
            lineTo(cx - w * 0.48f, cy + h * 0.05f)
            lineTo(cx - w * 0.03f, cy + h * 0.05f)
            lineTo(cx - w * 0.18f, cy + h * 0.54f)
            lineTo(cx + w * 0.48f, cy - h * 0.05f)
            lineTo(cx + w * 0.03f, cy - h * 0.05f)
            close()
        }
    }

    private fun punchChargingBoltCutout(
        canvas: Canvas,
        cx: Float,
        cy: Float,
        boltHeight: Float,
        cutoutStroke: Float,
    ) {
        val path = buildBoltPath(cx, cy, boltHeight)
        val clearPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            xfermode = PorterDuffXfermode(PorterDuff.Mode.CLEAR)
            style = Paint.Style.FILL_AND_STROKE
            strokeWidth = cutoutStroke
            strokeJoin = Paint.Join.ROUND
        }
        canvas.drawPath(path, clearPaint)
    }

    private fun drawChargingBoltFill(canvas: Canvas, cx: Float, cy: Float, boltHeight: Float) {
        val path = buildBoltPath(cx, cy, boltHeight)
        val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = COLOR_WHITE
            style = Paint.Style.FILL
        }
        canvas.drawPath(path, fillPaint)
    }

    private fun drawDeviceIcon(
        canvas: Canvas,
        kind: String,
        cx: Float,
        cy: Float,
        s: Float,
        color: Int,
        active: Boolean,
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
                // Native macOS laptopcomputer: translucent filled display + crisp outer bezel + top notch + wider base lip.
                val screenFill = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    this.color = withAlpha(color, if (active) 0x38 else 0x1E)
                    style = Paint.Style.FILL
                }
                rect.set(cx - s * 0.72f, cy - s * 0.48f, cx + s * 0.72f, cy + s * 0.30f)
                val screenR = s * 0.10f
                canvas.drawRoundRect(rect, screenR, screenR, screenFill)
                canvas.drawRoundRect(rect, screenR, screenR, strokePaint)

                // Tiny centered MacBook display notch.
                rect.set(cx - s * 0.14f, cy - s * 0.48f, cx + s * 0.14f, cy - s * 0.39f)
                canvas.drawRoundRect(rect, s * 0.04f, s * 0.04f, fillPaint)

                // Sleek wider base lip sitting right beneath the display bezel.
                rect.set(cx - s * 0.96f, cy + s * 0.34f, cx + s * 0.96f, cy + s * 0.49f)
                canvas.drawRoundRect(rect, s * 0.075f, s * 0.075f, fillPaint)
            }
            "phone" -> {
                // Native macOS iphone: 0.54 aspect bezel + subtle translucent screen fill + speaker pill + home indicator.
                val screenFill = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    this.color = withAlpha(color, if (active) 0x22 else 0x14)
                    style = Paint.Style.FILL
                }
                rect.set(cx - s * 0.41f, cy - s * 0.76f, cx + s * 0.41f, cy + s * 0.76f)
                val phoneR = s * 0.18f
                canvas.drawRoundRect(rect, phoneR, phoneR, screenFill)
                canvas.drawRoundRect(rect, phoneR, phoneR, strokePaint)

                // Top speaker / Dynamic Island pill.
                rect.set(cx - s * 0.14f, cy - s * 0.62f, cx + s * 0.14f, cy - s * 0.55f)
                canvas.drawRoundRect(rect, s * 0.035f, s * 0.035f, fillPaint)

                // Subtle bottom home indicator bar.
                val homePaint = Paint(fillPaint).apply { this.color = withAlpha(color, 0xB8) }
                rect.set(cx - s * 0.17f, cy + s * 0.61f, cx + s * 0.17f, cy + s * 0.655f)
                canvas.drawRoundRect(rect, s * 0.025f, s * 0.025f, homePaint)
            }
            "headphones" -> {
                // Authentic Apple headphones silhouette: smooth arched headband + slightly inward-angled soft-teardrop earcups.
                val bandPaint = Paint(strokePaint).apply { strokeWidth = strokeW * 1.18f }
                rect.set(cx - s * 0.61f, cy - s * 0.65f, cx + s * 0.61f, cy + s * 0.58f)
                canvas.drawArc(rect, 174f, 192f, false, bandPaint)

                // Left inward-angled soft-teardrop earcup.
                val cupHalfW = s * 0.15f
                val cupHalfH = s * 0.285f
                val lx = cx - s * 0.465f
                val ly = cy + s * 0.34f
                canvas.save()
                canvas.rotate(-11f, lx, ly)
                rect.set(lx - cupHalfW, ly - cupHalfH, lx + cupHalfW, ly + cupHalfH)
                canvas.drawRoundRect(rect, s * 0.145f, s * 0.21f, fillPaint)
                canvas.restore()

                // Right inward-angled soft-teardrop earcup.
                val rx = cx + s * 0.465f
                val ry = cy + s * 0.34f
                canvas.save()
                canvas.rotate(11f, rx, ry)
                rect.set(rx - cupHalfW, ry - cupHalfH, rx + cupHalfW, ry + cupHalfH)
                canvas.drawRoundRect(rect, s * 0.145f, s * 0.21f, fillPaint)
                canvas.restore()
            }
            "earbuds" -> {
                // Sleek left and right AirPods stem earbuds.
                rect.set(cx - s * 0.68f, cy - s * 0.56f, cx - s * 0.14f, cy - s * 0.06f)
                canvas.drawRoundRect(rect, s * 0.25f, s * 0.25f, fillPaint)
                rect.set(cx - s * 0.36f, cy - s * 0.20f, cx - s * 0.16f, cy + s * 0.64f)
                canvas.drawRoundRect(rect, s * 0.10f, s * 0.10f, fillPaint)

                rect.set(cx + s * 0.14f, cy - s * 0.56f, cx + s * 0.68f, cy - s * 0.06f)
                canvas.drawRoundRect(rect, s * 0.25f, s * 0.25f, fillPaint)
                rect.set(cx + s * 0.16f, cy - s * 0.20f, cx + s * 0.36f, cy + s * 0.64f)
                canvas.drawRoundRect(rect, s * 0.10f, s * 0.10f, fillPaint)
            }
            "watch" -> {
                val faceFill = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    this.color = withAlpha(color, if (active) 0x22 else 0x14)
                    style = Paint.Style.FILL
                }
                rect.set(cx - s * 0.27f, cy - s * 0.78f, cx + s * 0.27f, cy - s * 0.44f)
                canvas.drawRoundRect(rect, s * 0.08f, s * 0.08f, fillPaint)
                rect.set(cx - s * 0.27f, cy + s * 0.44f, cx + s * 0.27f, cy + s * 0.78f)
                canvas.drawRoundRect(rect, s * 0.08f, s * 0.08f, fillPaint)
                rect.set(cx - s * 0.46f, cy - s * 0.46f, cx + s * 0.46f, cy + s * 0.46f)
                canvas.drawRoundRect(rect, s * 0.19f, s * 0.19f, faceFill)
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
     * Renders the complete frosted dark-glass Screen Time widget end-to-end at exact live launcher
     * dimensions ([widthDp] x [heightDp]), using [WidgetFormat.computeScreenTimeLayout] so rows
     * scale dynamically without clipping or empty bottom voids.
     */
    fun renderScreenTimeWidget(
        summary: CombinedScreenTimeSummary?,
        widthDp: Float,
        heightDp: Float,
        widthPx: Int,
        heightPx: Int,
        currentHour: Int,
        todayLabel: String,
        allDevicesLabel: String,
        vsAvgLabel: String,
        titleLabel: String,
        noPermissionLabel: String,
        emptyLabel: String,
    ): Bitmap {
        val (w, h) = clampBitmapSize(widthPx, heightPx)
        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)

        val safeWDp = widthDp.coerceAtLeast(140f)
        val safeHDp = heightDp.coerceAtLeast(88f)
        val d = min(w.toFloat() / safeWDp, h.toFloat() / safeHDp).coerceAtLeast(1f)

        val glass = drawFrostedGlassBackground(canvas, w, h, d)

        if (summary == null) {
            drawScreenTimePlaceholder(canvas, w, h, d, titleLabel, noPermissionLabel)
            drawFrostedGlassRim(canvas, glass, d)
            return bmp
        }

        val layout = WidgetFormat.computeScreenTimeLayout(
            widthDp = safeWDp,
            heightDp = safeHDp,
            appCount = summary.topApps.size,
            deviceTotalsCount = summary.deviceTotals.size,
        )

        val padX = layout.padX * d
        val contentLeft = padX
        val contentRight = w - padX
        val contentW = (contentRight - contentLeft).coerceAtLeast(40f)

        // 1. Upper Hero Header (headline total + subtitle left, translucent delta pill right).
        var rightReservedW = 0f
        val delta = summary.deltaPercent
        if (delta != null) {
            val deltaText = WidgetFormat.formatDelta(delta)
            val badgeTextSize = (if (safeHDp < 140f) 10.5f else 11.5f) * d
            val badgeTextPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = badgeTextSize
                typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
                fontFeatureSettings = "tnum"
                color = when {
                    delta < 0 -> COLOR_DELTA_DOWN_TEXT
                    delta > 0 -> COLOR_DELTA_UP_TEXT
                    else -> COLOR_DELTA_EVEN_TEXT
                }
            }
            val badgeFm = badgeTextPaint.fontMetrics
            val badgeTextW = badgeTextPaint.measureText(deltaText)
            val badgeTextH = badgeFm.descent - badgeFm.ascent
            val pillPadH = 8f * d
            val pillPadV = 2.8f * d
            val pillW = badgeTextW + 2f * pillPadH
            val pillH = badgeTextH + 2f * pillPadV
            val pillLeft = contentRight - pillW
            val pillTop = layout.topPad * d + 2f * d
            val pillRect = RectF(pillLeft, pillTop, contentRight, pillTop + pillH)
            val pillR = pillH * 0.5f

            val pillBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                style = Paint.Style.FILL
                color = when {
                    delta < 0 -> COLOR_DELTA_DOWN_BG
                    delta > 0 -> COLOR_DELTA_UP_BG
                    else -> COLOR_DELTA_EVEN_BG
                }
            }
            val pillBorderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                style = Paint.Style.STROKE
                strokeWidth = (0.75f * d).coerceAtLeast(1f)
                color = when {
                    delta < 0 -> COLOR_DELTA_DOWN_BORDER
                    delta > 0 -> COLOR_DELTA_UP_BORDER
                    else -> COLOR_DELTA_EVEN_BORDER
                }
            }
            canvas.drawRoundRect(pillRect, pillR, pillR, pillBgPaint)
            canvas.drawRoundRect(pillRect, pillR, pillR, pillBorderPaint)

            val badgeBaseline = pillRect.centerY() - (badgeFm.ascent + badgeFm.descent) / 2f
            canvas.drawText(deltaText, pillLeft + pillPadH, badgeBaseline, badgeTextPaint)

            val vsAvgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = (if (safeHDp < 140f) 8.8f else 9.5f) * d
                typeface = Typeface.create("sans-serif", Typeface.NORMAL)
                color = COLOR_MUTED
                textAlign = Paint.Align.RIGHT
            }
            val vsFm = vsAvgPaint.fontMetrics
            val vsBaseline = pillRect.bottom + 2.5f * d - vsFm.ascent
            canvas.drawText(vsAvgLabel, contentRight - 2f * d, vsBaseline, vsAvgPaint)

            rightReservedW = maxOf(pillW, vsAvgPaint.measureText(vsAvgLabel) + 2f * d) + 10f * d
        }

        val leftMaxW = (contentW - rightReservedW).coerceAtLeast(60f * d)
        val headlinePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            textSize = layout.headlineSp * d
            typeface = Typeface.create("sans-serif", Typeface.BOLD)
            color = COLOR_HEADLINE
            fontFeatureSettings = "tnum"
        }
        val headlineFm = headlinePaint.fontMetrics
        val headlineText = WidgetFormat.formatDuration(summary.todaySeconds)
        val headlineBaseline = layout.topPad * d - headlineFm.ascent
        canvas.drawText(ellipsizeText(headlineText, headlinePaint, leftMaxW), contentLeft, headlineBaseline, headlinePaint)

        val subtitlePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            textSize = layout.subtitleSp * d
            typeface = Typeface.create("sans-serif", Typeface.NORMAL)
            color = COLOR_SUBTITLE
        }
        val subtitleFm = subtitlePaint.fontMetrics
        val subtitleRaw = WidgetFormat.formatDeviceSubtitle(todayLabel, allDevicesLabel, summary.deviceNames)
        val subtitleBaseline = headlineBaseline + headlineFm.descent + 1.5f * d - subtitleFm.ascent
        canvas.drawText(ellipsizeText(subtitleRaw, subtitlePaint, leftMaxW), contentLeft, subtitleBaseline, subtitlePaint)

        // 2. Luminous Trend Chart.
        val chartRect = RectF(
            contentLeft,
            layout.chartTop * d,
            contentRight,
            (layout.chartTop + layout.chartH) * d,
        )
        drawScreenTimeChartInto(
            canvas = canvas,
            bounds = chartRect,
            dailySeconds = summary.dailySeconds,
            hourlySeconds = summary.hourlySeconds,
            averageSeconds = summary.averageSeconds,
            currentHour = currentHour,
            showLabels = layout.showWeekdayLabels,
            d = d,
        )

        // 3. Lower Frosted Section (deeper glass wash + crisp glass hairline).
        val dividerY = layout.dividerY * d
        val lowerSave = canvas.save()
        canvas.clipPath(glass.path)
        val lowerWashPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = GLASS_LOWER_WASH
        }
        canvas.drawRect(glass.rect.left, dividerY, glass.rect.right, glass.rect.bottom, lowerWashPaint)
        val hairlinePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = GLASS_HAIRLINE
            strokeWidth = (0.75f * d).coerceAtLeast(1f)
        }
        canvas.drawLine(glass.rect.left, dividerY, glass.rect.right, dividerY, hairlinePaint)
        canvas.restoreToCount(lowerSave)

        // 4. Height-Adaptive App Rows (or empty state).
        if (summary.topApps.isEmpty()) {
            val emptyPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = 11.8f * d
                color = COLOR_MUTED
                textAlign = Paint.Align.CENTER
                typeface = Typeface.create("sans-serif", Typeface.NORMAL)
            }
            val efm = emptyPaint.fontMetrics
            val cy = (dividerY + glass.rect.bottom) * 0.5f - (efm.ascent + efm.descent) * 0.5f
            canvas.drawText(ellipsizeText(emptyLabel, emptyPaint, contentW), w * 0.5f, cy, emptyPaint)
        } else if (layout.visibleRows > 0) {
            val ultraCompact = safeHDp < 120f
            val rowTextSp = when {
                ultraCompact -> 10.6f
                safeHDp < 140f -> 11.4f
                else -> 12f
            }
            val appNamePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = rowTextSp * d
                color = COLOR_APP_NAME
                typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            }
            val appDurPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = (rowTextSp - 0.3f) * d
                color = COLOR_SUBTITLE
                typeface = Typeface.create("sans-serif", Typeface.NORMAL)
                textAlign = Paint.Align.RIGHT
                fontFeatureSettings = "tnum"
            }
            val trackBarPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                style = Paint.Style.FILL
                color = COLOR_BAR_TRACK
            }
            val badgeSize = layout.badgeSize * d
            val badgeRadius = 4.5f * d
            val monoPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = badgeSize * 0.56f
                typeface = Typeface.create("sans-serif", Typeface.BOLD)
                textAlign = Paint.Align.CENTER
            }
            val nameFm = appNamePaint.fontMetrics
            val monoFm = monoPaint.fontMetrics
            val badgeRect = RectF()
            val barRect = RectF()
            val barH = (3.8f * d).coerceAtMost(((layout.rowH * d) - badgeSize - 2f * d).coerceAtLeast(2.4f * d))
            val barR = barH * 0.5f

            for (i in 0 until layout.visibleRows) {
                val app = summary.topApps.getOrNull(i) ?: break
                val rowTop = (layout.rowStartY + i * (layout.rowH + layout.rowGap)) * d
                val accent = appAccentColor(app.name)

                // Colored monogram badge.
                badgeRect.set(contentLeft, rowTop, contentLeft + badgeSize, rowTop + badgeSize)
                val badgeBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    style = Paint.Style.FILL
                    color = withAlpha(accent, 0x3D)
                }
                val badgeBorderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    style = Paint.Style.STROKE
                    strokeWidth = (0.65f * d).coerceAtLeast(1f)
                    color = withAlpha(accent, 0x62)
                }
                canvas.drawRoundRect(badgeRect, badgeRadius, badgeRadius, badgeBgPaint)
                canvas.drawRoundRect(badgeRect, badgeRadius, badgeRadius, badgeBorderPaint)

                monoPaint.color = blendTowardWhite(accent, 0.30f)
                val monoBaseline = badgeRect.centerY() - (monoFm.ascent + monoFm.descent) * 0.5f
                canvas.drawText(monogramFor(app.name), badgeRect.centerX(), monoBaseline, monoPaint)

                // Duration right-aligned + app name ellipsized cleanly between badge and duration.
                val durText = WidgetFormat.formatDuration(app.seconds)
                val durW = appDurPaint.measureText(durText)
                val textBaseline = badgeRect.centerY() - (nameFm.ascent + nameFm.descent) * 0.5f
                canvas.drawText(durText, contentRight, textBaseline, appDurPaint)

                val nameLeft = badgeRect.right + 7f * d
                val nameMaxW = (contentRight - durW - 8f * d - nameLeft).coerceAtLeast(24f * d)
                canvas.drawText(ellipsizeText(app.name, appNamePaint, nameMaxW), nameLeft, textBaseline, appNamePaint)

                // Sleek rounded progress bar directly under badge+text.
                val barTop = (rowTop + layout.rowH * d - barH).coerceAtLeast(badgeRect.bottom + 1.8f * d)
                barRect.set(contentLeft, barTop, contentRight, barTop + barH)
                canvas.drawRoundRect(barRect, barR, barR, trackBarPaint)

                val fillW = (contentW * (app.barPercent.coerceIn(0, 100) / 100f))
                    .coerceIn(barH * 1.4f, contentW)
                barRect.set(contentLeft, barTop, contentLeft + fillW, barTop + barH)
                val barFillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    style = Paint.Style.FILL
                    shader = LinearGradient(
                        barRect.left,
                        0f,
                        barRect.right,
                        0f,
                        accent,
                        blendTowardWhite(accent, 0.28f),
                        Shader.TileMode.CLAMP,
                    )
                }
                canvas.drawRoundRect(barRect, barR, barR, barFillPaint)
            }
        }

        // 5. Sleek per-device breakdown footer strip on tall multi-device widgets.
        if (layout.showDeviceFooter && summary.deviceTotals.size >= 2) {
            val footerTop = layout.footerY * d
            val footerH = layout.footerH * d
            val footerRect = RectF(contentLeft, footerTop, contentRight, footerTop + footerH)
            val footerBg = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                style = Paint.Style.FILL
                color = 0x18FFFFFF
            }
            val footerBorder = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                style = Paint.Style.STROKE
                strokeWidth = (0.6f * d).coerceAtLeast(1f)
                color = 0x20FFFFFF
            }
            val fr = footerH * 0.5f
            canvas.drawRoundRect(footerRect, fr, fr, footerBg)
            canvas.drawRoundRect(footerRect, fr, fr, footerBorder)

            val footerText = summary.deviceTotals
                .take(3)
                .joinToString("  ·  ") { (name, sec) -> "$name ${WidgetFormat.formatDuration(sec)}" }
            val footerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = 9.8f * d
                color = 0xFFC7C7CC.toInt()
                typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
                textAlign = Paint.Align.CENTER
                fontFeatureSettings = "tnum"
            }
            val ffm = footerPaint.fontMetrics
            val fBaseline = footerRect.centerY() - (ffm.ascent + ffm.descent) * 0.5f
            canvas.drawText(
                ellipsizeText(footerText, footerPaint, (contentW - 14f * d).coerceAtLeast(40f * d)),
                footerRect.centerX(),
                fBaseline,
                footerPaint,
            )
        }

        drawFrostedGlassRim(canvas, glass, d)
        return bmp
    }

    private fun drawScreenTimePlaceholder(
        canvas: Canvas,
        w: Int,
        h: Int,
        d: Float,
        titleLabel: String,
        message: String,
    ) {
        val padX = 20f * d
        val maxW = (w - 2f * padX).coerceAtLeast(60f * d)
        val iconSize = 26f * d
        val titlePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            textSize = 14f * d
            color = COLOR_HEADLINE
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            textAlign = Paint.Align.CENTER
        }
        val msgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            textSize = 11.5f * d
            color = COLOR_SUBTITLE
            typeface = Typeface.create("sans-serif", Typeface.NORMAL)
            textAlign = Paint.Align.CENTER
        }
        val lines = wrapLines(message, msgPaint, maxW, maxLines = 2)
        val tfm = titlePaint.fontMetrics
        val mfm = msgPaint.fontMetrics
        val titleH = tfm.descent - tfm.ascent
        val lineH = mfm.descent - mfm.ascent
        val totalH = iconSize + 8f * d + titleH + 4f * d + lines.size * lineH + (lines.size - 1).coerceAtLeast(0) * 2f * d
        var y = (h - totalH) * 0.5f

        // Subtle frosted blue bar-chart icon badge.
        val badgeRect = RectF(w * 0.5f - iconSize * 0.5f, y, w * 0.5f + iconSize * 0.5f, y + iconSize)
        val badgeBg = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = withAlpha(COLOR_CHART_BLUE, 0x33)
        }
        canvas.drawRoundRect(badgeRect, 7f * d, 7f * d, badgeBg)
        val barPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = COLOR_CHART_BLUE
        }
        val bw = iconSize * 0.14f
        val baseY = badgeRect.bottom - iconSize * 0.24f
        val barHeights = floatArrayOf(0.28f, 0.52f, 0.38f)
        val barOffsets = floatArrayOf(-0.24f, 0f, 0.24f)
        for (idx in barHeights.indices) {
            val bx = badgeRect.centerX() + iconSize * barOffsets[idx]
            val bh = iconSize * barHeights[idx]
            canvas.drawRoundRect(RectF(bx - bw * 0.5f, baseY - bh, bx + bw * 0.5f, baseY), bw * 0.5f, bw * 0.5f, barPaint)
        }
        y += iconSize + 8f * d

        canvas.drawText(ellipsizeText(titleLabel, titlePaint, maxW), w * 0.5f, y - tfm.ascent, titlePaint)
        y += titleH + 4f * d
        for (line in lines) {
            canvas.drawText(line, w * 0.5f, y - mfm.ascent, msgPaint)
            y += lineH + 2f * d
        }
    }

    /**
     * Standalone bitmap wrapper for the smooth AirBridge-blue Screen Time trend curve.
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
        drawScreenTimeChartInto(
            canvas = canvas,
            bounds = RectF(0f, 0f, w.toFloat(), h.toFloat()),
            dailySeconds = dailySeconds,
            hourlySeconds = hourlySeconds,
            averageSeconds = averageSeconds,
            currentHour = currentHour,
            showLabels = true,
            d = d,
        )
        return bmp
    }

    private fun drawScreenTimeChartInto(
        canvas: Canvas,
        bounds: RectF,
        dailySeconds: List<Pair<String, Long>>,
        hourlySeconds: List<Long>,
        averageSeconds: Long?,
        currentHour: Int,
        showLabels: Boolean,
        d: Float,
    ) {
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
            color = COLOR_MUTED
            textSize = (9.2f * d).coerceIn(7.5f, bounds.height() * 0.25f)
            typeface = Typeface.create("sans-serif", Typeface.NORMAL)
            textAlign = Paint.Align.CENTER
        }
        val todayLabelPaint = Paint(labelPaint).apply {
            color = COLOR_CHART_TODAY_LABEL
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        }
        val fm = labelPaint.fontMetrics
        val labelH = fm.descent - fm.ascent

        val chartLeft = bounds.left + 3f * d
        val chartRight = (bounds.right - 5f * d).coerceAtLeast(chartLeft + 12f)
        val chartTop = bounds.top + 4f * d
        val padBottom = if (showLabels) (labelH + 4.5f * d) else 3f * d
        val chartBottom = (bounds.bottom - padBottom).coerceAtLeast(chartTop + 8f)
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

        // Subtle mid-line + baseline gridlines.
        val gridPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = COLOR_CHART_GRID
            strokeWidth = (0.85f * d).coerceAtLeast(1f)
        }
        val midY = chartTop + chartH * 0.5f
        canvas.drawLine(chartLeft, midY, chartRight, midY, gridPaint)
        canvas.drawLine(chartLeft, chartBottom, chartRight, chartBottom, gridPaint)

        // Dashed horizontal average reference line (multi-day mode).
        if (avgVal != null) {
            val avgY = chartBottom - (avgVal / maxVal).coerceIn(0f, 1f) * chartH
            val avgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = COLOR_CHART_AVG
                style = Paint.Style.STROKE
                strokeWidth = 1.1f * d
                pathEffect = DashPathEffect(floatArrayOf(4f * d, 3.5f * d), 0f)
            }
            val avgPath = Path().apply {
                moveTo(chartLeft, avgY)
                lineTo(chartRight, avgY)
            }
            canvas.drawPath(avgPath, avgPaint)

            if (chartH >= 28f * d && avgY - chartTop >= 9f * d) {
                val tagPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    color = COLOR_CHART_AVG_TAG
                    textSize = 7.5f * d
                    textAlign = Paint.Align.RIGHT
                    typeface = Typeface.create("sans-serif", Typeface.NORMAL)
                }
                canvas.drawText("avg", chartRight - 1f * d, avgY - 2.2f * d, tagPaint)
            }
        }

        // Smooth monotone cubic curve + translucent vertical area fill + soft glow pass.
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
                    intArrayOf(COLOR_CHART_FILL_TOP, COLOR_CHART_FILL_MID, COLOR_CHART_FILL_BOTTOM),
                    floatArrayOf(0f, 0.68f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawPath(fillPath, fillPaint)

            val glowPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = COLOR_CHART_GLOW
                style = Paint.Style.STROKE
                strokeWidth = 5.0f * d
                strokeCap = Paint.Cap.ROUND
                strokeJoin = Paint.Join.ROUND
            }
            canvas.drawPath(linePath, glowPaint)

            val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                style = Paint.Style.STROKE
                strokeWidth = 2.3f * d
                strokeCap = Paint.Cap.ROUND
                strokeJoin = Paint.Join.ROUND
                shader = LinearGradient(
                    chartLeft,
                    0f,
                    chartRight,
                    0f,
                    COLOR_CHART_BLUE,
                    COLOR_CHART_BLUE_LIGHT,
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawPath(linePath, strokePaint)
        }

        // Glowing beacon dot at Today / Now.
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
            canvas.drawCircle(endX, endY, 3.0f * d, dotPaint)
            canvas.drawCircle(endX, endY, 1.2f * d, innerPaint)
        }

        // Minimal bottom axis labels (Today slightly brighter to anchor the eye).
        if (showLabels) {
            val labelY = bounds.bottom - fm.descent
            for (i in labels.indices) {
                val text = labels[i]
                if (text.isEmpty()) continue
                val paint = if (i == labels.lastIndex) todayLabelPaint else labelPaint
                val halfW = paint.measureText(text) * 0.5f
                val tx = xs[i].coerceIn(bounds.left + halfW, bounds.right - halfW)
                canvas.drawText(text, tx, labelY, paint)
            }
        }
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

    private fun appAccentColor(name: String): Int {
        val key = WidgetFormat.normalizeName(name)
        var hash = 0
        for (ch in key) {
            hash = 31 * hash + ch.code
        }
        val idx = (hash and Int.MAX_VALUE) % APP_ACCENT_PALETTE.size
        return APP_ACCENT_PALETTE[idx]
    }

    private fun monogramFor(name: String): String {
        val trimmed = name.trim()
        val ch = trimmed.firstOrNull { it.isLetterOrDigit() } ?: return "•"
        return ch.uppercaseChar().toString()
    }

    private fun withAlpha(color: Int, alpha: Int): Int =
        (color and 0x00FFFFFF) or ((alpha and 0xFF) shl 24)

    private fun blendTowardWhite(color: Int, ratio: Float): Int {
        val t = ratio.coerceIn(0f, 1f)
        val r = (Color.red(color) + ((255 - Color.red(color)) * t)).roundToInt().coerceIn(0, 255)
        val g = (Color.green(color) + ((255 - Color.green(color)) * t)).roundToInt().coerceIn(0, 255)
        val b = (Color.blue(color) + ((255 - Color.blue(color)) * t)).roundToInt().coerceIn(0, 255)
        return Color.argb(Color.alpha(color), r, g, b)
    }

    private fun ellipsizeText(text: String, paint: Paint, maxWidth: Float): String {
        if (text.isEmpty() || paint.measureText(text) <= maxWidth) return text
        val ellipsis = "…"
        val ellW = paint.measureText(ellipsis)
        if (ellW >= maxWidth) return ellipsis
        var lo = 0
        var hi = text.length
        while (lo < hi) {
            val mid = (lo + hi + 1) / 2
            if (paint.measureText(text, 0, mid) + ellW <= maxWidth) {
                lo = mid
            } else {
                hi = mid - 1
            }
        }
        return text.substring(0, lo).trimEnd() + ellipsis
    }

    private fun wrapLines(text: String, paint: Paint, maxWidth: Float, maxLines: Int): List<String> {
        if (text.isBlank()) return emptyList()
        val words = text.trim().split(Regex("\\s+"))
        val out = ArrayList<String>(maxLines)
        var current = StringBuilder()
        for (word in words) {
            val candidate = if (current.isEmpty()) word else "$current $word"
            if (paint.measureText(candidate) <= maxWidth) {
                current = StringBuilder(candidate)
            } else {
                if (out.size == maxLines - 1) {
                    out.add(ellipsizeText(candidate, paint, maxWidth))
                    return out
                }
                if (current.isNotEmpty()) {
                    out.add(current.toString())
                    current = StringBuilder(word)
                } else {
                    out.add(ellipsizeText(word, paint, maxWidth))
                }
            }
        }
        if (current.isNotEmpty() && out.size < maxLines) {
            out.add(ellipsizeText(current.toString(), paint, maxWidth))
        }
        return out
    }

    private fun weekdayAbbrev(dayKey: String): String = try {
        LocalDate.parse(dayKey).dayOfWeek.getDisplayName(TextStyle.SHORT, Locale.getDefault())
    } catch (_: Throwable) {
        dayKey.takeLast(2)
    }
}
