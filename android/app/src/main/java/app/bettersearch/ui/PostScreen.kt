package app.bettersearch.ui

import android.content.Intent
import android.graphics.ImageDecoder
import android.graphics.drawable.AnimatedImageDrawable
import android.media.MediaDataSource
import android.media.MediaPlayer
import android.net.Uri
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.widget.ImageView
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.DownloadDone
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.AssistChip
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import app.bettersearch.AppState
import app.bettersearch.Images
import app.bettersearch.Post
import app.bettersearch.Screen
import app.bettersearch.Native
import java.nio.ByteBuffer
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.thread
import kotlin.concurrent.withLock
import kotlinx.coroutines.CompletableDeferred

/** Category order in the tag list, as e621 shows them. */
private val ORDER = listOf("artist", "copyright", "character", "species", "general", "meta", "lore", "invalid")

@Composable
fun PostScreen(s: AppState, start: Int) {
    if (s.posts.isEmpty()) {
        s.screen = Screen.Search
        return
    }
    val pager = rememberPagerState(initialPage = start.coerceIn(0, s.posts.size - 1)) { s.posts.size }
    var zoomed by remember { mutableStateOf(false) }
    val snack = remember { SnackbarHostState() }
    LaunchedEffect(s.message) { s.message?.let { snack.showSnackbar(it); s.message = null } }
    LaunchedEffect(pager.currentPage) {
        zoomed = false
        // Going back lands the grid on the post that was open, not where it started.
        s.viewing = pager.currentPage
        if (pager.currentPage >= s.posts.size - 5) s.loadMore()
    }
    // The page pads itself for the system bars.
    Scaffold(snackbarHost = { SnackbarHost(snack) }, contentWindowInsets = WindowInsets(0)) { pad ->
        HorizontalPager(pager, Modifier.padding(pad).fillMaxSize(), userScrollEnabled = !zoomed, key = { s.posts.getOrNull(it)?.key ?: it }) { i ->
            val p = s.posts.getOrNull(i) ?: return@HorizontalPager
            PostPage(s, p, active = i == pager.currentPage, onZoom = { zoomed = it })
        }
    }
}

