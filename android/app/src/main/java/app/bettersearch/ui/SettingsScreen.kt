package app.bettersearch.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import app.bettersearch.AppState
import app.bettersearch.Screen
import app.bettersearch.Settings
import java.text.DateFormat
import java.util.Date

@Composable
fun SettingsScreen(s: AppState) {
    var askErase by remember { mutableStateOf(false) }
    var pinDialog by remember { mutableStateOf(false) }
    var signInHost by remember { mutableStateOf("") }
    Column(Modifier.fillMaxSize().systemBarsPadding().imePadding().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = { s.screen = Screen.Search }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
            Text("Settings", style = MaterialTheme.typography.titleLarge)
        }

        Section("Who you are")
        Field("Your name or e621 username", s.settings.contact, "e621 asks every app to say who runs it. Sent only to e621 and e926.") { v -> s.updateSettings { it.copy(contact = v) } }

        Section("Logins (optional)")
        Text("Kept in the vault and sent only to their own site.", style = MaterialTheme.typography.bodySmall)
        Login(s, "e621 / e926", Settings::e621_user, Settings::e621_key, { st, u, k -> st.copy(e621_user = u, e621_key = k) })
        Login(s, "e6ai", Settings::e6ai_user, Settings::e6ai_key, { st, u, k -> st.copy(e6ai_user = u, e6ai_key = k) })
        Login(s, "Danbooru (raises the 2-tag limit for Gold and up)", Settings::danbooru_user, Settings::danbooru_key, { st, u, k -> st.copy(danbooru_user = u, danbooru_key = k) })
        Login(s, "Gelbooru (needed there): user id and API key", Settings::gelbooru_user, Settings::gelbooru_key, { st, u, k -> st.copy(gelbooru_user = u, gelbooru_key = k) })

        Section("Results")
        Toggle("Show posts without a picture", "e621 leaves the image out for logged-out users on some posts.", s.settings.show_imageless) { v -> s.updateSettings { it.copy(show_imageless = v) } }
        Toggle("Fill in links on their own", "Links you made fill in on other posts with the same tags.", s.settings.auto_links) { v -> s.updateSettings { it.copy(auto_links = v) } }

        Section("Blocked sites")
        Text(
            "Some sites answer apps with a browser check. Sign in opens the site here: pass the check (or log in), press Done, and the cookie is kept in the vault with the browser's User-Agent. The browser's own copy is wiped straight after.",
            style = MaterialTheme.typography.bodySmall,
        )
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(signInHost, { signInHost = it.trim() }, label = { Text("Site, e.g. rule34.xxx") }, singleLine = true, modifier = Modifier.weight(1f))
            Button(enabled = signInHost.contains('.'), onClick = {
                val host = signInHost.removePrefix("https://").removePrefix("http://").substringBefore('/')
                s.screen = Screen.SignIn("https://$host/")
            }) { Text("Sign in") }
        }
        for (c in s.cookies) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(c.host)
                    Text("kept " + DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.SHORT).format(Date(c.at * 1000)), style = MaterialTheme.typography.bodySmall)
                }
                IconButton(onClick = { s.forgetCookie(c.host) }) { Icon(Icons.Default.Close, "Forget") }
            }
        }

        Section("Vault")
        Text(
            "${s.vaulted.size} posts kept with their files, ${"%.1f".format(s.vaultBytes / 1048576.0)} MB. Save in vault (the save arrow on a post) downloads the picture or video and seals it on this phone, each file under its own key held in the vault. They're under Vault on the search screen, with no network needed.",
            style = MaterialTheme.typography.bodySmall,
        )
        Section("Privacy")
        Text(
            "Everything the app keeps is in one file encrypted with your PIN (Argon2id, XChaCha20-Poly1305), the same format as the desktop app's vault. Pictures stay in memory. Screenshots are blocked while it's open, and it locks itself after 5 minutes in the background.",
            style = MaterialTheme.typography.bodySmall,
        )
        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { s.lock() }) { Text("Lock now") }
            OutlinedButton(onClick = { pinDialog = true }) { Text("Change PIN") }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = { s.clearHistory() }) { Text("Clear search history") }
            TextButton(onClick = { askErase = true }) { Text("Erase everything", color = MaterialTheme.colorScheme.error) }
        }
        Spacer(Modifier.height(32.dp))
    }
    if (pinDialog) PinDialog(s) { pinDialog = false }
    if (askErase) {
        AlertDialog(
            onDismissRequest = { askErase = false },
            title = { Text("Erase everything?") },
            text = { Text("The vault is deleted for good: favorites, saved searches, logins, history and links. This can't be undone.") },
            confirmButton = { TextButton(onClick = { askErase = false; s.erase() }) { Text("Erase", color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton(onClick = { askErase = false }) { Text("Keep it") } },
        )
    }
}

@Composable
private fun Section(title: String) {
    Spacer(Modifier.height(16.dp))
    HorizontalDivider()
    Text(title, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.primary, modifier = Modifier.padding(vertical = 8.dp))
}

/** A text setting, saved when the box loses focus would be nicer; saved on each change is simpler. */
@Composable
private fun Field(label: String, value: String, help: String? = null, secret: Boolean = false, set: (String) -> Unit) {
    var text by remember(value) { mutableStateOf(value) }
    OutlinedTextField(
        text, { text = it; set(it) }, label = { Text(label) }, singleLine = true,
        visualTransformation = if (secret) PasswordVisualTransformation() else androidx.compose.ui.text.input.VisualTransformation.None,
        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = if (secret) KeyboardType.Password else KeyboardType.Text),
        supportingText = help?.let { { Text(it) } },
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
private fun Login(s: AppState, title: String, user: (Settings) -> String, key: (Settings) -> String, set: (Settings, String, String) -> Settings) {
    Text(title, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
    Field("Username", user(s.settings)) { v -> s.updateSettings { set(it, v, key(it)) } }
    Field("API key", key(s.settings), secret = true) { v -> s.updateSettings { set(it, user(it), v) } }
}

@Composable
private fun Toggle(title: String, help: String, on: Boolean, set: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(title)
            Text(help, style = MaterialTheme.typography.bodySmall)
        }
        Switch(on, set)
    }
}

@Composable
private fun PinDialog(s: AppState, close: () -> Unit) {
    var old by remember { mutableStateOf("") }
    var new by remember { mutableStateOf("") }
    var again by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    val pw = PasswordVisualTransformation()
    val opts = KeyboardOptions(keyboardType = KeyboardType.Password)
    AlertDialog(
        onDismissRequest = close,
        title = { Text("Change PIN") },
        text = {
            Column {
                OutlinedTextField(old, { old = it }, label = { Text("Current PIN") }, singleLine = true, visualTransformation = pw, keyboardOptions = opts)
                OutlinedTextField(new, { new = it }, label = { Text("New PIN (6 or more)") }, singleLine = true, visualTransformation = pw, keyboardOptions = opts)
                OutlinedTextField(again, { again = it }, label = { Text("New PIN again") }, singleLine = true, visualTransformation = pw, keyboardOptions = opts)
                s.busy?.let { Text(it) }
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = {
            TextButton(enabled = s.busy == null, onClick = {
                s.changePin(old, new, again) { e -> if (e == null) { s.message = "The vault uses the new PIN now."; close() } else error = e }
            }) { Text("Change") }
        },
        dismissButton = { TextButton(onClick = close) { Text("Cancel") } },
    )
}
