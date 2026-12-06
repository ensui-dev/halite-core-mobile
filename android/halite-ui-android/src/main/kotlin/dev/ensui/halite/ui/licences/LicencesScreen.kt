package dev.ensui.halite.ui.licences

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

/**
 * Settings → About → Licences (vault.md): a plain list grouped by kind, each row
 * "name · licence"; tapping a row opens its texts. Content only: the app puts it in its own
 * Scaffold, with its own top bar ("Licences") and Back.
 */
@Composable
fun LicencesList(
    notices: Notices,
    onOpen: (NoticeGroup) -> Unit,
    modifier: Modifier = Modifier,
    contentPadding: PaddingValues = PaddingValues(),
) {
    LazyColumn(modifier, contentPadding = contentPadding) {
        if (notices.sections.isEmpty()) {
            item { Text("No open-source notices in this build.", Modifier.padding(16.dp)) }
        }
        for (section in notices.sections) {
            item(key = "h:${section.kind}") {
                Text(
                    section.title,
                    style = MaterialTheme.typography.titleSmall,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 24.dp, bottom = 8.dp).semantics { heading() },
                )
            }
            items(section.groups, key = { "g:${section.kind}:${it.name}" }) { g ->
                ListItem(
                    headlineContent = { Text("${g.name} · ${g.licence}") },
                    modifier = Modifier.clickable(role = Role.Button, onClickLabel = "Open licence text") { onOpen(g) },
                )
            }
        }
    }
}

/**
 * One row's texts: which packages it covers (with versions), where they come from, notes on
 * how the texts were found, then each licence text. Texts are split into paragraphs so long
 * ones (LGPL, MPL) scroll smoothly and a screen reader moves through them a paragraph at a time.
 * The app's top bar shows [NoticeGroup.name].
 */
@Composable
fun LicenceText(
    group: NoticeGroup,
    notices: Notices,
    modifier: Modifier = Modifier,
    contentPadding: PaddingValues = PaddingValues(),
) {
    val texts = notices.textsOf(group)
    LazyColumn(modifier, contentPadding = contentPadding) {
        item {
            Text(group.licence, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
        }
        items(group.packages) { p ->
            val licence = if (p.licence == group.licence) "" else " · ${p.licence}"
            Text("${p.name} ${p.version}$licence", style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(horizontal = 16.dp, vertical = 2.dp))
        }
        group.url?.let { url ->
            item { SelectionContainer { Text(url, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) } }
        }
        items(group.notes) { n ->
            Text(n, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
        }
        texts.forEachIndexed { t, body ->
            item(key = "d:$t") { HorizontalDivider(Modifier.padding(vertical = 12.dp)) }
            items(paragraphs(body)) { para ->
                SelectionContainer {
                    Text(para, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
                }
            }
        }
    }
}

/** Paragraphs: split at blank lines, each paragraph's line breaks kept (licences use them for lists and headings). */
internal fun paragraphs(body: String): List<String> =
    body.split(Regex("\n\\s*\n")).map { it.trimEnd() }.filter { it.isNotBlank() }
