package com.shazan.airbridge.ui.settings

import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.Canvas
import kotlin.math.hypot

/**
 * A 3×3 lock-pattern pad for enrolling the phone's own pattern (§16). The user draws, we report the dot order as
 * 1..9 (1=top-left … 9=bottom-right) - the same numbering [com.shazan.airbridge.phone.unlock.UnlockVault] stores
 * and [com.shazan.airbridge.phone.unlock.UnlockDriver] replays. Charcoal monochrome to match the rest of the app.
 */
@Composable
internal fun PatternPad(
    accent: Color,
    dim: Color,
    onChange: (List<Int>) -> Unit,
    onComplete: (List<Int>) -> Unit,
) {
    var size by remember { mutableStateOf(0f) }
    var selected by remember { mutableStateOf(listOf<Int>()) }
    var finger by remember { mutableStateOf<Offset?>(null) }

    fun centre(i: Int): Offset {
        val col = i % 3; val row = i / 3
        val step = size / 6f
        return Offset(step * (col * 2 + 1), step * (row * 2 + 1))
    }
    fun hit(p: Offset): Int? {
        val r = size / 9f
        for (i in 0..8) if (hypot((p.x - centre(i).x).toDouble(), (p.y - centre(i).y).toDouble()) <= r) return i
        return null
    }

    Canvas(
        modifier = Modifier
            .fillMaxWidth()
            .aspectRatio(1f)
            .pointerInput(Unit) {
                detectDragGestures(
                    onDragStart = { pos ->
                        selected = emptyList(); finger = pos
                        hit(pos)?.let { selected = listOf(it); onChange(selected.map { d -> d + 1 }) }
                    },
                    onDrag = { change, _ ->
                        finger = change.position
                        hit(change.position)?.let { d -> if (d !in selected) { selected = selected + d; onChange(selected.map { it + 1 }) } }
                    },
                    onDragEnd = { finger = null; onComplete(selected.map { it + 1 }) },
                    onDragCancel = { finger = null; onComplete(selected.map { it + 1 }) },
                )
            },
    ) {
        size = this.size.minDimension
        // links between chosen dots, in order
        if (selected.size >= 2) {
            for (k in 0 until selected.size - 1) {
                drawLine(accent, centre(selected[k]), centre(selected[k + 1]), strokeWidth = 10f)
            }
        }
        // a live link from the last chosen dot to the finger
        val last = selected.lastOrNull()
        val f = finger
        if (last != null && f != null) drawLine(accent, centre(last), f, strokeWidth = 10f)
        // the nine dots
        for (i in 0..8) {
            val c = centre(i)
            if (i in selected) {
                drawCircle(accent, radius = size / 28f, center = c)
                drawCircle(accent, radius = size / 12f, center = c, style = Stroke(width = 6f))
            } else {
                drawCircle(dim, radius = size / 36f, center = c)
                drawCircle(dim, radius = size / 14f, center = c, style = Stroke(width = 3f))
            }
        }
    }
}
