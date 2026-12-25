package com.shazan.airbridge.update

import android.text.format.Formatter
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import com.shazan.airbridge.R
import com.shazan.airbridge.ui.theme.AbCard
import com.shazan.airbridge.ui.theme.Dimens
import com.shazan.airbridge.ui.theme.InfoRow
import com.shazan.airbridge.ui.theme.PrimaryButton
import com.shazan.airbridge.ui.theme.SwitchRow

/** "AirBridge 3.5 is ready", on top of the devices; nothing at all when there is nothing new. */
@Composable
internal fun UpdateCard() {
    // Each time the app comes to the front (it can run for days in the background); Updater keeps it to every few hours.
    val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    androidx.compose.runtime.DisposableEffect(owner) {
        val o = androidx.lifecycle.LifecycleEventObserver { _, e -> if (e == androidx.lifecycle.Lifecycle.Event.ON_RESUME) Updater.look() }
        owner.lifecycle.addObserver(o)
        onDispose { owner.lifecycle.removeObserver(o) }
    }
    val ctx = LocalContext.current
    val state by Updater.state.collectAsState()
    var last by remember { mutableStateOf(state) }
    if (state != Updater.State.None) last = state
    AnimatedVisibility(state != Updater.State.None) {
        AbCard(Modifier.padding(bottom = Dimens.sm)) {
            Column(Modifier.padding(start = Dimens.md, top = Dimens.sm, end = Dimens.xs, bottom = Dimens.md), verticalArrangement = Arrangement.spacedBy(Dimens.xs)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(when (val s = last) {
                        is Updater.State.Ready -> stringResource(R.string.upd_ready, s.version)
                        is Updater.State.Loading -> stringResource(R.string.upd_loading, s.version)
                        is Updater.State.Installing -> stringResource(R.string.upd_installing, s.version)
                        is Updater.State.Failed -> stringResource(R.string.upd_failed)
                        else -> ""
                    }, style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                    IconButton(onClick = { Updater.later() }) { Icon(Icons.Outlined.Close, contentDescription = stringResource(R.string.upd_later), tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(Dimens.iconSm)) }
                }
                Column(Modifier.padding(end = Dimens.sm), verticalArrangement = Arrangement.spacedBy(Dimens.sm)) {
                    when (val s = last) {
                        is Updater.State.Ready -> {
                            if (s.notes.isNotBlank()) Text(s.notes, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 6, overflow = TextOverflow.Ellipsis)
                            PrimaryButton(stringResource(R.string.upd_go, Formatter.formatShortFileSize(ctx, s.size)), onClick = { Updater.update() })
                        }
                        is Updater.State.Loading -> LinearProgressIndicator(progress = { s.part }, modifier = Modifier.fillMaxWidth(), trackColor = MaterialTheme.colorScheme.surfaceVariant)
                        is Updater.State.Failed -> {
                            Text(s.why, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            PrimaryButton(stringResource(R.string.upd_again), onClick = { Updater.update() })
                        }
                        else -> {}
                    }
                }
            }
        }
    }
}

/** The switch in Settings. */
@Composable
internal fun UpdateSwitch() {
    var on by remember { mutableStateOf(Updater.on) }
    SwitchRow(stringResource(R.string.upd_switch), stringResource(R.string.upd_switch_sub), on, { on = it; Updater.on = it })
    if (!Updater.canCheck) return
    val checked by Updater.checked.collectAsState()
    InfoRow(title = stringResource(R.string.upd_check), subtitle = when (val c = checked) {
        Updater.Checked.Idle -> null
        Updater.Checked.Looking -> stringResource(R.string.upd_looking)
        Updater.Checked.Latest -> stringResource(R.string.upd_latest)
        Updater.Checked.NoAnswer -> stringResource(R.string.upd_no_answer)
        is Updater.Checked.Found -> stringResource(R.string.upd_ready, c.version)
    }, trailing = {
        TextButton(onClick = { Updater.check() }, enabled = checked != Updater.Checked.Looking, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.upd_check_now)) }
    })
}
