package com.shazan.airbridge.ui.settings

import com.shazan.airbridge.ui.common.coachTarget
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.layout.size
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import com.shazan.airbridge.BuildConfig
import com.shazan.airbridge.R
import com.shazan.airbridge.airweb.AirWebActivity
import com.shazan.airbridge.app.AirBridgeService
import com.shazan.airbridge.app.AppLanguage
import com.shazan.airbridge.clipboard.bubble.FloatingBubble
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.Identity
import com.shazan.airbridge.connection.transport.NearbyTransport
import com.shazan.airbridge.connection.transport.WsClient
import com.shazan.airbridge.ui.common.granted
import com.shazan.airbridge.ui.common.rememberResumeTick
import com.shazan.airbridge.ui.common.toast
import com.shazan.airbridge.ui.pairing.rememberNearbyPermission
import com.shazan.airbridge.ui.theme.AbCard
import com.shazan.airbridge.ui.theme.AbScaffold
import com.shazan.airbridge.ui.theme.ChipTone
import com.shazan.airbridge.ui.theme.Dimens
import com.shazan.airbridge.ui.theme.InfoRow
import com.shazan.airbridge.ui.theme.RowDivider
import com.shazan.airbridge.ui.theme.SectionHeader
import com.shazan.airbridge.ui.theme.StatusChip
import com.shazan.airbridge.ui.theme.SwitchRow
import kotlinx.coroutines.launch

// ---- Settings ----

