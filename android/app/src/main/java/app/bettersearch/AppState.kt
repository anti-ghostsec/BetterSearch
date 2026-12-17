package app.bettersearch

import android.app.Application
import android.content.ClipData
import android.content.ContentValues
import android.content.Intent
import android.os.Environment
import android.provider.MediaStore
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject

sealed interface Screen {
    data object Lock : Screen
    data object Search : Screen
    data class Post(val index: Int) : Screen
    data object Settings : Screen
    data class SignIn(val url: String) : Screen
}

/** Everything the screens show, and the calls into the core behind them. */
@OptIn(ExperimentalCoroutinesApi::class)
/** `vault:yes` or `favorited:yes` as a word of the search. */
private val KEPT_HERE = Regex("""(^|\s)(vault|favorited):(yes|true|1)(\s|$)""")

class AppState(app: Application) : AndroidViewModel(app) {
    /** Searches run one after another; a newer one waits for the page in progress. */
    private val searchLane = Dispatchers.IO.limitedParallelism(1)
    private val io = Dispatchers.IO

    var screen by mutableStateOf<Screen>(Screen.Lock)
    var vaultExists by mutableStateOf(false)
    var busy by mutableStateOf<String?>(null)
    var lockError by mutableStateOf<String?>(null)
    var message by mutableStateOf<String?>(null)

    var settings by mutableStateOf(Settings())
    var sites by mutableStateOf(listOf<SiteInfo>())
    var chosenSites by mutableStateOf(listOf("e926"))
    var ratings by mutableStateOf(listOf(Rating.Safe))

    var query by mutableStateOf("")
    var suggestions by mutableStateOf(listOf<Suggestion>())
    val posts = mutableStateListOf<Post>()
    var queries by mutableStateOf(listOf<String>())
    var notes by mutableStateOf(listOf<String>())
    var loading by mutableStateOf(false)
    var done by mutableStateOf(true)
    var searchError by mutableStateOf<String?>(null)
    /** Posts the site sent without a picture, left out of the grid. */
    var hidden by mutableStateOf(0)
    var favorites by mutableStateOf(setOf<String>())
    /** Posts kept in the vault with their files: there when the site isn't. */
    var vaulted by mutableStateOf(setOf<String>())
    /** Posts on their way in or out of the vault. */
    var keeping by mutableStateOf(setOf<String>())
    var vaultBytes by mutableStateOf(0L)
    var history by mutableStateOf(listOf<String>())
    var saved by mutableStateOf(listOf<SavedSearch>())
    var cookies by mutableStateOf(listOf<CookieInfo>())

    /** The results grid's place, kept here so it's still there after a post is closed. */
    val grid = LazyGridState()
    /** The post open in the pager; the grid moves to it when the pager closes. */
    var viewing: Int? = null

    /** Results a newer search replaced, newest last: the phone's Back returns to them. */
    private class Earlier(
        val query: String, val ran: String?, val posts: List<Post>, val queries: List<String>, val notes: List<String>,
        val hidden: Int, val done: Boolean, val index: Int, val offset: Int,
    )
    private val trail = ArrayDeque<Earlier>()
    var earlier by mutableStateOf(0)
        private set
    /** The search the posts on screen came from; null when they came from Find similar. */
    private var ran: String? = null
    /** The posts were put back by Back, so the engine has to start over to bring more. */
    private var stale = false

    private var generation = 0L
    private var suggestJob: Job? = null
    private var tries = 0

    init {
        viewModelScope.launch {
            vaultExists = withContext(io) { Native.vaultExists() }
            if (withContext(io) { Native.isOpen() }) opened()
        }
    }

    private fun failMessage(e: Throwable) = e.message ?: e.javaClass.simpleName

    // ---- The vault ------------------------------------------------------------------------

    fun unlock(pin: String, confirm: String? = null) {
        if (busy != null) return
        if (confirm != null && pin != confirm) {
            lockError = "The two don't match."
            return
        }
        viewModelScope.launch {
            // Each wrong PIN waits a little longer, up to half a minute, like the desktop.
            busy = if (vaultExists) "Opening the vault…" else "Making the vault…"
            lockError = null
            try {
                withContext(io) { if (vaultExists) Native.unlock(pin) else Native.create(pin) }
                tries = 0
                vaultExists = true
                opened()
            } catch (e: Exception) {
                lockError = failMessage(e)
                if (lockError == "Wrong PIN.") delay(1000L * (++tries).coerceAtMost(30))
            } finally {
                busy = null
            }
        }
    }

