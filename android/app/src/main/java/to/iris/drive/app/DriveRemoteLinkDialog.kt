package to.iris.drive.app

import android.content.Context
import android.content.Intent
import android.content.pm.LabeledIntent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.FileProvider
import java.io.File
import java.io.IOException
import java.util.UUID
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import androidx.compose.runtime.collectAsState
import to.iris.drive.app.core.AppState
import to.iris.drive.app.core.NativeCore

internal data class RemoteLinkRequest(
    val id: Long,
    val link: String,
    val displayName: String,
)

internal object RemoteLinkBus {
    private val nextId = AtomicLong(0L)
    private val mutableRequests = MutableStateFlow<RemoteLinkRequest?>(null)
    val requests: StateFlow<RemoteLinkRequest?> = mutableRequests
    var onSaved: () -> Unit = {}

    fun open(link: String, displayName: String) {
        val trimmed = link.trim()
        if (trimmed.isBlank()) return
        mutableRequests.value = RemoteLinkRequest(
            id = nextId.incrementAndGet(),
            link = trimmed,
            displayName = displayName.trim().ifBlank { "Shared link" },
        )
    }

    fun dismiss() {
        mutableRequests.value = null
    }
}

@Composable
internal fun DriveRemoteLinkHost(state: AppState) {
    val request by RemoteLinkBus.requests.collectAsState()
    val current = request ?: return
    val context = LocalContext.current
    val dataDir = state.paths.dataDir.ifBlank { context.filesDir.absolutePath }
    val profileId = state.profile?.profileId.orEmpty()
    DriveRemoteLinkDialog(
        dataDir = dataDir,
        profileId = profileId,
        isSetupComplete = state.isSetupComplete,
        request = current,
        onSaved = { RemoteLinkBus.onSaved() },
        onDismiss = RemoteLinkBus::dismiss,
    )
}

internal data class RemoteLinkEntry(
    val name: String,
    val subpath: String,
    val isDirectory: Boolean,
    val size: Long,
    val isDocument: Boolean,
)

internal data class RemoteLinkViewData(
    val isDirectory: Boolean,
    val title: String,
    val webUrl: String,
    val currentSubpath: String,
    val size: Long,
    val isDocument: Boolean,
    val entries: List<RemoteLinkEntry>,
)

internal data class RemoteLinkFileResult(
    val path: String,
    val name: String,
    val mimeType: String,
)

internal data class RemoteLinkSaveResult(
    val path: String,
    val kind: String,
    val fileCount: Int,
)

internal class RemoteLinkClient(val directory: String, val profileId: String) {
    fun inspect(link: String, subpath: String): RemoteLinkViewData {
        val obj = checked(NativeCore.remoteLinkInspectJson(directory, link, subpath))
        val entriesJson = obj.optJSONArray("entries")
        val entries = buildList {
            if (entriesJson != null) {
                for (i in 0 until entriesJson.length()) {
                    val e = entriesJson.getJSONObject(i)
                    add(
                        RemoteLinkEntry(
                            name = e.getString("name"),
                            subpath = e.getString("subpath"),
                            isDirectory = e.optString("kind") == "directory",
                            size = e.optLong("size"),
                            isDocument = e.optBoolean("is_document"),
                        ),
                    )
                }
            }
        }
        return RemoteLinkViewData(
            isDirectory = obj.optString("kind") == "directory",
            title = obj.optString("title"),
            webUrl = obj.optString("web_url"),
            currentSubpath = obj.optString("current_subpath"),
            size = obj.optLong("size"),
            isDocument = obj.optBoolean("is_document"),
            entries = entries,
        )
    }

    fun readFile(link: String, subpath: String, outputPath: String): RemoteLinkFileResult {
        val obj = checked(NativeCore.remoteLinkReadFileJson(directory, link, subpath, outputPath))
        return RemoteLinkFileResult(
            path = obj.getString("path"),
            name = obj.optString("name"),
            mimeType = obj.optString("mime_type", "application/octet-stream"),
        )
    }

    fun save(link: String, subpath: String, destParent: String = ""): RemoteLinkSaveResult {
        val obj = checked(NativeCore.remoteLinkSaveJson(directory, profileId, link, subpath, destParent))
        return RemoteLinkSaveResult(
            path = obj.getString("path"),
            kind = obj.optString("kind", "file"),
            fileCount = obj.optInt("file_count", 1),
        )
    }

    private fun checked(text: String): JSONObject = JSONObject(text).also {
        val error = it.optString("error")
        if (error.isNotBlank()) throw IOException(error)
    }
}

/**
 * Open an `https://` URL (including `drive.iris.to`) in an external web browser
 * without looping back into Iris Drive's own App Link intent filter.
 */
