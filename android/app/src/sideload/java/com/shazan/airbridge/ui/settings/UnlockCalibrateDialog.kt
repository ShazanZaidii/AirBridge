package com.shazan.airbridge.ui.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Apps
import androidx.compose.material.icons.outlined.ArrowUpward
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.Dialpad
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.TouchApp
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.shazan.airbridge.R
import com.shazan.airbridge.phone.unlock.UnlockCalibration
import com.shazan.airbridge.phone.unlock.UnlockCalibration.Kind
import com.shazan.airbridge.phone.unlock.UnlockVault

/**
 * One guided calibration flow (§16): the user ticks what to teach AirBridge (lock screen, app lock, or both, both on
 * by default), sees the steps, then does them by hand. AirBridge watches, shows live progress, and stops itself once
 * each ticked target is learnt.
 */
@Composable
internal fun UnlockCalibrateDialog(onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    val p by UnlockCalibration.progress.collectAsStateWithLifecycle()
    var targets by remember { mutableStateOf(setOf(Kind.SCREEN, Kind.APPS)) }

    Dialog(onDismissRequest = { if (!p.running) { UnlockCalibration.reset(); onDismiss() } }) {
        Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surface, tonalElevation = 2.dp) {
            Column(Modifier.padding(20.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                when {
                    p.finished -> FinishedView(p, onRecalibrate = { UnlockCalibration.reset() }, onDone = { UnlockCalibration.reset(); onDismiss() })
                    p.running -> RunningView(p, onCancel = { UnlockCalibration.reset(); onDismiss() })
                    else -> SetupView(targets, onToggle = { targets = toggle(targets, it) }, onStart = { UnlockCalibration.start(ctx, targets) },
                        onCancel = { UnlockCalibration.reset(); onDismiss() })
                }
            }
        }
    }
}

@Composable
private fun SetupView(targets: Set<Kind>, onToggle: (Kind) -> Unit, onStart: () -> Unit, onCancel: () -> Unit) {
    Title(stringResource(R.string.unlock_calib_title))
    Text(stringResource(R.string.unlock_calib_intro), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)

    CheckRow(stringResource(R.string.unlock_screen_row), Kind.SCREEN in targets) { onToggle(Kind.SCREEN) }
    CheckRow(stringResource(R.string.unlock_apps_row), Kind.APPS in targets) { onToggle(Kind.APPS) }

    if (Kind.SCREEN in targets) {
        StepHeader(stringResource(R.string.unlock_screen_row))
        Step(Icons.Outlined.Lock, stringResource(R.string.unlock_calib_g_screen1))
        Step(Icons.Outlined.ArrowUpward, stringResource(R.string.unlock_calib_g_screen2))
        Step(Icons.Outlined.Dialpad, stringResource(R.string.unlock_calib_g_screen3))
    }
    if (Kind.APPS in targets) {
        StepHeader(stringResource(R.string.unlock_apps_row))
        Step(Icons.Outlined.Apps, stringResource(R.string.unlock_calib_g_app1))
        Step(Icons.Outlined.TouchApp, stringResource(R.string.unlock_calib_g_app2))
        Step(Icons.Outlined.Dialpad, stringResource(R.string.unlock_calib_g_app3))
    }
    Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Icon(Icons.Outlined.Shield, null, tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(20.dp))
        Text(stringResource(R.string.unlock_calib_privacy), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    EndRow {
        TextButton(onClick = onCancel) { Text(stringResource(R.string.unlock_cancel)) }
        TextButton(enabled = targets.isNotEmpty(), onClick = onStart) { Text(stringResource(R.string.unlock_calib_start_btn)) }
    }
}

@Composable
private fun RunningView(p: UnlockCalibration.Progress, onCancel: () -> Unit) {
    Title(stringResource(R.string.unlock_calib_title))
    Text(stringResource(R.string.unlock_calib_running), style = MaterialTheme.typography.bodyMedium)
    p.targets.sorted().forEach { k ->
        val done = k in p.done
        StatusHeader(k, if (done) Status.DONE else Status.WAITING)
        if (!done) StepsFor(k, dim = true)
    }
    EndRow { TextButton(onClick = onCancel) { Text(stringResource(R.string.unlock_cancel)) } }
}

@Composable
private fun FinishedView(p: UnlockCalibration.Progress, onRecalibrate: () -> Unit, onDone: () -> Unit) {
    val ctx = LocalContext.current
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Icon(if (p.allDone) Icons.Outlined.CheckCircle else Icons.Outlined.ErrorOutline, null,
            tint = if (p.allDone) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error, modifier = Modifier.size(28.dp))
        Text(stringResource(if (p.allDone) R.string.unlock_calib_learned else R.string.unlock_calib_partly), style = MaterialTheme.typography.titleLarge)
    }
    p.targets.sorted().forEach { k ->
        val done = k in p.done
        StatusHeader(k, if (done) Status.DONE else Status.MISSED)
        if (done && k == Kind.SCREEN && p.screenType != null) {
            Text(stringResource(R.string.unlock_calib_screen_is, p.screenType!!), style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(start = 34.dp))
            if (p.screenMismatch) {
                val enrolled = UnlockVault.get(ctx, UnlockVault.Slot.SCREEN)?.kind?.name?.lowercase() ?: ""
                Text(stringResource(R.string.unlock_calib_screen_mismatch, enrolled), style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error, modifier = Modifier.padding(start = 34.dp))
            }
        }
        if (done && k == Kind.APPS) {
            Text(stringResource(R.string.unlock_calib_done), style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(start = 34.dp))
        }
    }
    EndRow {
        TextButton(onClick = onRecalibrate) { Text(stringResource(R.string.unlock_calib_recalibrate)) }
        TextButton(onClick = onDone) { Text(stringResource(R.string.unlock_calib_close)) }
    }
}

