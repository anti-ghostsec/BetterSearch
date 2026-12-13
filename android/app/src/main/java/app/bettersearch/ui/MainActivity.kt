package app.bettersearch.ui

import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import app.bettersearch.AppState
import app.bettersearch.BuildConfig
import app.bettersearch.Screen

/** Locks the vault after this long out of sight; the data then leaves memory. */
private const val LOCK_AFTER_MS = 5 * 60 * 1000L

class MainActivity : ComponentActivity() {
    private val state: AppState by viewModels()
    private val handler = Handler(Looper.getMainLooper())
    private val autoLock = Runnable { if (state.screen != Screen.Lock) state.lock() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // No screenshots of what's open, and the recents list shows a blank card. Debug builds
        // leave it off so the emulator can be screenshotted while testing.
        if (!BuildConfig.DEBUG) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        enableEdgeToEdge()
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStop(owner: LifecycleOwner) {
                state.saveNow()
                handler.postDelayed(autoLock, LOCK_AFTER_MS)
            }
            override fun onStart(owner: LifecycleOwner) = handler.removeCallbacks(autoLock)
        })
        setContent {
            Theme {
                val s = state
                // Back closes what's open; on the results, it returns to the search before.
                BackHandler(enabled = s.screen !is Screen.Lock && (s.screen != Screen.Search || s.earlier > 0)) {
                    if (s.screen == Screen.Search) s.goBack() else s.screen = Screen.Search
                }
                when (val sc = s.screen) {
                    Screen.Lock -> LockScreen(s)
                    Screen.Search -> SearchScreen(s)
                    is Screen.Post -> PostScreen(s, sc.index)
                    Screen.Settings -> SettingsScreen(s)
                    is Screen.SignIn -> SignInScreen(s, sc.url)
                }
            }
        }
    }
}