    private suspend fun opened() {
        val s = withContext(io) { Native.settings() }
        settings = json.decodeFromString<Settings>(s)
        sites = json.decodeFromString(withContext(io) { Native.sites() })
        chosenSites = settings.sites.filter { id -> sites.any { it.id == id } }.ifEmpty { listOf("e926") }
        ratings = settings.ratings.ifEmpty { listOf(Rating.Safe) }
        query = settings.last_search
        refreshLists()
        screen = Screen.Search
        search()
    }

    private suspend fun refreshLists() {
        withContext(io) {
            val f = json.decodeFromString<List<String>>(Native.favoriteKeys()).toSet()
            val h = json.decodeFromString<List<String>>(Native.history(50))
            val sv = json.decodeFromString<List<SavedSearch>>(Native.savedSearches())
            val c = json.decodeFromString<List<CookieInfo>>(Native.cookies())
            val v = json.decodeFromString<VaultInfo>(Native.vaultKeys())
            withContext(Dispatchers.Main) {
                favorites = f; history = h; saved = sv; cookies = c
                vaulted = v.keys.toSet(); vaultBytes = v.bytes
            }
        }
    }

    /** Saves and closes the vault; what was on screen is dropped. */
    fun lock() {
        generation++
        posts.clear()
        vaulted = emptySet(); keeping = emptySet()
        trail.clear(); earlier = 0; ran = null; stale = false
        suggestions = emptyList()
        Images.clear()
        MemoryShareProvider.clear()
        screen = Screen.Lock
        viewModelScope.launch(io) {
            try { Native.lock() } catch (e: Exception) { withContext(Dispatchers.Main) { lockError = failMessage(e) } }
        }
    }

    fun saveNow() {
        viewModelScope.launch(io) { try { if (Native.isOpen()) Native.save() } catch (_: Exception) {} }
    }

    fun erase() {
        viewModelScope.launch {
            withContext(io) { Native.erase() }
            vaultExists = false
            lockError = null
            posts.clear()
            Images.clear()
            screen = Screen.Lock
        }
    }

    fun changePin(old: String, new: String, confirm: String, done: (String?) -> Unit) {
        if (new != confirm) return done("The two new PINs don't match.")
        viewModelScope.launch {
            busy = "Sealing with the new PIN…"
            val err = try { withContext(io) { Native.changePin(old, new) }; null } catch (e: Exception) { failMessage(e) }
            busy = null
            done(err)
        }
    }

    // ---- Settings -------------------------------------------------------------------------

    private var settingsJob: Job? = null

    /** Shows the change at once; writes it (and rebuilds the sites) once typing pauses. */
    fun updateSettings(change: (Settings) -> Settings) {
        val next = change(settings)
        settings = next
        settingsJob?.cancel()
        settingsJob = viewModelScope.launch {
            delay(500)
            try {
                withContext(io) { Native.setSettings(json.encodeToString(next)) }
                sites = json.decodeFromString(withContext(io) { Native.sites() })
            } catch (e: Exception) {
                message = failMessage(e)
            }
        }
    }

    private fun rememberChoices() {
        val s = settings.copy(sites = chosenSites, ratings = ratings, last_search = query)
        settings = s
        // Only these three, so logins typed in Settings at the same time aren't overwritten.
        val partial = json.encodeToJsonElement(Settings.serializer(), s).jsonObject
            .filterKeys { it in setOf("sites", "ratings", "last_search") }
        viewModelScope.launch(io) { try { Native.setSettings(JsonObject(partial).toString()) } catch (_: Exception) {} }
    }

    fun toggleSite(id: String) {
        chosenSites = if (id in chosenSites) (chosenSites - id) else (chosenSites + id)
    }

    fun toggleRating(r: Rating) {
        ratings = if (r in ratings) (ratings - r) else (ratings + r).sortedBy { it.ordinal }
    }

    // ---- Searching ------------------------------------------------------------------------