@Composable
internal fun SettingsScreen(tab: Boolean, onBack: () -> Unit, onOpenLinkDebug: () -> Unit, onOpenSetup: () -> Unit, onOpenGuide: () -> Unit) {
    BackHandler(enabled = com.shazan.airbridge.ui.theme.LocalPageShown.current, onBack = onBack)
    val ctx = LocalContext.current
    val prefs = remember { ctx.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE) }
    val resumeTick = rememberResumeTick()
    val scope = rememberCoroutineScope()
    val myName by Identity.nameFlow.collectAsState()

    var invertX by remember { mutableStateOf(prefs.getBoolean("INVERT_X", false)) }
    var invertY by remember { mutableStateOf(prefs.getBoolean("INVERT_Y", false)) }
    var bubble by remember { mutableStateOf(prefs.getBoolean(FloatingBubble.PREF_ENABLED, true)) }
    var autoConnect by remember { mutableStateOf(prefs.getBoolean(WsClient.PREF_AUTO_CONNECT, true)) }
    var forgetInactive by remember { mutableStateOf(prefs.getBoolean(ConnectionHub.PREF_FORGET_INACTIVE_30D, false)) }
    var visible by remember { mutableStateOf(prefs.getBoolean(NearbyTransport.PREF_VISIBLE, false)) }
    var renaming by remember { mutableStateOf(false) }
    var pickingLanguage by remember { mutableStateOf(false) }
    var language by remember { mutableStateOf(AppLanguage.current(ctx)) }

    // A TV (#52) is driven from the computers: what only makes sense on a phone isn't shown there.
    val tv = remember { com.shazan.airbridge.app.Tv.isTv(ctx) }
    val canWriteSettings = remember(resumeTick) { Settings.System.canWrite(ctx) }
    val hasOverlay = remember(resumeTick) { Settings.canDrawOverlays(ctx) }
    // Back from the overlay settings with it granted: show the bubble now.
    LaunchedEffect(hasOverlay) { if (hasOverlay && AirBridgeService.isRunning) AirBridgeService.start(ctx, AirBridgeService.ACTION_REFRESH_BUBBLE) }

    val (_, requestNearby) = rememberNearbyPermission { ok ->
        if (ok) {
            visible = true
            NearbyTransport.setVisible(true)
            AirBridgeService.start(ctx)
        } else toast(ctx, ctx.getString(R.string.nearby_needed))
    }

    fun open(intent: Intent) = scope.launch {
        try { ctx.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) } catch (_: Exception) { toast(ctx, ctx.getString(R.string.not_available)) }
    }
    fun openOverlaySettings() = open(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:${ctx.packageName}")))

    if (renaming) {
        var name by remember { mutableStateOf(Identity.customName ?: "") }
        AlertDialog(
            onDismissRequest = { renaming = false },
            title = { Text(stringResource(R.string.phone_name)) },
            text = {
                OutlinedTextField(value = name, onValueChange = { name = it.take(64) }, singleLine = true,
                    label = { Text(stringResource(R.string.shown_on_other)) }, placeholder = { Text(Identity.defaultName) })
            },
            confirmButton = { TextButton(onClick = { ConnectionHub.renameSelf(name); renaming = false }) { Text(stringResource(R.string.save)) } },
            dismissButton = { TextButton(onClick = { renaming = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }

    // Settings › Language takes the whole page, with its search.
    if (pickingLanguage) {
        LanguagePickerScreen(current = language, onBack = { pickingLanguage = false }) { tag ->
            pickingLanguage = false
            language = tag
            AppLanguage.set(ctx, tag) { (ctx as? android.app.Activity)?.recreate() }
        }
        return
    }

    // Long-press the title: hidden Wi-Fi Direct test screen (device tests S-W2/S-W3/S-W4).
    // Setup unfinished: the screen dims and an arrow points at the card, the way a game shows which button to press.
    val setupTarget = remember { com.shazan.airbridge.ui.common.CoachTarget() }
    var coachGone by remember { mutableStateOf(false) }
    val (setupReady, setupTotal) = remember(resumeTick) { PermissionPlan.progress(ctx) }
    val nextStep = remember(resumeTick) { PermissionPlan.nextStepTitle(ctx) }
    androidx.compose.foundation.layout.Box(Modifier.fillMaxSize()) {
    AbScaffold(title = stringResource(R.string.settings), onBack = if (tab) null else onBack, onTitleLongPress = onOpenLinkDebug) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = com.shazan.airbridge.ui.theme.LocalBarRoom.current)) {
            Spacer(Modifier.height(Dimens.sm))
            androidx.compose.foundation.layout.Box(Modifier.coachTarget(setupTarget)) { SetupEntryCard(onOpenSetup) }

            SectionHeader(stringResource(R.string.this_phone))
            AbCard {
                InfoRow(title = stringResource(R.string.name), subtitle = myName, trailing = {
                    IconButton(onClick = { renaming = true }) { Icon(Icons.Outlined.Edit, contentDescription = stringResource(R.string.rename_phone)) }
                })
                RowDivider()
                SwitchRow(stringResource(R.string.visible_nearby), stringResource(R.string.visible_nearby_sub), visible, { on ->
                    if (on) requestNearby()
                    else {
                        visible = false
                        NearbyTransport.setVisible(false)
                        AirBridgeService.stopIfIdle(ctx)
                    }
                })
                RowDivider()
                InfoRow(title = stringResource(R.string.airweb), subtitle = stringResource(R.string.airweb_settings_sub), onClick = { ctx.startActivity(AirWebActivity.intent(ctx, emptyList())) }, trailing = {
                    TextButton(onClick = { ctx.startActivity(AirWebActivity.intent(ctx, emptyList())) }, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.open)) }
                })
                RowDivider()
                InfoRow(title = stringResource(R.string.cg_settings), subtitle = stringResource(R.string.cg_settings_sub), onClick = { ctx.startActivity(android.content.Intent(ctx, com.shazan.airbridge.control.target.ControlGuideActivity::class.java)) }, trailing = {
                    TextButton(onClick = { ctx.startActivity(android.content.Intent(ctx, com.shazan.airbridge.control.target.ControlGuideActivity::class.java)) }, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.open)) }
                })
                RowDivider()
                InfoRow(
                    title = stringResource(R.string.language),
                    subtitle = AppLanguage.choices.firstOrNull { it.first == language && it.first.isNotEmpty() }?.second ?: stringResource(R.string.language_system),
                    modifier = Modifier.clickable { pickingLanguage = true },
                    onClick = { pickingLanguage = true }, trailing = { TextButton(onClick = { pickingLanguage = true }, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.change)) } },
                )
            }

            SectionHeader(stringResource(R.string.connection))
            AbCard {
                SwitchRow(stringResource(R.string.reconnect_auto), stringResource(R.string.reconnect_auto_sub), autoConnect, {
                    autoConnect = it
                    prefs.edit().putBoolean(WsClient.PREF_AUTO_CONNECT, it).apply()
                    if (it) WsClient.retryAllNow(unpause = true)
                })
                RowDivider()
                SwitchRow(stringResource(R.string.forget_inactive_title), stringResource(R.string.forget_inactive_sub), forgetInactive, {
                    forgetInactive = it
                    prefs.edit().putBoolean(ConnectionHub.PREF_FORGET_INACTIVE_30D, it).apply()
                    if (it) ConnectionHub.sweepExpired(ctx)
                })
            }

            // The floating bubble is something to tap on a phone's screen.
            if (!tv) SectionHeader(stringResource(R.string.clipboard))
            if (!tv) AbCard {
                SwitchRow(
                    stringResource(R.string.floating_bubble),
                    if (hasOverlay) stringResource(R.string.bubble_sub)
                    else stringResource(R.string.bubble_needs_overlay),
                    bubble && hasOverlay,
                    {
                        bubble = it
                        prefs.edit().putBoolean(FloatingBubble.PREF_ENABLED, it).apply()
                        if (it && !hasOverlay) openOverlaySettings()
                        else if (AirBridgeService.isRunning) AirBridgeService.start(ctx, AirBridgeService.ACTION_REFRESH_BUBBLE)
                    },
                )
            }
            com.shazan.airbridge.ui.settings.ClipboardAutoSyncCard()

            if (!tv) com.shazan.airbridge.ui.settings.PhoneNotifsSection()

            SectionHeader(stringResource(R.string.remote_control))
            AbCard {
                com.shazan.airbridge.ui.settings.RemoteControlServiceRows()
                RowDivider()
                var wakeOnCursor by remember { mutableStateOf(com.shazan.airbridge.control.target.ScreenWake.onCursor(ctx)) }
                SwitchRow(stringResource(R.string.wake_on_cursor), stringResource(R.string.wake_on_cursor_sub), wakeOnCursor, {
                    wakeOnCursor = it; com.shazan.airbridge.control.target.ScreenWake.setOnCursor(ctx, it)
                })
                // Scroll direction of this phone used as a trackpad, which a TV isn't.
                if (!tv) {
                    RowDivider()
                    SwitchRow(stringResource(R.string.invert_x), null, invertX, { invertX = it; prefs.edit().putBoolean("INVERT_X", it).apply() })
                    RowDivider()
                    SwitchRow(stringResource(R.string.invert_y), null, invertY, { invertY = it; prefs.edit().putBoolean("INVERT_Y", it).apply() })
                }
                // Only where OemGestureSwitches has verified keys for this manufacturer.
                if (com.shazan.airbridge.control.trackpad.OsGestureGuard.switchAvailable) {
                    var osGesturesOff by remember { mutableStateOf(com.shazan.airbridge.control.trackpad.OsGestureGuard.switchEnabled(prefs)) }
                    RowDivider()
                    SwitchRow(
                        stringResource(R.string.os_gestures_off),
                        if (canWriteSettings) stringResource(R.string.os_gestures_off_sub) else stringResource(R.string.needs_modify_settings),
                        osGesturesOff,
                        { on ->
                            osGesturesOff = on
                            prefs.edit().putBoolean(com.shazan.airbridge.control.trackpad.OsGestureGuard.PREF_SWITCHES_OFF, on).apply()
                            if (on && !canWriteSettings) open(Intent(Settings.ACTION_MANAGE_WRITE_SETTINGS, Uri.parse("package:${ctx.packageName}")))
                        },
                    )
                }
            }

            com.shazan.airbridge.ui.settings.MirrorTrustSection()

            // Unlocking with a computer's Touch ID and pausing for UPI apps are phone things.
            if (!tv) com.shazan.airbridge.ui.settings.UnlockSection()

            if (!tv) SectionHeader(stringResource(R.string.pp_title))
            if (!tv) AbCard {
                var ppOn by remember { mutableStateOf(com.shazan.airbridge.payment.PaymentPause.isEnabled(ctx)) }
                val usageOk = remember(resumeTick) { com.shazan.airbridge.payment.PaymentPause.hasUsageAccess(ctx) }
                val secureOk = remember(resumeTick) { com.shazan.airbridge.payment.PaymentPause.canSwitchSecurely(ctx) }
                androidx.compose.runtime.LaunchedEffect(secureOk) { com.shazan.airbridge.payment.PaymentPause.refresh(ctx) }
                SwitchRow(
                    stringResource(R.string.pp_switch), stringResource(R.string.pp_switch_sub), ppOn && secureOk,
                    { on -> ppOn = on; com.shazan.airbridge.payment.PaymentPause.setEnabled(ctx, on) },
                    enabled = secureOk,
                )
                // Without usage access the switch can't do its job: say so right here, only while that is true.
                if (ppOn && secureOk && !usageOk) {
                    RowDivider()
                    AccessRow(stringResource(R.string.pp_usage), stringResource(R.string.pp_usage_sub), false) {
                        open(Intent(Settings.ACTION_USAGE_ACCESS_SETTINGS, Uri.parse("package:${ctx.packageName}")))
                    }
                }
                // The one-time step that needs a computer. Its natural home: right under the switch it makes work properly.
                RowDivider()
                InfoRow(title = stringResource(R.string.pp_secure), subtitle = stringResource(R.string.pp_secure_sub), onClick = if (secureOk) null else onOpenGuide, trailing = {
                    if (secureOk) StatusChip(stringResource(R.string.allowed), ChipTone.SUCCESS)
                    else TextButton(onClick = onOpenGuide, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.auto_show_how)) }
                })
                // #37: banks AirBridge doesn't know, added by hand, and developer options off for the ones that check.
                RowDivider()
                var picking by remember { mutableStateOf(false) }
                var added by remember { mutableStateOf(com.shazan.airbridge.payment.PaymentApps.added(ctx)) }
                val addedNames = remember(added) {
                    added.map { pkg -> try { ctx.packageManager.let { it.getApplicationLabel(it.getApplicationInfo(pkg, 0)).toString() } } catch (_: Throwable) { pkg } }.sorted()
                }
                InfoRow(title = stringResource(R.string.pp_more_apps),
                    subtitle = if (addedNames.isEmpty()) stringResource(R.string.pp_more_apps_none) else addedNames.joinToString(", "),
                    onClick = { picking = true }, trailing = { TextButton(onClick = { picking = true }, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.pp_choose)) } })
                // Read the app list now, off the main thread, so "Choose" opens a full page.
                androidx.compose.runtime.LaunchedEffect(Unit) { BankingAppList.load(ctx, fresh = true) }
                if (picking) com.shazan.airbridge.ui.settings.BankingAppsDialog { picking = false; added = com.shazan.airbridge.payment.PaymentApps.added(ctx) }
                RowDivider()
                var idleOn by remember { mutableStateOf(com.shazan.airbridge.payment.PaymentPause.idleAllowed(ctx)) }
                var askIdleOff by remember { mutableStateOf(false) }
                SwitchRow(stringResource(R.string.idle_switch), stringResource(R.string.idle_switch_sub, stringResource(R.string.setup_auto_title)), idleOn, { on ->
                    if (on) { idleOn = true; com.shazan.airbridge.payment.PaymentPause.setIdleAllowed(ctx, true) } else askIdleOff = true
                })
                if (askIdleOff) IdleOffConfirm(onDismiss = { askIdleOff = false }) { askIdleOff = false; idleOn = false }
                RowDivider()
                var devOff by remember { mutableStateOf(com.shazan.airbridge.payment.DevOptions.isOn(ctx)) }
                SwitchRow(stringResource(R.string.pp_dev_off), stringResource(R.string.pp_dev_off_sub), devOff && secureOk, {
                    devOff = it; com.shazan.airbridge.payment.DevOptions.setOn(ctx, it)
                }, enabled = secureOk)
            }

            AdvancedSection()

            SectionHeader(stringResource(R.string.about))
            AbCard {
                InfoRow(title = stringResource(R.string.about_version, BuildConfig.VERSION_NAME), subtitle = stringResource(R.string.about_sub),
                    modifier = Modifier.pointerInput(Unit) { detectTapGestures(onLongPress = { onOpenLinkDebug() }) })
                com.shazan.airbridge.update.UpdateSwitch()
                RowDivider()
                // #73: closes AirBridge for real (Force stop alone doesn't: Android starts it again at once).
                InfoRow(title = stringResource(R.string.set_quit), subtitle = stringResource(R.string.set_quit_sub), onClick = {
                        com.shazan.airbridge.app.AppQuit.quit(ctx)
                        (ctx as? android.app.Activity)?.finishAndRemoveTask()
                    }, trailing = {
                    TextButton(onClick = {
                        com.shazan.airbridge.app.AppQuit.quit(ctx)
                        (ctx as? android.app.Activity)?.finishAndRemoveTask()
                    }, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.svc_quit)) }
                })
            }

            SectionHeader(stringResource(R.string.donate_header))
            AbCard {
                val sponsorUrl = stringResource(R.string.sponsor_url)
                InfoRow(title = stringResource(R.string.pizza_title), subtitle = stringResource(R.string.pizza_sub), leading = { PizzaSlice() }, onClick = { com.shazan.airbridge.ui.common.openLink(ctx, sponsorUrl) }, trailing = {
                    TextButton(onClick = { com.shazan.airbridge.ui.common.openLink(ctx, sponsorUrl) }, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.open)) }
                })
                RowDivider()
                UpiRow()
            }
            Spacer(Modifier.height(Dimens.xl))
        }
    }
    if (!coachGone && setupReady < setupTotal && nextStep != null) com.shazan.airbridge.ui.common.Coachmark(
        target = setupTarget,
        title = stringResource(R.string.nudge_title),
        body = com.shazan.airbridge.ui.common.coachNext(stringResource(R.string.coach_count, setupReady, setupTotal), stringResource(R.string.coach_next_label),
            PermissionPlan.nextAction(ctx) ?: stringResource(nextStep), stringResource(R.string.coach_tail_card)),
        dismiss = stringResource(R.string.not_now),
        onTap = { coachGone = true; onOpenSetup() },
        onDismiss = { coachGone = true },
    )
    }
}
@Composable
private fun AccessRow(title: String, subtitle: String, granted: Boolean, onOpen: () -> Unit) {
    InfoRow(title = title, subtitle = subtitle, onClick = if (granted) null else onOpen, trailing = {
        if (granted) StatusChip(stringResource(R.string.allowed), ChipTone.SUCCESS)
        else TextButton(onClick = onOpen, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.allow)) }
    })
}

