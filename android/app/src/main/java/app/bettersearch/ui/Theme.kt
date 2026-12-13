package app.bettersearch.ui

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

val Accent = Color(0xFF6FA8FF)
val Bg = Color(0xFF15171C)

@Composable
fun Theme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Accent,
            background = Bg,
            surface = Color(0xFF1C1F26),
            surfaceVariant = Color(0xFF262A33),
            surfaceContainer = Color(0xFF1C1F26),
            surfaceContainerHigh = Color(0xFF242832),
        ),
    ) {
        // Sets the text colour for everything drawn without a Surface of its own.
        Surface(color = MaterialTheme.colorScheme.background, content = content)
    }
}