    fun search(text: String = query) {
        if (text != ran) keepForBack()
        query = text
        // An autocomplete answer still on its way would open the list again over the results.
        suggestJob?.cancel()
        suggestions = emptyList()
        val gen = ++generation
        ran = text
        stale = false
        posts.clear()
        viewing = null
        grid.requestScrollToItem(0)
        queries = emptyList(); notes = emptyList(); searchError = null; hidden = 0
        done = false
        loading = true
        if (screen != Screen.Search) screen = Screen.Search
        rememberChoices()
        val sitesJson = sitesFor(text)
        val ratingsJson = json.encodeToString(ratings)
        viewModelScope.launch {
            try {
                val planned = withContext(searchLane) {
                    if (gen != generation) return@withContext null
                    json.decodeFromString<Planned>(Native.start(text, sitesJson, ratingsJson))
                } ?: return@launch
                if (gen != generation) return@launch
                queries = planned.queries
                notes = planned.notes
                history = withContext(io) { json.decodeFromString(Native.history(50)) }
                loadPage(gen)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (gen == generation) { searchError = failMessage(e); loading = false; done = true }
            }
        }
    }

    /** Sets the results on screen aside before a new search replaces them. */
    private fun keepForBack() {
        if (posts.isEmpty()) return
        val header = if (queries.isNotEmpty() || notes.isNotEmpty()) 1 else 0
        val open = viewing.takeIf { screen is Screen.Post }
        trail.addLast(Earlier(
            query = ran ?: query, ran = ran, posts = posts.toList(), queries = queries, notes = notes, hidden = hidden, done = done,
            index = open?.plus(header) ?: grid.firstVisibleItemIndex, offset = if (open != null) 0 else grid.firstVisibleItemScrollOffset,
        ))
        if (trail.size > 10) trail.removeFirst()
        earlier = trail.size
    }

    /** Back to the results the current search replaced, where they were left. */
    fun goBack() {
        val e = trail.removeLastOrNull() ?: return
        earlier = trail.size
        generation++
        suggestJob?.cancel()
        suggestions = emptyList()
        posts.clear()
        posts.addAll(e.posts)
        query = e.query; ran = e.ran
        queries = e.queries; notes = e.notes; hidden = e.hidden
        searchError = null; loading = false
        // Find similar comes as one list; a search carries on from the engine, started again.
        done = e.done || e.ran == null
        stale = !done
        viewing = null
        grid.requestScrollToItem(e.index, e.offset)
        screen = Screen.Search
    }

    /** Everything kept in the vault. The sites aren't asked. */
    fun searchVault() = search("vault:yes")

    /**
     * The sites a search runs on: the ticked ones, or every site when it only looks at what's
     * kept here (favorites, the vault), where which sites are ticked shouldn't hide anything.
     */
    private fun sitesFor(text: String): String =
        json.encodeToString(if (KEPT_HERE.containsMatchIn(text)) sites.map { it.id } else chosenSites)

    fun loadMore() {
        if (loading || done) return
        loading = true
        val gen = generation
        viewModelScope.launch {
            try {
                if (stale) {
                    // The engine moved on to a later search: start this one again. Posts
                    // already here are skipped as they come, so the list grows from its end.
                    val text = ran ?: return@launch
                    val sitesJson = sitesFor(text)
                    val ratingsJson = json.encodeToString(ratings)
                    withContext(searchLane) { if (gen == generation) Native.start(text, sitesJson, ratingsJson) }
                    if (gen != generation) return@launch
                    stale = false
                }
                loadPage(gen)
            } catch (e: CancellationException) { throw e } catch (e: Exception) {
                if (gen == generation) { searchError = failMessage(e); loading = false }
            }
        }
    }

    private suspend fun loadPage(gen: Long) {
        val page = withContext(searchLane) {
            if (gen != generation) null else json.decodeFromString<Page>(Native.next(60))
        } ?: return
        if (gen != generation) return
        add(page)
    }

    private fun add(page: Page) {
        val (shown, blank) = page.posts.partition { it.hasImage || settings.show_imageless }
        val have = posts.mapTo(HashSet()) { it.key }
        posts.addAll(shown.filter { it.key !in have })
        hidden += blank.size
        if (page.notes.isNotEmpty()) notes = page.notes
        if (page.queries.isNotEmpty()) queries = page.queries
        done = page.done
        loading = false
    }