/**
 * "In India? Pay with UPI", under "Buy me a pizza". Opens the phone's UPI apps (Google Pay, PhonePe, Paytm…) with the
 * UPI ID filled in and the amount left to the person. With no UPI app, the ID is copied instead.
 */
@Composable
private fun UpiRow() {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val uri = stringResource(R.string.upi_uri)
    val id = stringResource(R.string.upi_id)
    val chooserTitle = stringResource(R.string.upi_title)
    InfoRow(
        title = stringResource(R.string.upi_title), subtitle = stringResource(R.string.upi_sub),
        leading = {
            androidx.compose.foundation.layout.Box(Modifier.size(40.dp), contentAlignment = androidx.compose.ui.Alignment.Center) {
                Text("₹", style = MaterialTheme.typography.headlineSmall, color = MaterialTheme.colorScheme.onSurface)
            }
        },
        trailing = {
            TextButton(onClick = {
                val pay = android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(uri))
                val apps = ctx.packageManager.queryIntentActivities(pay, 0)
                if (apps.isNotEmpty()) {
                    runCatching { ctx.startActivity(android.content.Intent.createChooser(pay, chooserTitle).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)) }
                } else {
                    ctx.getSystemService(android.content.ClipboardManager::class.java)?.setPrimaryClip(android.content.ClipData.newPlainText("UPI ID", id))
                    android.widget.Toast.makeText(ctx, ctx.getString(R.string.upi_copied, id), android.widget.Toast.LENGTH_LONG).show()
                }
            }, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.upi_pay)) }
        },
    )
}