internal fun openInExternalBrowser(context: Context, rawUrl: String) {
    val trimmed = rawUrl.trim()
    if (trimmed.isBlank()) return
    val uri = Uri.parse(trimmed)
    val pm = context.packageManager
    val probe = Intent(Intent.ACTION_VIEW, Uri.parse("https://example.com"))
        .addCategory(Intent.CATEGORY_BROWSABLE)
    val resolved = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        pm.queryIntentActivities(probe, PackageManager.ResolveInfoFlags.of(PackageManager.MATCH_ALL.toLong()))
    } else {
        @Suppress("DEPRECATION")
        pm.queryIntentActivities(probe, PackageManager.MATCH_ALL)
    }
    val browsers = resolved
        .mapNotNull { it.activityInfo?.packageName }
        .distinct()
        .filter { it != context.packageName }

    val defaultPkg = runCatching {
        val info = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.resolveActivity(probe, PackageManager.ResolveInfoFlags.of(PackageManager.MATCH_DEFAULT_ONLY.toLong()))
        } else {
            @Suppress("DEPRECATION")
            pm.resolveActivity(probe, PackageManager.MATCH_DEFAULT_ONLY)
        }
        info?.activityInfo?.packageName?.takeIf { it in browsers }
    }.getOrNull()

    val targetPkg = defaultPkg ?: browsers.firstOrNull()
    if (targetPkg != null) {
        runCatching {
            context.startActivity(
                Intent(Intent.ACTION_VIEW, uri)
                    .addCategory(Intent.CATEGORY_BROWSABLE)
                    .setPackage(targetPkg),
            )
            return
        }
    }
    if (browsers.isNotEmpty()) {
        val intents = browsers.map { pkg ->
            val target = Intent(Intent.ACTION_VIEW, uri).setPackage(pkg)
            LabeledIntent(target, pkg, 0, 0)
        }
        val chooser = Intent.createChooser(intents.first(), "Open in browser")
            .putExtra(Intent.EXTRA_INITIAL_INTENTS, intents.drop(1).toTypedArray())
        runCatching {
            context.startActivity(chooser)
            return
        }
    }
    Toast.makeText(context, "No web browser installed", Toast.LENGTH_SHORT).show()
}

