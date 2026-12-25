package com.shazan.airbridge.ui

import com.shazan.airbridge.ui.common.coachTarget
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Devices
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import com.shazan.airbridge.R
import com.shazan.airbridge.ui.theme.Dimens
import com.shazan.airbridge.ui.theme.GlassPage
import com.shazan.airbridge.ui.theme.fitOneLine
import com.shazan.airbridge.ui.theme.glass

private class TabItem(val screen: Screen, val label: Int, val icon: ImageVector, val on: ImageVector)

private val tabs = listOf(
    TabItem(Screen.DEVICES, R.string.devices, Icons.Outlined.Devices, Icons.Filled.Devices),
    TabItem(Screen.FILES, R.string.files, Icons.Outlined.Folder, Icons.Filled.Folder),
    TabItem(Screen.SETTINGS, R.string.settings, Icons.Outlined.Settings, Icons.Filled.Settings),
)

internal fun hasTabs(s: Screen) = tabs.any { it.screen == s }

private val BAR = 64.dp
private val ABOVE = 12.dp
private val BELOW = 10.dp

/** The room a page leaves at its end so that its last line can be scrolled clear of the floating bar (without the system's own bar). */
internal val TAB_BAR_ROOM = BAR + ABOVE + BELOW + 8.dp

/** The three places of the app on a floating piece of glass, and next to it a round one for adding a device. */
@Composable
internal fun TabBar(page: GlassPage, current: Screen, modifier: Modifier = Modifier, settingsTarget: com.shazan.airbridge.ui.common.CoachTarget? = null, onPick: (Screen) -> Unit, onAdd: () -> Unit) {
    val ground = MaterialTheme.colorScheme.background
    Box(modifier.fillMaxWidth().background(Brush.verticalGradient(0f to Color.Transparent, 1f to ground.copy(alpha = 0.85f)))) {
        Row(
            Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(start = Dimens.md, end = Dimens.md, top = ABOVE, bottom = BELOW),
            horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically,
        ) {
            val at by animateFloatAsState(tabs.indexOfFirst { it.screen == current }.coerceAtLeast(0).toFloat(), spring(dampingRatio = 0.72f, stiffness = Spring.StiffnessMediumLow), label = "tab")
            val goal = tabs.indexOfFirst { it.screen == current }.coerceAtLeast(0)
            val chosen = MaterialTheme.colorScheme.onSurface
            Row(
                Modifier.weight(1f, fill = false).widthIn(max = 340.dp).height(BAR).glass(page).padding(5.dp).selectableGroup()
                    .drawBehind {
                        // The chosen tab: a drop that stretches on its way over.
                        val w = size.width / tabs.size
                        val stretch = (kotlin.math.abs(goal - at) * 0.28f).coerceAtMost(0.28f) * w
                        drawRoundRect(chosen.copy(alpha = 0.13f), Offset(at * w - stretch / 2, stretch * 0.10f), Size(w + stretch, size.height - stretch * 0.20f), CornerRadius(size.height / 2))
                    },
            ) {
                for (t in tabs) {
                    val lit = if (t.screen == Screen.SETTINGS && settingsTarget != null) Modifier.coachTarget(settingsTarget) else Modifier
                    Tab(t, t.screen == current, Modifier.weight(1f).then(lit)) { if (t.screen != current) onPick(t.screen) }
                }
            }
            AnimatedVisibility(
                current == Screen.DEVICES,
                enter = expandHorizontally(spring(0.8f, Spring.StiffnessMediumLow), Alignment.Start, clip = false) + scaleIn(spring(0.7f, Spring.StiffnessMediumLow), 0.4f) + fadeIn(),
                exit = shrinkHorizontally(spring(1f, Spring.StiffnessMedium), Alignment.Start, clip = false) + scaleOut(targetScale = 0.4f) + fadeOut(),
            ) {
                val touch = remember { MutableInteractionSource() }
                val pressed by touch.collectIsPressedAsState()
                val scale by animateFloatAsState(if (pressed) 0.9f else 1f, spring(0.5f, Spring.StiffnessMedium), label = "add")
                val focused by touch.collectIsFocusedAsState()
                Box(
                    Modifier.padding(start = 10.dp).size(BAR).graphicsLayer { scaleX = scale; scaleY = scale }.glass(page)
                        .focusRing(focused, chosen)
                        .clickable(touch, null, role = Role.Button, onClick = onAdd),
                    contentAlignment = Alignment.Center,
                ) { Icon(Icons.Outlined.Add, contentDescription = stringResource(R.string.add_device), tint = chosen, modifier = Modifier.size(28.dp)) }
            }
        }
    }
}

@Composable
private fun Tab(t: TabItem, on: Boolean, modifier: Modifier, pick: () -> Unit) {
    val touch = remember { MutableInteractionSource() }
    val pressed by touch.collectIsPressedAsState()
    val scale by animateFloatAsState(if (pressed) 0.92f else 1f, spring(0.5f, Spring.StiffnessMedium), label = "press")
    val focused by touch.collectIsFocusedAsState()
    val tint = if (on) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.72f)
    Column(
        modifier.fillMaxHeight().focusRing(focused, MaterialTheme.colorScheme.onSurface).selectable(on, touch, null, role = Role.Tab, onClick = pick).graphicsLayer { scaleX = scale; scaleY = scale }.padding(horizontal = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
    ) {
        Icon(if (on) t.on else t.icon, contentDescription = null, tint = tint, modifier = Modifier.size(24.dp))
        val st = MaterialTheme.typography.labelSmall
        Text(stringResource(t.label), style = st, color = tint, maxLines = 1, autoSize = fitOneLine(st, 8f), modifier = Modifier.padding(top = 2.dp))
    }
}

/**
 * The tab bar's own buttons draw no Material highlight, so with a TV remote or a keyboard (#52) the focused one gets a thin
 * ring in the bar's own shape. Touch never focuses them.
 */
private fun Modifier.focusRing(focused: Boolean, color: Color): Modifier =
    if (!focused) this else drawBehind {
        val stroke = 2.dp.toPx()
        drawRoundRect(color, Offset(stroke / 2, stroke / 2), Size(size.width - stroke, size.height - stroke), CornerRadius(size.height / 2),
            style = androidx.compose.ui.graphics.drawscope.Stroke(stroke))
    }
