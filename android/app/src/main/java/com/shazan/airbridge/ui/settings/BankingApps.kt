package com.shazan.airbridge.ui.settings

import android.content.Intent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Checkbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.shazan.airbridge.R
import com.shazan.airbridge.payment.PaymentApps
import com.shazan.airbridge.ui.theme.AbScaffold
import com.shazan.airbridge.ui.theme.Dimens

/** #37: pick more banking apps for payment pause, from the apps on the phone that have an icon in the app drawer. */
@Composable
internal fun BankingAppsDialog(onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    var chosen by remember { mutableStateOf(PaymentApps.added(ctx)) }
    val apps = remember {
        val pm = ctx.packageManager
        pm.queryIntentActivities(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0)
            .map { it.activityInfo.packageName }.distinct()
            .filter { it != ctx.packageName && it !in PaymentApps.packages }
            .map { it to (try { pm.getApplicationLabel(pm.getApplicationInfo(it, 0)).toString() } catch (_: Throwable) { it }) }
            .sortedBy { it.second.lowercase() }
    }
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        AbScaffold(title = stringResource(R.string.pp_pick_title), onBack = onDismiss) {
            LazyColumn(Modifier.fillMaxSize()) {
                item {
                    Text(stringResource(R.string.pp_pick_sub), style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = Dimens.xs, vertical = Dimens.sm))
                }
                items(apps, key = { it.first }) { (pkg, label) ->
                    val on = pkg in chosen
                    fun flip() { chosen = if (on) chosen - pkg else chosen + pkg; PaymentApps.setAdded(ctx, chosen) }
                    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable { flip() }.padding(horizontal = Dimens.xs),
                        verticalAlignment = Alignment.CenterVertically) {
                        AppIcon(pkg)
                        Spacer(Modifier.width(Dimens.md))
                        Text(label, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f), maxLines = 1)
                        Checkbox(checked = on, onCheckedChange = { flip() })
                    }
                }
            }
        }
    }
}