@OptIn(ExperimentalLayoutApi::class, ExperimentalFoundationApi::class)
@Composable
private fun PostPage(s: AppState, p: Post, active: Boolean, onZoom: (Boolean) -> Unit) {
    val ctx = LocalContext.current
    LaunchedEffect(active, p.key) { if (active) s.categorize(p) }
    Column(Modifier.fillMaxSize().systemBarsPadding()) {
        // Stays put while the page scrolls, so Back is always there.
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = { s.screen = Screen.Search }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
            Text("${s.sites.find { it.id == p.site }?.name ?: p.site} #${p.id}", style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
            IconButton(onClick = { s.toggleFavorite(p) }) {
                if (p.key in s.favorites) Icon(Icons.Default.Favorite, "Unfavorite", tint = Color(0xFFFF6B8A))
                else Icon(Icons.Default.FavoriteBorder, "Favorite")
            }
            // Both ways to save: a plain file in Downloads, or sealed in the vault for when the site is down.
            Box {
                var saving by remember { mutableStateOf(false) }
                val kept = p.key in s.vaulted
                IconButton(onClick = { saving = true }) {
                    when {
                        p.key in s.keeping -> CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                        kept -> Icon(Icons.Default.DownloadDone, "Saved in the vault", tint = Color(0xFF6EBEFF))
                        else -> Icon(Icons.Default.Download, "Save")
                    }
                }
                DropdownMenu(saving, { saving = false }) {
                    DropdownMenuItem(
                        text = { Column { Text(if (kept) "Remove from vault" else "Save in vault"); Text(if (kept) "Deletes the copy kept here" else "Encrypted, here when the site is down", style = MaterialTheme.typography.bodySmall) } },
                        leadingIcon = { Icon(Icons.Default.Lock, null) },
                        onClick = { saving = false; s.toggleVault(p) },
                    )
                    DropdownMenuItem(
                        text = { Column { Text("Save to Downloads"); Text("A plain file other apps can open", style = MaterialTheme.typography.bodySmall) } },
                        leadingIcon = { Icon(Icons.Default.Download, null) },
                        onClick = { saving = false; s.download(p) },
                    )
                }
            }
            IconButton(onClick = { s.share(p) { ctx.startActivity(it) } }) { Icon(Icons.Default.Share, "Share") }
            IconButton(onClick = {
                if (p.page_url.startsWith("https://")) ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(p.page_url)))
            }) { Icon(Icons.AutoMirrored.Filled.OpenInNew, "Open the site's page") }
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
        Box(
            Modifier.fillMaxWidth().heightIn(min = 240.dp).background(Color.Black)
                .then(if (p.width > 0 && p.height > 0) Modifier.aspectRatio((p.width.toFloat() / p.height).coerceIn(0.4f, 3f)) else Modifier.height(400.dp)),
            contentAlignment = Alignment.Center,
        ) {
            when {
                !active -> Thumbnail(p)
                p.isVideo -> Video(p)
                p.ext == "gif" -> Animated(p)
                else -> Still(p, onZoom)
            }
        }
        Column(Modifier.padding(12.dp)) {
            Text(
                "${p.rating.label} · score ${p.score} · ♥ ${p.fav_count} · ${p.width}×${p.height} ${p.ext}",
                style = MaterialTheme.typography.bodySmall,
            )
            Spacer(Modifier.height(8.dp))
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                AssistChip(onClick = { s.similar(p, versions = false) }, label = { Text("Find similar") })
                if (p.site == "e621" || p.site == "e926") AssistChip(onClick = { s.similar(p, versions = true) }, label = { Text("Other versions") })
            }
            Spacer(Modifier.height(8.dp))
            Text("Tap an artist to see their posts. Tap another tag to add it to the search, hold to leave it out.", style = MaterialTheme.typography.labelSmall)
            val words = s.query.split(' ').toSet()
            val byCat = if (p.categories.isNotEmpty()) p.categories else mapOf("general" to p.tags)
            for (cat in byCat.keys.sortedBy { ORDER.indexOf(it).let { i -> if (i < 0) 99 else i } }) {
                val tags = byCat[cat].orEmpty()
                if (tags.isEmpty()) continue
                Text(cat, style = MaterialTheme.typography.labelMedium, modifier = Modifier.padding(top = 8.dp, bottom = 2.dp))
                FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    for (t in tags) {
                        val mark = when { t in words -> "✓ "; "-$t" in words -> "⊘ "; else -> "" }
                        Text(
                            mark + t,
                            color = categoryColor(cat),
                            fontSize = 13.sp,
                            modifier = Modifier.clip(RoundedCornerShape(4.dp)).background(MaterialTheme.colorScheme.surfaceVariant)
                                .combinedClickable(
                                    // An artist's name is a search of its own; other tags narrow this one.
                                    onClick = { if (cat == "artist") s.search(t) else s.toggleTag(t) },
                                    onLongClick = { s.toggleTag(t, exclude = true) },
                                )
                                .padding(horizontal = 6.dp, vertical = 3.dp),
                        )
                    }
                }
            }
            if (p.sources.isNotEmpty()) {
                Text("sources", style = MaterialTheme.typography.labelMedium, modifier = Modifier.padding(top = 8.dp))
                for (src in p.sources) Text(src, fontFamily = FontFamily.Monospace, fontSize = 11.sp)
            }
            Spacer(Modifier.height(24.dp))
        }
        }
    }
}

@Composable
private fun Thumbnail(p: Post) {
    val url = p.preview_url ?: p.sample_url ?: return
    val bmp by produceState(Images.cached(url), url) { if (value == null) value = Images.load(p.site, url, 360) }
    bmp?.let { Image(it.asImageBitmap(), null, contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize()) }
}

/** A picture: double-tap zooms in, then drag to look around; double-tap again to fit. */
@Composable
private fun Still(p: Post, onZoom: (Boolean) -> Unit) {
    val url = p.viewUrl ?: p.preview_url ?: return Text("The site sent no file for this post.")
    val big by produceState(Images.cached(url), url) { if (value == null) value = Images.load(p.site, url, 2560) }
    var scale by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    val shown = big
    if (shown == null) {
        Thumbnail(p)
        CircularProgressIndicator()
        return
    }
    Image(
        shown.asImageBitmap(), null, contentScale = ContentScale.Fit,
        modifier = Modifier.fillMaxSize()
            .pointerInput(Unit) {
                detectTapGestures(onDoubleTap = {
                    scale = if (scale > 1f) 1f else 2.5f
                    offset = Offset.Zero
                    onZoom(scale > 1f)
                })
            }
            .pointerInput(scale) {
                if (scale > 1f) detectDragGestures { change, drag -> change.consume(); offset += drag }
            }
            .graphicsLayer(scaleX = scale, scaleY = scale, translationX = offset.x, translationY = offset.y),
    )
}

/** A GIF, all its frames, decoded by Android from memory. */
@Composable
private fun Animated(p: Post) {
    val url = p.file_url ?: p.sample_url ?: return Text("The site sent no file for this post.")
    val drawable by produceState<android.graphics.drawable.Drawable?>(null, url) {
        value = try {
            val bytes = Images.bytes(p.site, url)
            ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(bytes)))
        } catch (e: Exception) { null }
    }
    val d = drawable
    if (d == null) {
        Thumbnail(p)
        CircularProgressIndicator()
        return
    }
    AndroidView(
        factory = { ImageView(it).apply { scaleType = ImageView.ScaleType.FIT_CENTER } },
        update = { it.setImageDrawable(d); (d as? AnimatedImageDrawable)?.start() },
        modifier = Modifier.fillMaxSize(),
    )
}

