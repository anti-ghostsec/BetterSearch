package app.bettersearch.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import app.bettersearch.AppState

@Composable
fun LockScreen(s: AppState) {
    var pin by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var askErase by remember { mutableStateOf(false) }
    val first = !s.vaultExists
    val go = { if (first) s.unlock(pin, confirm) else s.unlock(pin); pin = ""; confirm = "" }

    Column(
        Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).systemBarsPadding().imePadding().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Text("BetterSearch", style = MaterialTheme.typography.headlineMedium)
        Spacer(Modifier.height(8.dp))
        Text(
            if (first) "Choose a PIN of at least 6 characters. It encrypts everything the app keeps. There's no recovery: forget it and the only way on is to start over."
            else "Your PIN opens the vault.",
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.widthIn(max = 420.dp),
        )
        Spacer(Modifier.height(20.dp))
        val busy = s.busy
        if (busy != null) {
            CircularProgressIndicator()
            Spacer(Modifier.height(8.dp))
            Text(busy)
        } else {
            OutlinedTextField(
                pin, { pin = it }, label = { Text("PIN") }, singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = if (first) ImeAction.Next else ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { go() }),
                modifier = Modifier.widthIn(max = 420.dp).fillMaxWidth(),
            )
            if (first) {
                OutlinedTextField(
                    confirm, { confirm = it }, label = { Text("The same PIN again") }, singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { go() }),
                    modifier = Modifier.widthIn(max = 420.dp).fillMaxWidth(),
                )
            }
            Spacer(Modifier.height(12.dp))
            Button(onClick = go, enabled = pin.isNotEmpty()) { Text(if (first) "Make the vault" else "Unlock") }
            s.lockError?.let { Spacer(Modifier.height(8.dp)); Text(it, color = MaterialTheme.colorScheme.error) }
            if (!first) {
                Spacer(Modifier.height(24.dp))
                TextButton(onClick = { askErase = true }) { Text("Forgot it? Erase and start over") }
            }
        }
    }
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
