package com.shazan.airbridge.ui.devices

import android.content.Intent
import android.provider.Settings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.style.TextOverflow
import com.shazan.airbridge.R
import com.shazan.airbridge.airweb.AirWebActivity
import com.shazan.airbridge.airweb.AirWebRunningCard
import com.shazan.airbridge.airweb.AirWebSession
import com.shazan.airbridge.app.AirBridgeService
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.DeviceOrder
import com.shazan.airbridge.connection.Identity
import com.shazan.airbridge.connection.PeerStatus
import com.shazan.airbridge.connection.pairing.PairedPeer
import com.shazan.airbridge.control.InputRouter
import com.shazan.airbridge.control.RemoteControlSetup
import com.shazan.airbridge.control.accessibility.ControlAccessibilityService
import com.shazan.airbridge.control.trackpad.TrackpadActivity
import com.shazan.airbridge.ui.common.rememberResumeTick
import com.shazan.airbridge.ui.common.toast
import com.shazan.airbridge.ui.theme.AbCard
import com.shazan.airbridge.ui.theme.AbScaffold
import com.shazan.airbridge.ui.theme.AbTheme
import com.shazan.airbridge.ui.theme.Dimens
import com.shazan.airbridge.ui.theme.EmptyState
import com.shazan.airbridge.ui.theme.LocalBarRoom
import com.shazan.airbridge.ui.theme.SectionHeader

// ---- Devices ----

