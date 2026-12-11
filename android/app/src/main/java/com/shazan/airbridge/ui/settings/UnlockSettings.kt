package com.shazan.airbridge.ui.settings

import android.content.Intent
import android.provider.Settings
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import com.shazan.airbridge.R
import com.shazan.airbridge.phone.unlock.PhoneUnlock
import com.shazan.airbridge.ui.theme.AbCard
import com.shazan.airbridge.ui.theme.Dimens
import com.shazan.airbridge.ui.theme.InfoRow
import com.shazan.airbridge.ui.theme.RowDivider
import com.shazan.airbridge.ui.theme.SectionHeader
import com.shazan.airbridge.ui.theme.SwitchRow

/**
 * Settings › "Unlock with a computer" (§16): the switch, and the one Android setting that makes it work without a
 * PIN (Extend Unlock with the computer as a trusted device).
 */
@Composable
internal fun UnlockSection() {
    val ctx = LocalContext.current
    var on by remember { mutableStateOf(PhoneUnlock.allowed(ctx)) }
    SectionHeader(stringResource(R.string.unlock_section))
    AbCard {
        SwitchRow(stringResource(R.string.unlock_switch), stringResource(R.string.unlock_switch_sub), on, { v ->
            on = v
            PhoneUnlock.setAllowed(ctx, v)
        })
        if (on) {
            RowDivider()
            InfoRow(title = stringResource(R.string.unlock_trust), subtitle = stringResource(R.string.unlock_trust_sub), trailing = {
                TextButton(onClick = {
                    try { ctx.startActivity(Intent(Settings.ACTION_SECURITY_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) } catch (_: Throwable) {}
                }, modifier = Modifier.height(Dimens.touch)) { Text(stringResource(R.string.open)) }
            })
        }
    }
}