// --- pieces ---

private enum class Status { WAITING, DONE, MISSED }

@Composable
private fun StatusHeader(k: Kind, status: Status) {
    val label = stringResource(if (k == Kind.SCREEN) R.string.unlock_calib_step_screen else R.string.unlock_calib_step_app)
    Row(Modifier.fillMaxWidth().padding(top = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        when (status) {
            Status.WAITING -> CircularProgressIndicator(strokeWidth = 2.dp, modifier = Modifier.size(20.dp))
            Status.DONE -> Icon(Icons.Outlined.CheckCircle, null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(22.dp))
            Status.MISSED -> Icon(Icons.Outlined.ErrorOutline, null, tint = MaterialTheme.colorScheme.error, modifier = Modifier.size(22.dp))
        }
        Text(label, style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
        Text(stringResource(when (status) {
            Status.WAITING -> R.string.unlock_calib_st_waiting
            Status.DONE -> R.string.unlock_calib_learned
            Status.MISSED -> R.string.unlock_calib_st_missed
        }), style = MaterialTheme.typography.labelMedium,
            color = when (status) { Status.DONE -> MaterialTheme.colorScheme.primary; Status.MISSED -> MaterialTheme.colorScheme.error; else -> MaterialTheme.colorScheme.onSurfaceVariant })
    }
}

@Composable
private fun StepsFor(k: Kind, dim: Boolean) {
    val c = if (dim) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface
    if (k == Kind.SCREEN) {
        Step(Icons.Outlined.Lock, stringResource(R.string.unlock_calib_g_screen1), c)
        Step(Icons.Outlined.ArrowUpward, stringResource(R.string.unlock_calib_g_screen2), c)
        Step(Icons.Outlined.Dialpad, stringResource(R.string.unlock_calib_g_screen3), c)
    } else {
        Step(Icons.Outlined.Apps, stringResource(R.string.unlock_calib_g_app1), c)
        Step(Icons.Outlined.TouchApp, stringResource(R.string.unlock_calib_g_app2), c)
        Step(Icons.Outlined.Dialpad, stringResource(R.string.unlock_calib_g_app3), c)
    }
}

@Composable private fun Title(text: String) = Text(text, style = MaterialTheme.typography.titleLarge)

@Composable
private fun CheckRow(label: String, checked: Boolean, onToggle: () -> Unit) {
    Row(Modifier.fillMaxWidth().toggleable(value = checked, onValueChange = { onToggle() }),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Checkbox(checked = checked, onCheckedChange = { onToggle() })
        Text(label, style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.Medium)
    }
}

@Composable private fun StepHeader(text: String) =
    Text(text, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 2.dp))

@Composable
private fun Step(icon: ImageVector, text: String, tint: androidx.compose.ui.graphics.Color = androidx.compose.ui.graphics.Color.Unspecified) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.padding(start = 6.dp)) {
        Icon(icon, null, tint = if (tint == androidx.compose.ui.graphics.Color.Unspecified) MaterialTheme.colorScheme.onSurface else tint, modifier = Modifier.size(22.dp))
        Text(text, style = MaterialTheme.typography.bodyMedium, color = if (tint == androidx.compose.ui.graphics.Color.Unspecified) MaterialTheme.colorScheme.onSurface else tint)
    }
}

@Composable private fun EndRow(content: @Composable () -> Unit) =
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) { content() }

private fun toggle(set: Set<Kind>, k: Kind) = if (k in set) set - k else set + k
