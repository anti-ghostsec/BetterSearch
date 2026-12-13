package app.bettersearch

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.ProxyFileDescriptorCallback
import android.os.storage.StorageManager
import android.provider.OpenableColumns
import android.system.ErrnoException
import android.system.OsConstants
import java.io.FileNotFoundException
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

/**
 * Lets another app read a file BetterSearch is sharing, straight from memory: the other app
 * gets a virtual, seekable file and nothing is written to storage. A share lasts until the
 * vault locks or ten are newer.
 */
class MemoryShareProvider : ContentProvider() {
    class Shared(val name: String, val mime: String, val bytes: ByteArray)

    companion object {
        private val shares = ConcurrentHashMap<String, Shared>()
        private val order = ArrayDeque<String>()

        fun add(authority: String, name: String, mime: String, bytes: ByteArray): Uri {
            val id = UUID.randomUUID().toString()
            synchronized(order) {
                shares[id] = Shared(name, mime, bytes)
                order.addLast(id)
                while (order.size > 10) shares.remove(order.removeFirst())
            }
            return Uri.parse("content://$authority/$id/${Uri.encode(name)}")
        }

        fun clear() = synchronized(order) {
            shares.clear()
            order.clear()
        }

        private fun get(uri: Uri) = uri.pathSegments.firstOrNull()?.let { shares[it] }
    }

    private val thread by lazy { HandlerThread("bettersearch-share").apply { start() } }

    override fun onCreate() = true

    override fun getType(uri: Uri) = get(uri)?.mime

    override fun query(uri: Uri, projection: Array<out String>?, s: String?, a: Array<out String>?, o: String?): Cursor {
        val sh = get(uri) ?: throw FileNotFoundException("expired")
        val cols = projection ?: arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        return MatrixCursor(cols, 1).apply {
            addRow(cols.map { if (it == OpenableColumns.SIZE) sh.bytes.size.toLong() else if (it == OpenableColumns.DISPLAY_NAME) sh.name else null })
        }
    }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (mode != "r") throw SecurityException("read only")
        val sh = get(uri) ?: throw FileNotFoundException("expired")
        val sm = context!!.getSystemService(StorageManager::class.java)
        return sm.openProxyFileDescriptor(ParcelFileDescriptor.MODE_READ_ONLY, object : ProxyFileDescriptorCallback() {
            override fun onGetSize() = sh.bytes.size.toLong()
            override fun onRead(offset: Long, size: Int, data: ByteArray): Int {
                if (offset < 0 || offset > sh.bytes.size) throw ErrnoException("read", OsConstants.EINVAL)
                val n = minOf(size.toLong(), sh.bytes.size - offset).toInt()
                System.arraycopy(sh.bytes, offset.toInt(), data, 0, n)
                return n
            }
            override fun onRelease() {}
        }, Handler(thread.looper))
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, s: String?, a: Array<out String>?) = 0
    override fun update(uri: Uri, v: ContentValues?, s: String?, a: Array<out String>?) = 0
}
