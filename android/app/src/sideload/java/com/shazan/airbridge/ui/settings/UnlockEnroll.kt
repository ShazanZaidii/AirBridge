package com.shazan.airbridge.ui.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.material3.MaterialTheme
import com.shazan.airbridge.R
import com.shazan.airbridge.phone.unlock.PhoneUnlock
import com.shazan.airbridge.phone.unlock.UnlockVault

/**
 * Dialog that enrols the user's own lock (§16) into [UnlockVault]: the user picks their lock type and draws/types
 * it twice. Nothing is shown back or logged; it goes straight into the Keystore-sealed vault.
 */
@Composable
internal fun UnlockEnrollDialog(slot: UnlockVault.Slot, onDismiss: () -> Unit, onSaved: () -> Unit) {
    val ctx = LocalContext.current
    var kind by remember { mutableStateOf(UnlockVault.Kind.PATTERN) }
    var first by remember { mutableStateOf<List<Int>>(emptyList()) }
    var confirming by remember { mutableStateOf(false) }
    var s1 by remember { mutableStateOf("") }
    var s2 by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }

    fun reset() { first = emptyList(); confirming = false; s1 = ""; s2 = ""; error = null }

    fun save(cred: UnlockVault.Cred) {
        if (UnlockVault.set(ctx, slot, cred)) { PhoneUnlock.onEnrollmentChanged(); onSaved(); onDismiss() }
        else error = ctx.getString(R.string.unlock_err_invalid)
    }

    val accent = MaterialTheme.colorScheme.primary
    val dim = MaterialTheme.colorScheme.outline

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(if (slot == UnlockVault.Slot.SCREEN) R.string.unlock_enroll_title_screen else R.string.unlock_enroll_title_apps)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                    UnlockVault.Kind.entries.forEach { k ->
                        FilterChip(selected = kind == k, onClick = { kind = k; reset() }, label = {
                            Text(stringResource(when (k) {
                                UnlockVault.Kind.PATTERN -> R.string.unlock_kind_pattern
                                UnlockVault.Kind.PIN -> R.string.unlock_kind_pin
                                UnlockVault.Kind.PASSWORD -> R.string.unlock_kind_password
                            }))
                        })
                    }
                }

                when (kind) {
                    UnlockVault.Kind.PATTERN -> {
                        Text(stringResource(if (!confirming) R.string.unlock_draw else R.string.unlock_draw_again),
                            style = MaterialTheme.typography.bodyMedium)
                        PatternPad(accent = accent, dim = dim, onChange = {}, onComplete = { seq ->
                            if (!confirming) {
                                if (seq.size < 4) error = ctx.getString(R.string.unlock_err_short_pattern)
                                else { first = seq; confirming = true; error = null }
                            } else {
                                if (seq == first) save(UnlockVault.Cred(UnlockVault.Kind.PATTERN, pattern = seq))
                                else { error = ctx.getString(R.string.unlock_err_nomatch); first = emptyList(); confirming = false }
                            }
                        })
                    }
                    UnlockVault.Kind.PIN -> CredFields(s1, { s1 = it }, s2, { s2 = it }, numeric = true,
                        enterLabel = R.string.unlock_pin_enter, confirmLabel = R.string.unlock_pin_confirm)
                    UnlockVault.Kind.PASSWORD -> CredFields(s1, { s1 = it }, s2, { s2 = it }, numeric = false,
                        enterLabel = R.string.unlock_pw_enter, confirmLabel = R.string.unlock_pw_confirm)
                }

                error?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
            }
        },
        confirmButton = {
            if (kind != UnlockVault.Kind.PATTERN) {
                TextButton(onClick = {
                    if (s1 != s2) { error = ctx.getString(R.string.unlock_err_nomatch); return@TextButton }
                    save(UnlockVault.Cred(kind, secret = s1))
                }) { Text(stringResource(R.string.unlock_save)) }
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.unlock_cancel)) } },
    )
}

@Composable
private fun CredFields(
    v1: String, on1: (String) -> Unit, v2: String, on2: (String) -> Unit,
    numeric: Boolean, enterLabel: Int, confirmLabel: Int,
) {
    val opts = KeyboardOptions(keyboardType = if (numeric) KeyboardType.NumberPassword else KeyboardType.Password)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedTextField(value = v1, onValueChange = on1, singleLine = true, keyboardOptions = opts,
            visualTransformation = PasswordVisualTransformation(), modifier = Modifier.fillMaxWidth(),
            label = { Text(stringResource(enterLabel)) })
        OutlinedTextField(value = v2, onValueChange = on2, singleLine = true, keyboardOptions = opts,
            visualTransformation = PasswordVisualTransformation(), modifier = Modifier.fillMaxWidth(),
            label = { Text(stringResource(confirmLabel)) })
    }
}
