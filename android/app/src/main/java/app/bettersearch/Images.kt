package app.bettersearch

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * Thumbnails and pictures, fetched through the site's own client and kept in memory only:
 * nothing here touches the disk. A small LRU keeps scrolling back cheap.
 */
@OptIn(ExperimentalCoroutinesApi::class)
object Images {
    /** A few at a time, like the desktop's three thumbnail threads. */
    private val net = Dispatchers.IO.limitedParallelism(4)
    private val cache = object : LruCache<String, Bitmap>(64 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.allocationByteCount
    }
    private val inFlight = HashMap<String, Mutex>()

    fun cached(url: String): Bitmap? = cache.get(url)

    fun clear() = cache.evictAll()

    /** The picture at [url], scaled so its longer side is about [maxSide]. */
    suspend fun load(site: String, url: String, maxSide: Int): Bitmap? {
        cache.get(url)?.let { return it }
        val lock = synchronized(inFlight) { inFlight.getOrPut(url) { Mutex() } }
        return try {
            lock.withLock {
                cache.get(url) ?: withContext(net) {
                    val bytes = Native.fetch(site, url)
                    decode(bytes, maxSide)?.also { cache.put(url, it) }
                }
            }
        } catch (e: Exception) {
            null
        } finally {
            synchronized(inFlight) { inFlight.remove(url) }
        }
    }

    suspend fun bytes(site: String, url: String): ByteArray = withContext(net) { Native.fetch(site, url) }

    fun decode(bytes: ByteArray, maxSide: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= maxSide) sample *= 2
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
    }
}