@Composable
internal fun DriveRemoteLinkDialog(
    dataDir: String,
    profileId: String,
    isSetupComplete: Boolean,
    request: RemoteLinkRequest,
    onSaved: () -> Unit,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val client = remember(dataDir, profileId) { RemoteLinkClient(dataDir, profileId) }
    var subpath by remember(request.id) { mutableStateOf("") }
    var data by remember(request.id, subpath) { mutableStateOf<RemoteLinkViewData?>(null) }
    var loading by remember(request.id, subpath) { mutableStateOf(true) }
    var loadError by remember(request.id, subpath) { mutableStateOf("") }
    var busyLabel by remember { mutableStateOf<String?>(null) }
    var statusMessage by remember { mutableStateOf("") }
    var actionError by remember { mutableStateOf("") }

    val browserUrl = data?.webUrl?.takeIf { it.isNotBlank() } ?: request.link

    LaunchedEffect(client, request.id, subpath) {
        loading = true
        loadError = ""
        actionError = ""
        try {
            data = withContext(Dispatchers.IO) { client.inspect(request.link, subpath) }
        } catch (error: Exception) {
            loadError = error.localizedMessage ?: "Could not open link"
        } finally {
            loading = false
        }
    }

    fun openFile(fileSubpath: String, fileName: String) {
        scope.launch {
            busyLabel = "Downloading $fileName…"
            actionError = ""
            try {
                val safeName = fileName.replace('/', '_').ifBlank { "file" }
                val previewDir = File(File(context.cacheDir, "remote-preview"), UUID.randomUUID().toString())
                previewDir.mkdirs()
                val outFile = File(previewDir, safeName)
                val res = withContext(Dispatchers.IO) {
                    client.readFile(request.link, fileSubpath, outFile.absolutePath)
                }
                val contentUri = FileProvider.getUriForFile(
                    context,
                    "${BuildConfig.APPLICATION_ID}.fileprovider",
                    File(res.path),
                )
                val viewIntent = Intent(Intent.ACTION_VIEW)
                    .setDataAndType(contentUri, res.mimeType)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                context.startActivity(Intent.createChooser(viewIntent, res.name))
            } catch (error: Exception) {
                actionError = error.localizedMessage ?: "Could not open file"
            } finally {
                busyLabel = null
            }
        }
    }

    fun saveToDrive() {
        scope.launch {
            busyLabel = "Saving to Drive…"
            actionError = ""
            statusMessage = ""
            try {
                val saved = withContext(Dispatchers.IO) { client.save(request.link, subpath) }
                statusMessage = "Saved to My Drive as “${saved.path}”"
                onSaved()
            } catch (error: Exception) {
                actionError = error.localizedMessage ?: "Could not save to Drive"
            } finally {
                busyLabel = null
            }
        }
    }

    val navigateUp = {
        if (subpath.isNotEmpty()) {
            subpath = subpath.substringBeforeLast('/', "")
        } else {
            onDismiss()
        }
    }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        BackHandler(onBack = navigateUp)
        Surface(Modifier.fillMaxSize().testTag("remoteLinkDialog")) {
            Column(Modifier.fillMaxSize()) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(onClick = navigateUp) {
                        Icon(painterResource(R.drawable.ic_back), if (subpath.isEmpty()) "Close" else "Back")
                    }
                    Text(
                        text = data?.title?.ifBlank { null }
                            ?: subpath.substringAfterLast('/').ifBlank { null }
                            ?: request.displayName.ifBlank { "Shared link" },
                        style = MaterialTheme.typography.titleLarge,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f).padding(horizontal = 4.dp),
                    )
                    if (isSetupComplete && data != null) {
                        TextButton(
                            onClick = ::saveToDrive,
                            enabled = busyLabel == null,
                            modifier = Modifier.testTag("remoteLinkToolbarSave"),
                        ) { Text("Save") }
                    }
                    IconButton(
                        onClick = { openInExternalBrowser(context, browserUrl) },
                        modifier = Modifier.testTag("remoteLinkOpenInBrowser"),
                    ) {
                        Icon(painterResource(R.drawable.ic_open_in_browser), "Open in browser")
                    }
                }
                HorizontalDivider()

                if (loading || busyLabel != null) {
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                    busyLabel?.let {
                        Text(it, Modifier.padding(horizontal = 16.dp, vertical = 6.dp), style = MaterialTheme.typography.bodySmall, color = Muted)
                    }
                }
                if (statusMessage.isNotBlank()) {
                    Text(statusMessage, Modifier.padding(horizontal = 16.dp, vertical = 6.dp), style = MaterialTheme.typography.bodySmall, color = Teal)
                }
                if (actionError.isNotBlank()) Notice(actionError)

                val loaded = data
                when {
                    loading && loaded == null -> {
                        Column(
                            Modifier.fillMaxSize().padding(24.dp),
                            verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Text("Opening in Iris Drive…", color = Muted)
                            OutlinedButton(onClick = { openInExternalBrowser(context, browserUrl) }) {
                                Text("Open in browser")
                            }
                        }
                    }

                    loadError.isNotBlank() && loaded == null -> {
                        Column(
                            Modifier.fillMaxSize().padding(24.dp),
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Notice(loadError)
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                OutlinedButton(onClick = {
                                    openInExternalBrowser(context, browserUrl)
                                }) { Text("Open in browser") }
                            }
                        }
                    }

                    loaded != null && loaded.isDirectory -> {
                        if (loaded.isDocument) {
                            Row(
                                Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Text(
                                    "Iris document — open in browser to view or edit.",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = Muted,
                                    modifier = Modifier.weight(1f),
                                )
                                OutlinedButton(onClick = { openInExternalBrowser(context, browserUrl) }) {
                                    Text("Browser")
                                }
                            }
                            HorizontalDivider()
                        }
                        if (loaded.entries.isEmpty()) {
                            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                Text("This folder is empty", color = Muted)
                            }
                        } else {
                            LazyColumn(Modifier.weight(1f)) {
                                items(loaded.entries, key = { it.subpath }) { entry ->
                                    ListItem(
                                        modifier = Modifier.clickable(enabled = busyLabel == null) {
                                            if (entry.isDirectory) {
                                                subpath = entry.subpath
                                            } else {
                                                openFile(entry.subpath, entry.name)
                                            }
                                        },
                                        leadingContent = {
                                            Icon(
                                                painterResource(if (entry.isDirectory) R.drawable.ic_folder else R.drawable.ic_file),
                                                null,
                                                tint = Teal,
                                            )
                                        },
                                        headlineContent = { Text(entry.name, maxLines = 2, overflow = TextOverflow.Ellipsis) },
                                        trailingContent = {
                                            if (!entry.isDirectory) Text(byteString(entry.size), color = Muted)
                                        },
                                    )
                                }
                            }
                        }
                    }

                    loaded != null -> {
                        Column(
                            Modifier.fillMaxSize().padding(24.dp),
                            verticalArrangement = Arrangement.spacedBy(14.dp),
                        ) {
                            Text(loaded.title, style = MaterialTheme.typography.headlineSmall)
                            Text(byteString(loaded.size), color = Muted)
                            Button(
                                onClick = { openFile(subpath, loaded.title) },
                                enabled = busyLabel == null,
                                modifier = Modifier.fillMaxWidth(),
                            ) { Text("Open file") }
                            if (isSetupComplete) {
                                OutlinedButton(
                                    onClick = ::saveToDrive,
                                    enabled = busyLabel == null,
                                    modifier = Modifier.fillMaxWidth(),
                                ) { Text("Save to Drive") }
                            }
                            OutlinedButton(
                                onClick = { openInExternalBrowser(context, browserUrl) },
                                modifier = Modifier.fillMaxWidth(),
                            ) { Text("Open in browser") }
                        }
                    }
                }
            }
        }
    }
}