    /** Posts like this one, or other versions of its picture (e621 and e926). */
    fun similar(post: Post, versions: Boolean) {
        val gen = ++generation
        keepForBack()
        ran = null
        stale = false
        posts.clear(); queries = emptyList(); notes = emptyList(); searchError = null; hidden = 0
        viewing = null
        grid.requestScrollToItem(0)
        loading = true; done = false
        screen = Screen.Search
        val postJson = json.encodeToString(post)
        val ratingsJson = json.encodeToString(ratings)
        viewModelScope.launch {
            try {
                val page = withContext(searchLane) { json.decodeFromString<Page>(Native.similar(postJson, ratingsJson, versions)) }
                if (gen == generation) add(page)
            } catch (e: Exception) {
                if (gen == generation) { searchError = failMessage(e); loading = false; done = true }
            }
        }
    }

    private val categorized = HashSet<String>()

    /** Sorts an opened post's tags into artist, character, species… when its site didn't. */
    fun categorize(post: Post) {
        if (!categorized.add(post.key)) return
        viewModelScope.launch {
            val done = try { withContext(io) { json.decodeFromString<Post>(Native.categorize(json.encodeToString(post))) } } catch (e: Exception) { null }
            val at = posts.indexOfFirst { it.key == post.key }
            if (done != null && at >= 0 && done.categories != posts[at].categories) posts[at] = done
        }
    }

    /** Autocomplete for the word being typed, on the first ticked site. Latest wins. */
    fun typed(text: String) {
        query = text
        suggestJob?.cancel()
        val word = text.substringAfterLast(' ').trimStart('-', '~', '(')
        val site = chosenSites.firstOrNull()
        if (word.length < 2 || site == null || ':' in word || word.startsWith("@")) {
            suggestions = emptyList()
            return
        }
        suggestJob = viewModelScope.launch {
            delay(250)
            val list = try { withContext(io) { json.decodeFromString<List<Suggestion>>(Native.suggest(site, word)) } } catch (e: Exception) { emptyList() }
            if (query == text) suggestions = list.take(12)
        }
    }

    fun pickSuggestion(s: Suggestion) {
        val head = query.substringBeforeLast(' ', "")
        val last = query.substringAfterLast(' ')
        val prefix = last.takeWhile { it == '-' || it == '~' || it == '(' }
        query = (if (head.isEmpty()) "" else "$head ") + prefix + s.name + " "
        suggestions = emptyList()
    }

    /** Adds a tag to the search, or takes it out if it's there; `exclude` adds `-tag`. */
    fun toggleTag(tag: String, exclude: Boolean = false) {
        val words = query.split(' ').filter { it.isNotBlank() }.toMutableList()
        val want = if (exclude) "-$tag" else tag
        if (!words.remove(want)) {
            words.remove(if (exclude) tag else "-$tag")
            words.add(want)
        }
        search(words.joinToString(" "))
    }

    // ---- Favorites, saved searches, history -------------------------------------------------

    fun toggleFavorite(post: Post) {
        val on = post.key !in favorites
        favorites = if (on) favorites + post.key else favorites - post.key
        viewModelScope.launch {
            try { withContext(io) { Native.setFavorite(json.encodeToString(post), on) } } catch (e: Exception) {
                favorites = if (on) favorites - post.key else favorites + post.key
                message = failMessage(e)
            }
        }
    }

    /**
     * Keeps a post in the vault with its file and thumbnail, downloaded now and sealed, so
     * it's there when the site isn't; or takes it out and deletes them.
     */
    fun toggleVault(post: Post) {
        if (post.key in keeping) return
        val on = post.key !in vaulted
        keeping = keeping + post.key
        message = if (on) "Saving #${post.id} in the vault…" else null
        viewModelScope.launch {
            message = try {
                val info = withContext(io) {
                    Native.setVaulted(json.encodeToString(post), on)
                    json.decodeFromString<VaultInfo>(Native.vaultKeys())
                }
                vaulted = info.keys.toSet(); vaultBytes = info.bytes
                if (on) "#${post.id} is in the vault: it's here without the site now." else "#${post.id} is out of the vault; its file is deleted."
            } catch (e: Exception) {
                "Not saved in the vault: ${failMessage(e)}"
            } finally {
                keeping = keeping - post.key
            }
        }
    }

