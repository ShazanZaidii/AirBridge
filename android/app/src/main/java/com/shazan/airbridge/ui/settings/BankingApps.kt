package com.shazan.airbridge.ui.settings

import android.content.Intent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.shazan.airbridge.R
import com.shazan.airbridge.payment.PaymentApps
import com.shazan.airbridge.ui.theme.AbScaffold
import com.shazan.airbridge.ui.theme.Dimens
import com.shazan.airbridge.ui.theme.RowDivider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** #37: pick more banking apps for payment pause, from the apps on the phone that have an icon in the app drawer. */
@Composable
internal fun BankingAppsDialog(onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    val keyboard = LocalSoftwareKeyboardController.current
    var chosen by remember { mutableStateOf(PaymentApps.added(ctx)) }
    var query by rememberSaveable { mutableStateOf("") }
    // The page opens at once; the list of apps comes from the background and is kept for next time.
    // "Loading apps" only shows if loading takes long enough to be seen (no fast blink).
    var apps by remember { mutableStateOf(BankingAppList.cached) }
    var slow by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        if (apps != null) return@LaunchedEffect
        val wait = launch { delay(250); slow = true }
        apps = BankingAppList.load(ctx)
        wait.cancel()
    }
    val filtered = remember(apps, query) {
        val list = apps ?: return@remember null
        val q = query.trim().lowercase()
        if (q.isEmpty()) list else list.filter { (pkg, label) -> label.lowercase().contains(q) || pkg.lowercase().contains(q) }
    }
    val selected = remember(filtered, chosen) { filtered?.filter { it.first in chosen }.orEmpty() }

    fun toggle(pkg: String) {
        chosen = if (pkg in chosen) chosen - pkg else chosen + pkg
        PaymentApps.setAdded(ctx, chosen)
    }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        AbScaffold(title = stringResource(R.string.pp_pick_title), onBack = onDismiss) {
            OutlinedTextField(
                value = query,
                onValueChange = { query = it },
                modifier = Modifier.fillMaxWidth().padding(vertical = Dimens.sm),
                singleLine = true,
                shape = RoundedCornerShape(28.dp),
                placeholder = { Text(stringResource(R.string.pp_pick_search)) },
                leadingIcon = { Icon(Icons.Outlined.Search, contentDescription = null) },
                trailingIcon = {
                    if (query.isNotEmpty()) IconButton(onClick = { query = "" }) {
                        Icon(Icons.Outlined.Close, contentDescription = stringResource(R.string.cancel))
                    }
                },
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { keyboard?.hide() }),
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.5f),
                    unfocusedBorderColor = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.18f),
                    cursorColor = MaterialTheme.colorScheme.onSurface,
                ),
            )
            val list = filtered
            if (list == null) {
                if (slow) {
                    Row(Modifier.fillMaxWidth().padding(horizontal = Dimens.xs, vertical = Dimens.lg), verticalAlignment = Alignment.CenterVertically) {
                        CircularProgressIndicator(Modifier.padding(end = Dimens.md).size(20.dp), strokeWidth = 2.dp)
                        Text(stringResource(R.string.loading_apps), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            } else if (list.isEmpty() && query.isNotBlank()) {
                Box(Modifier.fillMaxSize().padding(Dimens.xl), contentAlignment = Alignment.TopCenter) {
                    Text(
                        stringResource(R.string.pp_pick_none, query.trim()),
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.padding(top = Dimens.lg),
                    )
                }
            } else {
                LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = Dimens.lg)) {
                    if (query.isBlank()) {
                        item(key = "sub") {
                            Text(
                                stringResource(R.string.pp_pick_sub),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(horizontal = Dimens.xs, vertical = Dimens.sm),
                            )
                        }
                    }
                    if (query.isBlank() && selected.isNotEmpty()) {
                        item(key = "hdr_on") {
                            Row(
                                Modifier.fillMaxWidth().padding(start = Dimens.xs, top = Dimens.sm),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Text(
                                    stringResource(R.string.pp_pick_on),
                                    style = MaterialTheme.typography.labelMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                TextButton(
                                    onClick = { chosen = emptySet(); PaymentApps.setAdded(ctx, emptySet()) },
                                    modifier = Modifier.height(Dimens.touch),
                                ) {
                                    Text(stringResource(R.string.pp_pick_deselect_all))
                                }
                            }
                        }
                        items(selected, key = { "on:${it.first}" }) { (pkg, label) ->
                            BankingAppRow(pkg, label, checked = true) { toggle(pkg) }
                        }
                        item(key = "div_on") {
                            RowDivider()
                        }
                        item(key = "hdr_all") {
                            Text(
                                stringResource(R.string.pp_pick_all),
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(start = Dimens.xs, top = Dimens.md, bottom = Dimens.xs),
                            )
                        }
                    }
                    items(list, key = { "all:${it.first}" }) { (pkg, label) ->
                        BankingAppRow(pkg, label, checked = pkg in chosen) { toggle(pkg) }
                    }
                }
            }
        }
    }
}

@Composable
private fun BankingAppRow(pkg: String, label: String, checked: Boolean, onToggle: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable { onToggle() }.padding(horizontal = Dimens.xs),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AppIcon(pkg)
        Spacer(Modifier.width(Dimens.md))
        Text(label, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        Checkbox(checked = checked, onCheckedChange = { onToggle() })
    }
}

/**
 * The apps for [BankingAppsDialog], read off the main thread and kept: Settings warms it, so the page usually opens full.
 * A second caller while a load is already running joins that load instead of scanning PackageManager twice.
 */
internal object BankingAppList {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lock = Any()
    @Volatile var cached: List<Pair<String, String>>? = null
        private set
    private var inFlight: Deferred<List<Pair<String, String>>>? = null

    /** [fresh]: read again even if kept (apps installed since); Settings does that in the background. */
    suspend fun load(ctx: android.content.Context, fresh: Boolean = false): List<Pair<String, String>> {
        if (!fresh) cached?.let { return it }
        val app = ctx.applicationContext
        val job = synchronized(lock) {
            if (!fresh) cached?.let { return it }
            inFlight?.takeIf { it.isActive } ?: scope.async { scan(app) }.also { d ->
                inFlight = d
                d.invokeOnCompletion { synchronized(lock) { if (inFlight === d) inFlight = null } }
            }
        }
        return job.await().also { cached = it }
    }

    private fun scan(ctx: android.content.Context): List<Pair<String, String>> {
        val pm = ctx.packageManager
        val byPkg = LinkedHashMap<String, String>()
        for (ri in pm.queryIntentActivities(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0)) {
            val pkg = ri.activityInfo.packageName
            if (pkg == ctx.packageName || pkg in PaymentApps.packages || pkg in byPkg) continue
            val label = try {
                ri.activityInfo.applicationInfo.loadLabel(pm).toString().ifBlank { ri.loadLabel(pm).toString() }
            } catch (_: Throwable) { pkg }
            byPkg[pkg] = label
        }
        return byPkg.entries.map { it.key to it.value }.sortedBy { it.second.lowercase() }
    }
}
