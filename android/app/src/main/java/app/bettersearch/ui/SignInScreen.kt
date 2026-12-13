package app.bettersearch.ui

import android.annotation.SuppressLint
import android.webkit.CookieManager
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import app.bettersearch.AppState
import app.bettersearch.Screen

/** Wipes everything the WebView kept, so the only copy of a sign-in is the one in the vault. */
private fun wipeWebView(view: WebView?) {
    CookieManager.getInstance().removeAllCookies(null)
    CookieManager.getInstance().flush()
    WebStorage.getInstance().deleteAllData()
    view?.clearCache(true)
    view?.clearHistory()
    view?.clearFormData()
}

/**
 * A browser for one site, to pass its check or log in. Done takes the site's cookies with the
 * User-Agent that earned them; then the browser's own copies are wiped.
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable
fun SignInScreen(s: AppState, url: String) {
    val host = android.net.Uri.parse(url).host ?: return run { s.screen = Screen.Settings }
    var web by remember { mutableStateOf<WebView?>(null) }
    var page by remember { mutableStateOf(url) }
    DisposableEffect(Unit) {
        onDispose { wipeWebView(web); web?.destroy() }
    }
    Column(Modifier.fillMaxSize().systemBarsPadding()) {
        Row(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = { s.screen = Screen.Settings }) { Icon(Icons.Default.Close, "Cancel") }
            Text(page, style = MaterialTheme.typography.bodySmall, maxLines = 1, modifier = Modifier.weight(1f))
            Button(onClick = {
                val cookie = CookieManager.getInstance().getCookie("https://$host/")
                val ua = web?.settings?.userAgentString.orEmpty()
                if (cookie.isNullOrBlank()) s.message = "$host gave no cookie yet." else s.keepCookie(host, cookie, ua)
                s.screen = Screen.Settings
            }) { Text("Done") }
        }
        AndroidView(
            factory = { ctx ->
                WebView(ctx).apply {
                    // Challenge pages need scripts; nothing else is turned on.
                    settings.javaScriptEnabled = true
                    settings.domStorageEnabled = true
                    settings.allowFileAccess = false
                    settings.allowContentAccess = false
                    settings.setGeolocationEnabled(false)
                    CookieManager.getInstance().setAcceptThirdPartyCookies(this, false)
                    webViewClient = object : WebViewClient() {
                        override fun onPageFinished(view: WebView, u: String) { page = u }
                    }
                    loadUrl(url)
                    web = this
                }
            },
            modifier = Modifier.fillMaxSize(),
        )
    }
}
