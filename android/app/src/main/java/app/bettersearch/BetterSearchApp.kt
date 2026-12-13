package app.bettersearch

import android.app.Application
import java.io.File

class BetterSearchApp : Application() {
    override fun onCreate() {
        super.onCreate()
        // The vault is the only file the app keeps: noBackupFilesDir is left out of backups
        // and device transfers as well as the rules in no_backup.xml.
        Native.init(this, File(noBackupFilesDir, "bettersearch").path)
    }
}