/**
 * A video as it downloads, held in memory and never written anywhere. The player reads
 * what has arrived and waits for the rest, so playing starts before the file is all here.
 */
private class StreamSource(site: String, url: String) : MediaDataSource() {
    private val lock = ReentrantLock()
    private val more = lock.newCondition()
    private var data = ByteArray(1 shl 20)
    private var length = 0
    private var finished = false
    private var gone = false
    /** Completes when the download ends: null if it all arrived, else what stopped it. */
    val ended = CompletableDeferred<Throwable?>()
    val done get() = lock.withLock { finished }

    init {
        thread(isDaemon = true, name = "video") {
            var id = 0L
            val failure = try {
                id = Native.streamOpen(site, url)
                val piece = ByteArray(128 * 1024)
                while (true) {
                    val n = Native.streamRead(id, piece)
                    if (n < 0) break
                    lock.withLock {
                        if (gone) return@thread
                        if (length + n > data.size) data = data.copyOf(maxOf(data.size * 2, length + n))
                        System.arraycopy(piece, 0, data, length, n)
                        length += n
                        more.signalAll()
                    }
                }
                null
            } catch (e: Throwable) {
                e
            } finally {
                if (id != 0L) runCatching { Native.streamClose(id) }
            }
            lock.withLock { finished = true; more.signalAll() }
            ended.complete(failure)
        }
    }

    /** Unknown until it's all here. */
    override fun getSize(): Long = lock.withLock { if (finished) length.toLong() else -1L }

    override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int = lock.withLock {
        while (position >= length && !finished && !gone) more.await()
        if (gone || position >= length) return -1
        val n = minOf(size.toLong(), length - position).toInt()
        System.arraycopy(data, position.toInt(), buffer, offset, n)
        n
    }

    /** The player closes its source when released; the bytes stay for the next player. */
    override fun close() {}

    fun dispose() = lock.withLock { gone = true; data = ByteArray(0); length = 0; more.signalAll() }
}

@Composable
private fun Video(p: Post) {
    val url = p.file_url ?: p.sample_url ?: return Text("The site sent no file for this post.")
    val source = remember(url) { StreamSource(p.site, url) }
    DisposableEffect(source) { onDispose { source.dispose() } }
    // Bumped to start again with a new player once the whole file is here.
    var attempt by remember(url) { mutableIntStateOf(0) }
    var showing by remember(url) { mutableStateOf(false) }
    var waitForAll by remember(url) { mutableStateOf(false) }
    var failure by remember(url) { mutableStateOf<String?>(null) }
    LaunchedEffect(source) {
        source.ended.await()?.let { failure = "Couldn't load the video: ${it.message}" }
    }
    // Some files keep their index at the end and can't start early: those wait for all of it.
    LaunchedEffect(waitForAll) {
        if (waitForAll && source.ended.await() == null) { waitForAll = false; attempt++ }
    }
    if (failure == null && !waitForAll) key(attempt) {
        VideoPlayer(
            source,
            onShowing = { showing = true },
            onError = {
                showing = false
                if (source.done) failure = "This phone can't play this video. The arrow at the top opens the site's page."
                else waitForAll = true
            },
        )
    }
    if (!showing && failure == null) {
        Thumbnail(p)
        CircularProgressIndicator()
    }
    failure?.let { Text(it, color = MaterialTheme.colorScheme.error, modifier = Modifier.padding(16.dp)) }
}

@Composable
private fun VideoPlayer(source: StreamSource, onShowing: () -> Unit, onError: () -> Unit) {
    val player = remember {
        MediaPlayer().apply {
            setDataSource(source)
            isLooping = true
            setOnPreparedListener { it.start() }
            setOnInfoListener { _, what, _ -> if (what == MediaPlayer.MEDIA_INFO_VIDEO_RENDERING_START) onShowing(); false }
            setOnErrorListener { _, _, _ -> onError(); true }
        }
    }
    DisposableEffect(player) { onDispose { player.release() } }
    AndroidView(
        factory = { ctx ->
            SurfaceView(ctx).apply {
                holder.addCallback(object : SurfaceHolder.Callback {
                    override fun surfaceCreated(h: SurfaceHolder) {
                        player.setDisplay(h)
                        runCatching { player.prepareAsync() }
                    }
                    override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, ht: Int) {}
                    override fun surfaceDestroyed(h: SurfaceHolder) = runCatching { player.setDisplay(null) }.let {}
                })
                setOnClickListener { runCatching { if (player.isPlaying) player.pause() else player.start() } }
            }
        },
        modifier = Modifier.fillMaxSize(),
    )
}
