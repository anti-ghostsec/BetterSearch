package app.bettersearch

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

val json = Json { ignoreUnknownKeys = true; encodeDefaults = true; explicitNulls = true }

enum class Rating(val label: String) { Safe("Safe"), Questionable("Questionable"), Explicit("Explicit") }

/** A post from any site, the same shape as bettersearch-core's `Post`. */
@Serializable
data class Post(
    val site: String,
    val id: Long,
    val tags: List<String> = emptyList(),
    val categories: Map<String, List<String>> = emptyMap(),
    val rating: Rating = Rating.Safe,
    val score: Long = 0,
    val fav_count: Long = 0,
    val width: Int = 0,
    val height: Int = 0,
    val ext: String = "",
    val md5: String? = null,
    val file_url: String? = null,
    val sample_url: String? = null,
    val preview_url: String? = null,
    val page_url: String = "",
    val sources: List<String> = emptyList(),
    val created_at: String = "",
) {
    val key get() = "$site:post/$id"
    val isVideo get() = ext == "webm" || ext == "mp4"
    val isAnimated get() = ext == "gif" || isVideo
    /** What the viewer shows: the site's sample when there is one, since originals can be huge. */
    val viewUrl get() = if (isAnimated) file_url ?: sample_url else sample_url ?: file_url
    val hasImage get() = preview_url != null || sample_url != null || file_url != null
}

@Serializable
data class SiteInfo(val id: String, val name: String, val only: List<Rating>? = null, val shows_images: Boolean = true)

@Serializable
data class Planned(val queries: List<String> = emptyList(), val notes: List<String> = emptyList())

@Serializable
data class Page(
    val posts: List<Post> = emptyList(),
    val done: Boolean = true,
    val checked: Int = 0,
    val notes: List<String> = emptyList(),
    val queries: List<String> = emptyList(),
)

@Serializable
data class Suggestion(val name: String, val category: String = "", val count: Long = 0, val alias: String? = null)

@Serializable
data class SavedSearch(val id: Long, val name: String, val query: String, val sites: List<String>, val ratings: List<Rating>)

/** What's kept in the vault with its files. */
@Serializable
data class VaultInfo(val keys: List<String> = emptyList(), val posts: Long = 0, val bytes: Long = 0)

@Serializable
data class CookieInfo(val host: String, val at: Long)

/** The settings fields the phone edits; the rest of the desktop's settings are kept as they are. */
@Serializable
data class Settings(
    val contact: String = "",
    val e621_user: String = "",
    val e621_key: String = "",
    val e6ai_user: String = "",
    val e6ai_key: String = "",
    val danbooru_user: String = "",
    val danbooru_key: String = "",
    val gelbooru_user: String = "",
    val gelbooru_key: String = "",
    val sites: List<String> = listOf("e926"),
    val ratings: List<Rating> = listOf(Rating.Safe),
    val last_search: String = "",
    val auto_links: Boolean = true,
    val show_imageless: Boolean = false,
)
