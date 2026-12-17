package app.bettersearch.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Bookmark
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.DownloadDone
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.outlined.BookmarkBorder
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.flow.first
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.foundation.Image
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.bettersearch.AppState
import app.bettersearch.Images
import app.bettersearch.Post
import app.bettersearch.Rating
import app.bettersearch.Screen

@Composable
fun SearchScreen(s: AppState) {
    val snack = remember { SnackbarHostState() }
    LaunchedEffect(s.message) {
        s.message?.let { snack.showSnackbar(it); s.message = null }
    }
    Scaffold(snackbarHost = { SnackbarHost(snack) }, topBar = { TopBar(s) }) { pad ->
        Box(Modifier.padding(pad).fillMaxSize()) {
            Results(s)
            if (s.suggestions.isNotEmpty()) Suggestions(s)
        }
    }
}

@Composable
private fun TopBar(s: AppState) {
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    val go = { focus.clearFocus(); keyboard?.hide(); s.search() }
    var sitesOpen by remember { mutableStateOf(false) }
    var savedOpen by remember { mutableStateOf(false) }
    var naming by remember { mutableStateOf(false) }
    Surface(color = MaterialTheme.colorScheme.surface) {
        Column(Modifier.fillMaxWidth().statusBarsPadding().padding(start = 8.dp, end = 8.dp, top = 4.dp, bottom = 4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(
                    value = s.query,
                    onValueChange = { s.typed(it) },
                    placeholder = { Text("fox (smile | grin) -sketch") },
                    singleLine = true,
                    textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace, fontSize = 15.sp),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search, autoCorrectEnabled = false),
                    keyboardActions = KeyboardActions(onSearch = { go() }),
                    trailingIcon = {
                        if (s.query.isNotEmpty()) IconButton(onClick = { s.typed("") }) { Icon(Icons.Default.Close, "Clear") }
                    },
                    modifier = Modifier.weight(1f),
                )
                IconButton(onClick = { go() }) { Icon(Icons.Default.Search, "Search") }
                IconButton(onClick = { s.screen = Screen.Settings }) { Icon(Icons.Default.Settings, "Settings") }
            }
            Row(
                Modifier.horizontalScroll(rememberScrollState()),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Box {
                    val names = s.chosenSites.mapNotNull { id -> s.sites.find { it.id == id }?.name }
                    AssistChip(onClick = { sitesOpen = true }, label = {
                        Text(if (names.isEmpty()) "Pick sites" else names.joinToString(", "), maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 180.dp))
                    })
                    DropdownMenu(sitesOpen, { sitesOpen = false }) {
                        for (site in s.sites) {
                            DropdownMenuItem(
                                text = { Text(site.name + (site.only?.let { o -> " (" + o.joinToString { it.label } + " only)" } ?: "")) },
                                leadingIcon = { Checkbox(site.id in s.chosenSites, null) },
                                onClick = { s.toggleSite(site.id) },
                            )
                        }
                    }
                }
                for (r in Rating.entries) {
                    FilterChip(selected = r in s.ratings, onClick = { s.toggleRating(r) }, label = { Text(r.label) })
                }
                AssistChip(onClick = { s.search("favorited:yes") }, label = { Text("Favorites") }, leadingIcon = { Icon(Icons.Default.Favorite, null, Modifier.size(16.dp)) })
                // What's kept with its files: works with no network and when a site is down.
                AssistChip(onClick = { s.searchVault() }, label = { Text("Vault") }, leadingIcon = { Icon(Icons.Default.Lock, null, Modifier.size(16.dp)) })
                Box {
                    AssistChip(onClick = { savedOpen = true }, label = { Text("Saved") }, leadingIcon = { Icon(Icons.Default.Bookmark, null, Modifier.size(16.dp)) })
                    DropdownMenu(savedOpen, { savedOpen = false }) {
                        DropdownMenuItem(
                            text = { Text("Save this search…") },
                            leadingIcon = { Icon(Icons.Outlined.BookmarkBorder, null) },
                            enabled = s.query.isNotBlank(),
                            onClick = { savedOpen = false; naming = true },
                        )
                        if (s.saved.isNotEmpty()) HorizontalDivider()
                        for (sv in s.saved) {
                            DropdownMenuItem(
                                text = { Column { Text(sv.name); Text(sv.query, style = MaterialTheme.typography.bodySmall, maxLines = 1) } },
                                trailingIcon = { IconButton(onClick = { s.deleteSaved(sv) }) { Icon(Icons.Default.Close, "Delete") } },
                                onClick = { savedOpen = false; s.runSaved(sv) },
                            )
                        }
                        if (s.history.isNotEmpty()) {
                            HorizontalDivider()
                            Text("Recent", style = MaterialTheme.typography.labelMedium, modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp))
                            for (h in s.history.take(15)) {
                                DropdownMenuItem(text = { Text(h, maxLines = 1, overflow = TextOverflow.Ellipsis) }, onClick = { savedOpen = false; s.search(h) })
                            }
                        }
                    }
                }
            }
        }
    }
    if (naming) {
        var name by remember { mutableStateOf(s.query.take(40)) }
        AlertDialog(
            onDismissRequest = { naming = false },
            title = { Text("Save this search") },
            text = { OutlinedTextField(name, { name = it }, label = { Text("Name") }, singleLine = true) },
            confirmButton = { TextButton(enabled = name.isNotBlank(), onClick = { naming = false; s.saveSearch(name.trim()) }) { Text("Save") } },
            dismissButton = { TextButton(onClick = { naming = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun Suggestions(s: AppState) {
    Surface(tonalElevation = 6.dp, shadowElevation = 6.dp, modifier = Modifier.fillMaxWidth().heightIn(max = 320.dp)) {
        LazyColumn {
            items(s.suggestions) { t ->
                Row(Modifier.fillMaxWidth().clickable { s.pickSuggestion(t) }.padding(horizontal = 16.dp, vertical = 10.dp)) {
                    Text(t.name, Modifier.weight(1f), color = categoryColor(t.category))
                    t.alias?.let { Text("← $it  ", style = MaterialTheme.typography.bodySmall) }
                    Text(t.count.toString(), style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }
}

fun categoryColor(c: String): Color = when (c) {
    "artist" -> Color(0xFFF2AC08)
    "copyright" -> Color(0xFFDD00DD)
    "character" -> Color(0xFF00AA00)
    "species" -> Color(0xFFED5D1F)
    "meta" -> Color(0xFFAAAAAA)
    "lore", "invalid" -> Color(0xFF888888)
    else -> Color(0xFFB4C7D9)
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Results(s: AppState) {
    val grid = s.grid
    var showPlan by remember { mutableStateOf(false) }
    val nearEnd by remember { derivedStateOf { (grid.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) >= s.posts.size - 18 } }
    LaunchedEffect(nearEnd, s.loading, s.done, s.posts.size) {
        if (nearEnd && !s.loading && !s.done && s.posts.isNotEmpty()) s.loadMore()
    }
    // Back from a post: where the grid was, or at the post swiped to if that's now off screen.
    LaunchedEffect(Unit) {
        val i = s.viewing ?: return@LaunchedEffect
        s.viewing = null
        val key = s.posts.getOrNull(i)?.key ?: return@LaunchedEffect
        // Not before the grid has laid itself out where it was.
        val visible = snapshotFlow { grid.layoutInfo.visibleItemsInfo }.first { it.isNotEmpty() }
        if (visible.none { it.key == key }) {
            grid.scrollToItem(i + if (s.queries.isNotEmpty() || s.notes.isNotEmpty()) 1 else 0)
        }
    }

    LazyVerticalGrid(GridCells.Adaptive(110.dp), state = grid, modifier = Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(4.dp)) {
        if (s.queries.isNotEmpty() || s.notes.isNotEmpty()) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                Column(Modifier.fillMaxWidth().padding(4.dp)) {
                    Text(
                        if (showPlan) "How this search runs ▴" else "How this search runs ▾",
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.clickable { showPlan = !showPlan }.padding(vertical = 4.dp),
                    )
                    if (showPlan) {
                        for (q in s.queries) Text(q, fontFamily = FontFamily.Monospace, fontSize = 12.sp)
                        for (n in s.notes) Text(n, style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        }
        itemsIndexed(s.posts, key = { _, p -> p.key }) { i, p ->
            Thumb(p, p.key in s.favorites, p.key in s.vaulted, Modifier.combinedClickable(onClick = { s.screen = Screen.Post(i) }, onLongClick = { s.toggleFavorite(p) }))
        }
        item(span = { GridItemSpan(maxLineSpan) }) {
            Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) {
                when {
                    s.searchError != null -> Text(s.searchError!!, color = MaterialTheme.colorScheme.error)
                    s.loading -> CircularProgressIndicator()
                    s.done && s.posts.isEmpty() && s.query.trim() == "vault:yes" ->
                        Text("Nothing in the vault yet. Open a post, tap the save arrow and pick Save in vault: it's then here without the site.")
                    s.done && s.posts.isEmpty() -> Text("Nothing found." + hiddenNote(s))
                    s.done -> Text("That's all: ${s.posts.size} posts." + hiddenNote(s), style = MaterialTheme.typography.bodySmall)
                    else -> Spacer(Modifier.size(1.dp))
                }
            }
        }
    }
}

private fun hiddenNote(s: AppState) =
    if (s.hidden > 0) " ${s.hidden} more came without a picture (a login shows them, or turn them on in Settings)." else ""

@Composable
private fun Thumb(p: Post, favorite: Boolean, kept: Boolean, modifier: Modifier) {
    val url = p.preview_url ?: p.sample_url
    val bmp by produceState(url?.let { Images.cached(it) }, url) {
        if (value == null && url != null) value = Images.load(p.site, url, 360)
    }
    Box(modifier.padding(2.dp).aspectRatio(1f).clip(RoundedCornerShape(6.dp)).background(MaterialTheme.colorScheme.surfaceVariant)) {
        bmp?.let { Image(it.asImageBitmap(), null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize()) }
            ?: Text(if (url == null) "no image" else "", Modifier.align(Alignment.Center), style = MaterialTheme.typography.bodySmall)
        Row(Modifier.align(Alignment.BottomStart).padding(3.dp), horizontalArrangement = Arrangement.spacedBy(3.dp)) {
            if (p.isAnimated) Badge(if (p.isVideo) p.ext.uppercase() else "GIF", Icons.Default.PlayArrow)
            if (p.rating != Rating.Safe) Badge(p.rating.label.take(1), null)
        }
        Row(Modifier.align(Alignment.TopEnd).padding(3.dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
            if (kept) Icon(Icons.Default.DownloadDone, "In the vault", tint = Color(0xFF6EBEFF), modifier = Modifier.size(16.dp))
            if (favorite) Icon(Icons.Default.Favorite, "Favorite", tint = Color(0xFFFF6B8A), modifier = Modifier.size(16.dp))
        }
    }
}

@Composable
private fun Badge(text: String, icon: androidx.compose.ui.graphics.vector.ImageVector?) {
    Row(
        Modifier.clip(RoundedCornerShape(4.dp)).background(Color(0xAA000000)).padding(horizontal = 4.dp, vertical = 1.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon?.let { Icon(it, null, Modifier.size(12.dp), tint = Color.White); Spacer(Modifier.width(2.dp)) }
        Text(text, color = Color.White, fontSize = 10.sp)
    }
}
