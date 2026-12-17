package app.bettersearch

import android.content.Context

/**
 * bettersearch-core, through the Rust bridge in `android/native`. Every call blocks (most go to
 * the network or derive a key), so none may run on the main thread. Failures throw
 * [java.io.IOException] with a message meant for people.
 */
object Native {
    init {
        System.loadLibrary("bettersearch_jni")
    }

    external fun init(context: Context, dataDir: String)
    external fun vaultExists(): Boolean
    external fun create(pin: String)
    external fun unlock(pin: String)
    external fun lock()
    external fun isOpen(): Boolean
    external fun save()
    external fun erase()
    external fun changePin(old: String, new: String)

    external fun settings(): String
    external fun setSettings(json: String)
    external fun sites(): String

    external fun start(query: String, sites: String, ratings: String): String
    external fun next(want: Int): String
    external fun similar(post: String, ratings: String, versions: Boolean): String
    external fun categorize(post: String): String
    external fun suggest(site: String, word: String): String
    external fun fetch(site: String, url: String): ByteArray
    /** A download read a piece at a time: open, read until -1, close. */
    external fun streamOpen(site: String, url: String): Long
    external fun streamRead(id: Long, into: ByteArray): Int
    external fun streamClose(id: Long)

    external fun setFavorite(post: String, on: Boolean)
    external fun favoriteKeys(): String
    /** Keeps a post in the vault with its file (downloads it now), or takes it out. Blocks. */
    external fun setVaulted(post: String, on: Boolean)
    /** {"keys": [...], "posts": n, "bytes": n} */
    external fun vaultKeys(): String
    external fun history(limit: Int): String
    external fun clearHistory()
    external fun savedSearches(): String
    external fun saveSearch(name: String, query: String, sites: String, ratings: String)
    external fun deleteSearch(id: Long)

    external fun setCookie(host: String, header: String, ua: String)
    external fun cookies(): String
    external fun deleteCookie(host: String)
}
