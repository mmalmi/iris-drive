package to.iris.drive.app

import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import java.net.URLEncoder

internal fun irisDriveShareDialogLink(sourcePath: String, displayName: String = ""): String? {
    val path = sourcePath.trim()
    if (path.isBlank()) return null

    val link = StringBuilder("iris-drive://share?path=")
        .append(urlEncodeQueryValue(path))
    val name = displayName.trim()
    if (name.isNotBlank()) {
        link.append("&name=").append(urlEncodeQueryValue(name))
    }
    return link.toString()
}

private fun urlEncodeQueryValue(value: String): String =
    URLEncoder.encode(value, Charsets.UTF_8.name())

internal data class ShareDialogRequest(
    val id: Long,
    val sourcePath: String,
    val displayName: String,
    val recipientNpubHint: String = "",
    val recipientDisplayName: String = "",
    val recipientProfileId: String = "",
    /** A share link opened from outside the app, ready to join. */
    val joinLink: String = "",
    val guest: Boolean = false,
)

@Composable
internal fun GuestJoinDialog(request: ShareDialogRequest, onJoin: (String) -> Unit) {
    var dismissed by remember(request.id) { mutableStateOf(false) }
    if (dismissed) return
    AlertDialog(
        onDismissRequest = { dismissed = true },
        title = { Text("Open “${request.displayName}”?") },
        confirmButton = {
            TextButton(onClick = {
                dismissed = true
                onJoin(request.joinLink)
            }) { Text("Open as guest") }
        },
        dismissButton = { TextButton(onClick = { dismissed = true }) { Text("Cancel") } },
    )
}