    fun saveSearch(name: String) {
        viewModelScope.launch {
            try {
                withContext(io) { Native.saveSearch(name, query, json.encodeToString(chosenSites), json.encodeToString(ratings)) }
                refreshLists()
                message = "Saved as \"$name\"."
            } catch (e: Exception) { message = failMessage(e) }
        }
    }

    fun runSaved(s: SavedSearch) {
        chosenSites = s.sites.filter { id -> sites.any { it.id == id } }.ifEmpty { chosenSites }
        ratings = s.ratings.ifEmpty { ratings }
        search(s.query)
    }

    fun deleteSaved(s: SavedSearch) {
        viewModelScope.launch {
            try { withContext(io) { Native.deleteSearch(s.id) }; refreshLists() } catch (e: Exception) { message = failMessage(e) }
        }
    }

    fun clearHistory() {
        viewModelScope.launch {
            try { withContext(io) { Native.clearHistory() }; refreshLists(); message = "Search history cleared." } catch (e: Exception) { message = failMessage(e) }
        }
    }

    // ---- Blocked sites ----------------------------------------------------------------------

    fun keepCookie(host: String, header: String, ua: String) {
        viewModelScope.launch {
            try {
                withContext(io) { Native.setCookie(host, header, ua) }
                refreshLists()
                message = "Kept the sign-in for $host."
            } catch (e: Exception) { message = failMessage(e) }
        }
    }

    fun forgetCookie(host: String) {
        viewModelScope.launch {
            try { withContext(io) { Native.deleteCookie(host) }; refreshLists() } catch (e: Exception) { message = failMessage(e) }
        }
    }

    // ---- Files ------------------------------------------------------------------------------

    private fun fileName(post: Post) = "${post.site}-${post.id}.${post.ext.ifEmpty { "jpg" }}"

    private fun mime(post: Post) = when (post.ext) {
        "png" -> "image/png"; "gif" -> "image/gif"; "webp" -> "image/webp"
        "webm" -> "video/webm"; "mp4" -> "video/mp4"; else -> "image/jpeg"
    }

    private fun bestUrl(post: Post) = post.file_url ?: post.sample_url ?: post.preview_url

    /** The full file into Downloads/BetterSearch. The one thing the app writes outside its vault. */
    fun download(post: Post) {
        val url = bestUrl(post) ?: return run { message = "The site sent no file for this post." }
        val ctx = getApplication<Application>()
        message = "Saving #${post.id}…"
        viewModelScope.launch {
            message = try {
                val bytes = Images.bytes(post.site, url)
                withContext(io) {
                    val values = ContentValues().apply {
                        put(MediaStore.Downloads.DISPLAY_NAME, fileName(post))
                        put(MediaStore.Downloads.MIME_TYPE, mime(post))
                        put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/BetterSearch")
                        put(MediaStore.Downloads.IS_PENDING, 1)
                    }
                    val uri = ctx.contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: error("Downloads refused the file.")
                    ctx.contentResolver.openOutputStream(uri)!!.use { it.write(bytes) }
                    ctx.contentResolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
                }
                "Saved to Download/BetterSearch/${fileName(post)}."
            } catch (e: Exception) { "Not saved: ${failMessage(e)}" }
        }
    }

    /** Fetches the file into memory and offers it to the share sheet; nothing is written. */
    fun share(post: Post, start: (Intent) -> Unit) {
        val url = bestUrl(post) ?: return run { message = "The site sent no file for this post." }
        val ctx = getApplication<Application>()
        message = "Fetching #${post.id}…"
        viewModelScope.launch {
            try {
                val bytes = Images.bytes(post.site, url)
                val uri = MemoryShareProvider.add("${ctx.packageName}.share", fileName(post), mime(post), bytes)
                val send = Intent(Intent.ACTION_SEND).apply {
                    type = mime(post)
                    putExtra(Intent.EXTRA_STREAM, uri)
                    clipData = ClipData.newRawUri(fileName(post), uri)
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
                message = null
                start(Intent.createChooser(send, null))
            } catch (e: Exception) { message = "Couldn't fetch #${post.id}: ${failMessage(e)}" }
        }
    }
}