@Composable
internal fun DevicesScreen(
    paired: List<PairedPeer>,
    onForget: (PairedPeer) -> Unit,
) {
    val ctx = LocalContext.current
    val status by ConnectionHub.status.collectAsState()
    val transfers by ConnectionHub.transfers.collectAsState()
    val myName by Identity.nameFlow.collectAsState()
    // The lease holder as the input half reports it: cleared the moment its session ends (§8.6).
    val controller by InputRouter.controlledBy.collectAsState()
    val showingTo by com.shazan.airbridge.mirror.PhoneMirror.streaming.collectAsState()
    var forgetting by remember { mutableStateOf<PairedPeer?>(null) }
    val devices = remember(paired, status) { DeviceOrder.sort(paired, status) }
    val airWeb by AirWebSession.current.collectAsState()
    val readyPeers by InputRouter.peers.collectAsState()
    val setupDismissed by RemoteControlSetup.cardDismissed.collectAsState()
    // Re-checked on every resume (the user comes back from the system settings).
    val ownOff by com.shazan.airbridge.payment.PaymentPause.state.collectAsState()
    // Off because AirBridge itself switched it off (payment app, or no device for a minute) is not "needs setup".
    // Only whether the permission is on: the service itself takes a moment to start after an update or a restart, and
    // going by that made the card flash on and off while the permission was on all along.
    val permitted = rememberControlPermitted()
    val accessibilityOff = !permitted && !ownOff.ownOff

    forgetting?.let { p ->
        AlertDialog(
            onDismissRequest = { forgetting = null },
            title = { Text(stringResource(R.string.forget_q, p.name)) },
            text = { Text(stringResource(R.string.forget_body)) },
            confirmButton = { TextButton(onClick = { forgetting = null; onForget(p) }) { Text(stringResource(R.string.forget), color = AbTheme.status.danger) } },
            dismissButton = { TextButton(onClick = { forgetting = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }

    AbScaffold(
        title = stringResource(R.string.app_brand),
        // AirWeb: send or receive with a device that doesn't have AirBridge, through its browser.
        actions = { IconButton(onClick = { ctx.startActivity(AirWebActivity.intent(ctx, emptyList())) }) { Icon(Icons.Outlined.QrCode2, contentDescription = stringResource(R.string.airweb)) } },
    ) {
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = LocalBarRoom.current), verticalArrangement = Arrangement.spacedBy(Dimens.sm)) {
            item(key = "update") { com.shazan.airbridge.update.UpdateCard() }
            // Only nag when a computer is paired: phone-to-phone file transfer never needs remote control
            // (it is still in Settings for anyone who wants one phone to drive another).
            if (accessibilityOff && !setupDismissed && paired.any { it.plat != "android" }) item(key = "a11y") {
                RemoteControlSetupCard(
                    noun = RemoteControlSetup.controllerNoun(),
                    onOpen = {
                        try { ctx.startActivity(RemoteControlSetup.settingsIntent()) }
                        catch (_: Exception) { toast(ctx, ctx.getString(R.string.not_available)) }
                    },
                    onDismiss = { RemoteControlSetup.dismissCard() },
                )
            }
            item {
                Text(stringResource(R.string.this_phone_named, myName), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            // AirWeb goes on after its screen closes: show that it is on, and let it be stopped from here too.
            airWeb?.let { m -> item(key = "airweb-running") { AirWebRunningCard(m) } }
            val list = transfers.values.sortedBy { it.key }
            if (list.isNotEmpty()) {
                item { SectionHeader(stringResource(R.string.transfers)) }
                items(list, key = { "xfer:" + it.key }) { TransferCard(it) }
            }
            item { SectionHeader(stringResource(R.string.devices)) }
            if (paired.isEmpty()) item {
                AbCard { EmptyState(Icons.Outlined.Devices, stringResource(R.string.no_devices), stringResource(R.string.no_devices_sub)) }
            }
            items(devices, key = { it.id }) { peer ->
                val st = status[peer.id] ?: PeerStatus.OFFLINE
                DeviceCard(
                    modifier = Modifier.animateItem(),
                    peer = peer,
                    caps = readyPeers.firstOrNull { it.id == peer.id }?.caps.orEmpty(),
                    status = st,
                    controllingYou = st == PeerStatus.CONNECTED && controller == peer.id,
                    showingScreen = showingTo == peer.id,
                    onForget = { forgetting = peer },
                    onTrackpad = { mode ->
                        ctx.startActivity(
                            Intent(ctx, TrackpadActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
                                .putExtra(TrackpadActivity.EXTRA_PEER, peer.id)
                                .putExtra(TrackpadActivity.EXTRA_MODE, mode.name),
                        )
                    },
                    onDisconnect = { ConnectionHub.disconnect(peer.id) },
                    onConnect = {
                        AirBridgeService.start(ctx)
                        // A device that dials this phone can't be dialled back from here: say what to do.
                        if (!ConnectionHub.connect(peer.id)) toast(ctx, ctx.getString(R.string.connect_from_other, peer.name))
                    },
                    onToggleClipboard = { ConnectionHub.setClipboardOff(peer.id, !peer.clipboardOff) },
                )
            }
            item { Spacer(Modifier.height(Dimens.md)) }
        }
    }
}

/**
 * Whether AirBridge's control service is allowed: switched on in the system's accessibility settings, or switched off for
 * a while by AirBridge itself (a payment app in front, no computer connected), which it saves before it switches them
 * off. Off only counts once it has stayed off for [OFF_FOR_MS]: the card used to flash in the moment between AirBridge
 * switching its services off and saying it was AirBridge.
 */
@Composable
private fun rememberControlPermitted(): Boolean {
    val ctx = LocalContext.current
    fun read(): Boolean {
        if (com.shazan.airbridge.payment.PaymentPause.removedEntries(ctx).isNotEmpty()) return true
        val want = android.content.ComponentName(ctx, ControlAccessibilityService::class.java).flattenToString()
        val on = android.provider.Settings.Secure.getString(ctx.contentResolver, android.provider.Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
        return com.shazan.airbridge.payment.EnabledServices.split(on).any {
            com.shazan.airbridge.payment.EnabledServices.normal(it) == com.shazan.airbridge.payment.EnabledServices.normal(want)
        }
    }
    var permitted by remember { mutableStateOf(true) } // off is only believed once it has lasted
    androidx.compose.runtime.DisposableEffect(Unit) {
        val main = android.os.Handler(android.os.Looper.getMainLooper())
        val confirmOff = Runnable { permitted = read() }
        val obs = object : android.database.ContentObserver(main) {
            override fun onChange(selfChange: Boolean) {
                main.removeCallbacks(confirmOff)
                if (read()) permitted = true else main.postDelayed(confirmOff, OFF_FOR_MS)
            }
        }
        ctx.contentResolver.registerContentObserver(
            android.provider.Settings.Secure.getUriFor(android.provider.Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES), false, obs)
        if (read()) permitted = true else main.postDelayed(confirmOff, OFF_FOR_MS)
        onDispose { ctx.contentResolver.unregisterContentObserver(obs); main.removeCallbacks(confirmOff) }
    }
    return permitted
}

private const val OFF_FOR_MS = 2_000L
