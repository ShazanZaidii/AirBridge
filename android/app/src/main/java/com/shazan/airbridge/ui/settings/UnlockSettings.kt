package com.shazan.airbridge.ui.settings

import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import com.shazan.airbridge.R
import com.shazan.airbridge.phone.unlock.PhoneUnlock
import com.shazan.airbridge.phone.unlock.UnlockVault
import com.shazan.airbridge.ui.theme.AbCard
import com.shazan.airbridge.ui.theme.Dimens
import com.shazan.airbridge.ui.theme.InfoRow
import com.shazan.airbridge.ui.theme.RowDivider
import com.shazan.airbridge.ui.theme.SectionHeader
import com.shazan.airbridge.ui.theme.SwitchRow

/**
 * Settings › "Unlock with a computer" (§16): the switch, and where the user enrols their own lock - the phone's
 * lock screen and (optionally) the app lock - so a computer with Touch ID can open them. The lock is drawn/typed
 * here and sealed in [UnlockVault]; it is never shown back, logged or sent anywhere.
 */
@Composable
internal fun UnlockSection() {
    val ctx = LocalContext.current
    var on by remember { mutableStateOf(PhoneUnlock.allowed(ctx)) }
    var bump by remember { mutableIntStateOf(0) }           // recompose the rows after a save/remove
    var enrolling by remember { mutableStateOf<UnlockVault.Slot?>(null) }
    var calibrating by remember { mutableStateOf(false) }

    SectionHeader(stringResource(R.string.unlock_section))
    AbCard {
        SwitchRow(stringResource(R.string.unlock_switch), stringResource(R.string.unlock_switch_sub), on, { v ->
            on = v; PhoneUnlock.setAllowed(ctx, v)
        })
        if (on) {
            RowDivider()
            LockRow(R.string.unlock_screen_row, UnlockVault.Slot.SCREEN, bump, onSetUp = { enrolling = it },
                onRemove = { UnlockVault.clear(ctx, it); PhoneUnlock.onEnrollmentChanged(); bump++ })
            RowDivider()
            LockRow(R.string.unlock_apps_row, UnlockVault.Slot.APPS, bump, onSetUp = { enrolling = it },
                onRemove = { UnlockVault.clear(ctx, it); PhoneUnlock.onEnrollmentChanged(); bump++ })
            RowDivider()
            InfoRow(title = stringResource(R.string.unlock_calib_row), subtitle = stringResource(R.string.unlock_calib_oneline), trailing = {
                TextButton(onClick = { calibrating = true }, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.unlock_calib_btn)) }
            })
            RowDivider()
            InfoRow(title = stringResource(R.string.unlock_touchid_row), subtitle = stringResource(R.string.unlock_touchid_sub))
        }
    }

    enrolling?.let { slot ->
        UnlockEnrollDialog(slot = slot, onDismiss = { enrolling = null }, onSaved = { bump++ })
    }
    if (calibrating) UnlockCalibrateDialog(onDismiss = { calibrating = false })
}

@Composable
private fun LockRow(titleRes: Int, slot: UnlockVault.Slot, bump: Int, onSetUp: (UnlockVault.Slot) -> Unit, onRemove: (UnlockVault.Slot) -> Unit) {
    val ctx = LocalContext.current
    val cred = remember(bump) { UnlockVault.get(ctx, slot) }
    val subtitle = when (cred?.kind) {
        UnlockVault.Kind.PATTERN -> stringResource(R.string.unlock_set_pattern)
        UnlockVault.Kind.PIN -> stringResource(R.string.unlock_set_pin)
        UnlockVault.Kind.PASSWORD -> stringResource(R.string.unlock_set_password)
        null -> stringResource(R.string.unlock_not_set)
    }
    InfoRow(title = stringResource(titleRes), subtitle = subtitle, trailing = {
        if (cred != null) {
            TextButton(onClick = { onRemove(slot) }, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.unlock_remove)) }
        }
        TextButton(onClick = { onSetUp(slot) }, modifier = Modifier.height(Dimens.touch)) {
            Text(stringResource(if (cred != null) R.string.unlock_change else R.string.unlock_setup))
        }
    })
}
