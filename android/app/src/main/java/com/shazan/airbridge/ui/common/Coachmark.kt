package com.shazan.airbridge.ui.common

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/** "8 of 9 done.", then on its own line **Next:** and what to do, then the [tail] ("Tap the card to do it."). */
@Composable
fun coachNext(count: String, label: String, action: String, tail: String) = androidx.compose.ui.text.buildAnnotatedString {
    append(count); append("\n")
    withStyle(androidx.compose.ui.text.SpanStyle(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold, color = MaterialTheme.colorScheme.onSurface)) { append(label) }
    append(" "); append(action.trimEnd()); append(" "); append(tail)
}

/** Where a coach mark points: put [Modifier.coachTarget] on the thing to tap, then show [Coachmark] with this. */
class CoachTarget {
    var bounds by mutableStateOf<Rect?>(null)
    @OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
    internal val scrollTo = androidx.compose.foundation.relocation.BringIntoViewRequester()
}

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
fun Modifier.coachTarget(t: CoachTarget): Modifier =
    this.then(Modifier.bringIntoViewRequester(t.scrollTo)).onGloballyPositioned { t.bounds = it.boundsInWindow() }

/**
 * The guided arrow a game shows: the screen dims except [target], a card says what to tap and why, and an arrow points
 * from the card to it. Tapping the lit spot does [onTap]; [onDismiss] ("Not now") lets the user carry on without it.
 * Draw it last, over the whole screen.
 */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun Coachmark(target: CoachTarget, title: String, body: androidx.compose.ui.text.AnnotatedString, dismiss: String, onTap: () -> Unit, onDismiss: () -> Unit) {
    // The thing to tap may be below the fold (the last step of the setup list): scroll it into view first.
    androidx.compose.runtime.LaunchedEffect(target) { try { target.scrollTo.bringIntoView() } catch (_: Throwable) {} }
    val minSide = with(LocalDensity.current) { 24.dp.toPx() }
    // Not laid out yet, or still off screen (Android then reports it a sliver): nothing to point at yet.
    val hole = target.bounds?.takeIf { it.width >= minSide && it.height >= minSide } ?: return
    var origin by remember { mutableStateOf(Offset.Zero) }
    var boxH by remember { mutableStateOf(0) }
    var cardH by remember { mutableStateOf(0) }
    var cardRect by remember { mutableStateOf<Rect?>(null) }
    val density = LocalDensity.current
    val pad = with(density) { 6.dp.toPx() }
    val lit = Rect(hole.left - pad - origin.x, hole.top - pad - origin.y, hole.right + pad - origin.x, hole.bottom + pad - origin.y)
    val fg = MaterialTheme.colorScheme.onSurface
    Box(
        Modifier.fillMaxSize()
            .onGloballyPositioned { origin = it.positionInWindow(); boxH = it.size.height }
            // Taps on the dim part do nothing; the lit spot does what it says.
            .pointerInput(lit) {
                awaitPointerEventScope {
                    while (true) {
                        val e = awaitPointerEvent()
                        val p = e.changes.firstOrNull() ?: continue
                        if (p.pressed) continue
                        if (lit.contains(p.position)) onTap()
                        e.changes.forEach { it.consume() }
                    }
                }
            },
    ) {
        Canvas(Modifier.fillMaxSize().graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }) {
            drawRect(Color.Black.copy(alpha = 0.72f))
            drawRoundRect(Color.Transparent, lit.topLeft, lit.size, CornerRadius(16.dp.toPx()), blendMode = BlendMode.Clear)
            drawRoundRect(fg.copy(alpha = 0.9f), lit.topLeft, lit.size, CornerRadius(16.dp.toPx()), style = Stroke(2.dp.toPx()))
            // The arrow: from the card's near edge to the lit spot, with a head.
            val c = cardRect ?: return@Canvas
            val below = c.top > lit.bottom
            val from = Offset(c.center.x, if (below) c.top - 6.dp.toPx() else c.bottom + 6.dp.toPx())
            val inset = minOf(24.dp.toPx(), lit.width / 2)
            val to = Offset(lit.center.x.coerceIn(lit.left + inset, maxOf(lit.left + inset, lit.right - inset)), if (below) lit.bottom + 8.dp.toPx() else lit.top - 8.dp.toPx())
            val mid = Offset((from.x + to.x) / 2 + 30.dp.toPx(), (from.y + to.y) / 2)
            val path = Path().apply { moveTo(from.x, from.y); quadraticTo(mid.x, mid.y, to.x, to.y) }
            drawPath(path, fg, style = Stroke(2.5.dp.toPx(), cap = StrokeCap.Round))
            val dir = Offset(to.x - mid.x, to.y - mid.y).let { v -> val l = kotlin.math.hypot(v.x, v.y).coerceAtLeast(1f); Offset(v.x / l, v.y / l) }
            val head = 12.dp.toPx()
            val side = Offset(-dir.y, dir.x)
            val a = Offset(to.x - dir.x * head + side.x * head * 0.6f, to.y - dir.y * head + side.y * head * 0.6f)
            val b = Offset(to.x - dir.x * head - side.x * head * 0.6f, to.y - dir.y * head - side.y * head * 0.6f)
            drawLine(fg, to, a, 2.5.dp.toPx(), StrokeCap.Round)
            drawLine(fg, to, b, 2.5.dp.toPx(), StrokeCap.Round)
        }
        // The card sits below the lit spot when it fits there, else above it (the last row of a list, a tab bar).
        val gap = with(density) { 56.dp.toPx() }
        val margin = with(density) { 16.dp.toPx() }
        val fitsBelow = boxH == 0 || lit.bottom + gap + cardH <= boxH - margin
        val cardY = (if (fitsBelow) lit.bottom + gap else (lit.top - gap - cardH).coerceAtLeast(margin)).roundToInt()
        Column(
            Modifier.offset { IntOffset(with(density) { 24.dp.roundToPx() }, cardY) }
                .widthIn(max = 340.dp)
                .onGloballyPositioned { val p = it.positionInWindow(); cardH = it.size.height; cardRect = Rect(p - origin, Size(it.size.width.toFloat(), it.size.height.toFloat())) }
                .background(MaterialTheme.colorScheme.surface, RoundedCornerShape(16.dp))
                .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {}
                .padding(16.dp),
        ) {
            Text(title, style = MaterialTheme.typography.titleMedium, color = fg)
            Text(body, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 6.dp))
            TextButton(onClick = onDismiss, modifier = Modifier.padding(top = 4.dp)) { Text(dismiss) }
        }
    }
}
