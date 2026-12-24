package com.shazan.airbridge.ui.settings

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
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
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.shazan.airbridge.R
import com.shazan.airbridge.app.AppLanguage
import com.shazan.airbridge.app.LanguageSearch
import com.shazan.airbridge.ui.theme.AbScaffold
import com.shazan.airbridge.ui.theme.Dimens
import com.shazan.airbridge.ui.theme.LocalBarRoom
import com.shazan.airbridge.ui.theme.RowDivider

/**
 * Settings › Language, as a page of its own, like Android's app-language screen. Search goes by any name a language has, in
 * English, in its own script or in any of the app's languages (Chinese, 中文, zhongwen, Chinesisch); see [LanguageSearch].
 */
@Composable
internal fun LanguagePickerScreen(current: String, onBack: () -> Unit, onPick: (String) -> Unit) {
    BackHandler(onBack = onBack)
    val ctx = LocalContext.current
    var query by rememberSaveable { mutableStateOf("") }
    val systemLabel = stringResource(R.string.language_system)
    val tags = remember { AppLanguage.choices.map { it.first } }
    val shownTags = remember(query) { LanguageSearch.filter(ctx, tags, query, systemLabel) }
    // The line under each name is in the language the app is shown in now.
    val locale = LocalConfiguration.current.locales[0]
    val ui = remember(locale) { uiCode(locale) }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    // With a TV remote (#52) the language that is set now has the focus, so OK and the arrows work at once; search is one
    // press up and brings its keyboard only when pressed. On a phone the search field is ready to type in.
    val tv = remember { com.shazan.airbridge.app.Tv.isTv(ctx) }
    val list = androidx.compose.foundation.lazy.rememberLazyListState()
    val currentRow = remember { FocusRequester() }
    val focusManager = androidx.compose.ui.platform.LocalFocusManager.current
    // TV: the field only takes typing (and brings the keyboard) after OK is pressed on it.
    var typing by remember { mutableStateOf(false) }
    LaunchedEffect(typing) { if (typing) keyboard?.show() }
    LaunchedEffect(Unit) {
        if (!tv) { focus.requestFocus(); return@LaunchedEffect }
        val at = shownTags.indexOf(current).coerceAtLeast(0)
        list.scrollToItem(at)
        androidx.compose.runtime.withFrameNanos { }
        runCatching { currentRow.requestFocus() }
    }

    AbScaffold(title = stringResource(R.string.language), onBack = onBack) {
        OutlinedTextField(
            value = query,
            onValueChange = { query = it },
            modifier = Modifier.fillMaxWidth().padding(horizontal = Dimens.md, vertical = Dimens.sm).focusRequester(focus)
                .then(if (!tv) Modifier else Modifier
                    .onFocusChanged { if (!it.isFocused) typing = false }
                    // With a remote the arrows leave the field instead of moving its cursor, and OK starts typing.
                    .onPreviewKeyEvent { e ->
                        if (e.type != androidx.compose.ui.input.key.KeyEventType.KeyDown) false
                        else when (e.key) {
                            androidx.compose.ui.input.key.Key.DirectionDown -> focusManager.moveFocus(androidx.compose.ui.focus.FocusDirection.Down)
                            androidx.compose.ui.input.key.Key.DirectionUp -> focusManager.moveFocus(androidx.compose.ui.focus.FocusDirection.Up)
                            androidx.compose.ui.input.key.Key.DirectionCenter, androidx.compose.ui.input.key.Key.Enter -> if (typing) false else { typing = true; true }
                            else -> false
                        }
                    }),
            readOnly = tv && !typing,
            singleLine = true,
            shape = RoundedCornerShape(28.dp),
            placeholder = { Text(stringResource(R.string.language_search)) },
            leadingIcon = { Icon(Icons.Outlined.Search, contentDescription = null) },
            trailingIcon = {
                if (query.isNotEmpty()) IconButton(onClick = { query = ""; focus.requestFocus() }) {
                    Icon(Icons.Outlined.Close, contentDescription = stringResource(R.string.cancel))
                }
            },
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search, showKeyboardOnFocus = !tv),
            // The keyboard's search key takes the language when the search leaves only one.
            keyboardActions = KeyboardActions(onSearch = {
                if (shownTags.size == 1) onPick(shownTags[0]) else keyboard?.hide()
            }),
            colors = OutlinedTextFieldDefaults.colors(
                focusedBorderColor = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.5f),
                unfocusedBorderColor = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.18f),
                cursorColor = MaterialTheme.colorScheme.onSurface,
            ),
        )
        if (shownTags.isEmpty()) {
            Box(Modifier.fillMaxSize().padding(Dimens.xl), contentAlignment = Alignment.TopCenter) {
                Text(
                    stringResource(R.string.language_none, query.trim()),
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(top = Dimens.lg),
                )
            }
        } else {
            LazyColumn(Modifier.fillMaxSize(), state = list, contentPadding = PaddingValues(bottom = LocalBarRoom.current + Dimens.md)) {
                items(shownTags, key = { it }) { tag ->
                    val own = if (tag.isEmpty()) systemLabel else AppLanguage.choices.first { it.first == tag }.second
                    // Every language has its second line, also the one whose name is the same in it (#69): the rows stay alike.
                    val inUi = if (tag.isEmpty()) null else LanguageSearch.nameIn(ctx, tag, ui)
                    LanguageRow(own, inUi, tag == current, if (tag == current) Modifier.focusRequester(currentRow) else Modifier) { onPick(tag) }
                    if (tag.isEmpty() && query.isEmpty()) RowDivider()
                }
            }
        }
    }
}

@Composable
private fun LanguageRow(name: String, sub: String?, chosen: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Row(
        modifier.fillMaxWidth().heightIn(min = 64.dp)
            .semantics { selected = chosen }
            .clickable(role = Role.RadioButton, onClick = onClick)
            .padding(horizontal = Dimens.lg, vertical = Dimens.sm),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(name, style = MaterialTheme.typography.bodyLarge, fontWeight = if (chosen) FontWeight.SemiBold else FontWeight.Normal,
                color = MaterialTheme.colorScheme.onSurface)
            if (sub != null) Text(sub, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Spacer(Modifier.width(Dimens.md))
        if (chosen) Icon(Icons.Outlined.Check, contentDescription = null, modifier = Modifier.size(Dimens.iconMd), tint = MaterialTheme.colorScheme.onSurface)
        else Spacer(Modifier.size(Dimens.iconMd))
    }
}

/** The app's language now, as languages.json names it: "zh" becomes zh-Hans or zh-Hant by its script or region. */
private fun uiCode(l: java.util.Locale): String = when {
    l.language != "zh" -> l.language
    l.script == "Hant" || l.country in setOf("TW", "HK", "MO") -> "zh-Hant"
    else -> "zh-Hans"
}
