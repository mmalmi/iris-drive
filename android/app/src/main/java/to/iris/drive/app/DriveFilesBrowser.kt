package to.iris.drive.app

import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import to.iris.drive.app.core.AppState

@Composable
internal fun DriveFilesBrowser(
    padding: PaddingValues,
    state: AppState,
    onDetails: () -> Unit,
    onCopyText: (String, String) -> Unit = { _, _ -> },
) {
    val profile = requireNotNull(state.profile).profileId
    val context = LocalContext.current
    val activity = LocalActivity.current as ComponentActivity
    val scope = rememberCoroutineScope()
    val store = remember(state.paths.dataDir, profile) { DriveFileStore(state.paths.dataDir, profile) }
    val shareClient = remember(state.paths.dataDir, profile) { DriveShareClient(state.paths.dataDir, profile) }
    val transfers = remember(activity, store) {
        ViewModelProvider(activity)["drive-files:${store.directory}:$profile", DriveFileTransfers::class.java]
    }
    val transfer by transfers.state.collectAsStateWithLifecycle()
    val networkChanges = remember(context) { driveNetworkChanges(context.applicationContext) }
    val initiallyOnline = remember(context) { isDriveNetworkAvailable(context) }
    val online by networkChanges.collectAsStateWithLifecycle(initialValue = initiallyOnline)
    var folder by rememberSaveable { mutableStateOf("") }
    var pickerFolder by rememberSaveable { mutableStateOf<String?>(null) }
    var createIn by rememberSaveable { mutableStateOf<String?>(null) }
    var shareTargetPath by rememberSaveable { mutableStateOf<String?>(null) }
    var newMenu by remember { mutableStateOf(false) }
    var refresh by remember { mutableIntStateOf(0) }
    var listing by remember(folder) { mutableStateOf<DriveListing?>(null) }
    var listError by remember(folder) { mutableStateOf("") }
    var openError by remember(folder) { mutableStateOf("") }
    var copyStatus by remember(folder) { mutableStateOf("") }
    var syncMessage by remember { mutableStateOf("") }
    var canRetrySync by remember { mutableStateOf(false) }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        val destination = pickerFolder
        pickerFolder = null
        if (uri != null && destination != null) {
            transfers.save("Opening file") { report -> store.import(context.applicationContext, destination, uri, report) }
        }
    }

    LaunchedEffect(store, folder, state.providerChangeKey, transfer.revision, refresh) {
        listError = ""
        try {
            listing = withContext(Dispatchers.IO) { store.list(folder) }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            listError = error.localizedMessage ?: "Could not load folder"
        }
    }
    LaunchedEffect(store, transfer.revision, online, state.sync.running, refresh) {
        syncMessage = ""
        canRetrySync = false
        if (store.directory.isBlank()) return@LaunchedEffect
        try {
            val probe = withContext(Dispatchers.IO) { DriveFilePublication.publish(store.directory, profile, false) }
            if (!probe.getBoolean("pending")) return@LaunchedEffect
            syncMessage = when {
                probe.optString("error").isNotBlank() -> probe.getString("error")
                probe.optBoolean("paused") || !state.sync.running -> "Saved on this device · Sync paused"
                !online -> "Saved on this device · Waiting for a connection"
                else -> {
                    syncMessage = "Syncing saved changes…"
                    val result = withContext(Dispatchers.IO) { DriveFilePublication.publish(store.directory, profile, true) }
                    when {
                        result.optBoolean("ok") -> ""
                        result.optBoolean("paused") -> "Saved on this device · Sync paused"
                        result.optString("error").isNotBlank() -> "Saved on this device · ${result.getString("error")}"
                        else -> "Saved on this device · Waiting to sync"
                    }
                }
            }
            canRetrySync = syncMessage.isNotEmpty() && online && state.sync.running && !probe.optBoolean("paused")
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            syncMessage = error.localizedMessage ?: "Could not check sync"
            canRetrySync = true
        }
    }

    val up = { folder = folder.substringBeforeLast('/', "") }
    BackHandler(enabled = folder.isNotEmpty(), onBack = up)
    Column(Modifier.fillMaxSize().padding(padding).testTag("driveContent")) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (folder.isNotEmpty()) {
                IconButton(onClick = up) { Icon(painterResource(R.drawable.ic_back), "Back") }
            }
            Text(folder.substringAfterLast('/').ifEmpty { "My Drive" }, Modifier.weight(1f).padding(start = 8.dp),
                maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleLarge)
            if (folder.isNotEmpty() && listing?.canShare == true) {
                IconButton(
                    onClick = { shareTargetPath = folder },
                    modifier = Modifier.testTag("shareCurrentFolder"),
                ) { Icon(painterResource(R.drawable.ic_share), "Share folder") }
            }
            Box {
                Button(onClick = { newMenu = true }, enabled = listing?.writable == true && listError.isBlank() && transfer.progress == null) {
                    Icon(painterResource(R.drawable.ic_add), null, Modifier.size(18.dp))
                    Text("New")
                }
                DropdownMenu(expanded = newMenu, onDismissRequest = { newMenu = false }) {
                    DropdownMenuItem(text = { Text("Upload file") }, onClick = {
                        newMenu = false
                        pickerFolder = folder
                        try {
                            picker.launch(arrayOf("*/*"))
                        } catch (error: android.content.ActivityNotFoundException) {
                            pickerFolder = null
                            openError = "No file picker is available"
                        }
                    })
                    DropdownMenuItem(text = { Text("Create folder") }, onClick = {
                        newMenu = false
                        createIn = folder
                    })
                }
            }
            IconButton(onClick = onDetails) { Icon(painterResource(R.drawable.ic_drive_details), "Drive details") }
        }
        if (!online) FileStatus("Offline")
        if (state.error.isNotBlank()) Notice(state.error)
        if (transfer.error.isNotBlank()) Notice(transfer.error)
        if (openError.isNotBlank()) Notice(openError)
        if (copyStatus.isNotBlank()) FileStatus(copyStatus)
        val progress = transfer.progress
        if (progress != null) {
            FileStatus(progress.label)
            if (progress.fraction == null) LinearProgressIndicator(Modifier.fillMaxWidth())
            else LinearProgressIndicator(progress = { progress.fraction }, modifier = Modifier.fillMaxWidth())
        } else if (syncMessage.isNotEmpty()) {
            FileStatus(syncMessage)
            if (canRetrySync) TextButton(onClick = { refresh++ }) { Text("Retry sync") }
        } else if (transfer.message.isNotEmpty()) {
            FileStatus(transfer.message)
        }
        if (listError.isNotEmpty()) {
            Notice(listError)
            TextButton(onClick = { refresh++ }) { Text("Retry") }
        }
        val loaded = listing
        if (loaded == null && listError.isEmpty()) {
            LinearProgressIndicator(Modifier.fillMaxWidth())
        } else if (loaded != null) {
            if (!loaded.writable) FileStatus("View only")
            if (loaded.entries.isEmpty() && listError.isEmpty()) {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { Text("This folder is empty", color = Muted) }
            } else {
                key(folder) {
                    LazyColumn(state = rememberLazyListState()) {
                        items(loaded.entries, key = { it.path }) { file ->
                            var itemMenu by remember(file.path) { mutableStateOf(false) }
                            val accessIconRes = when (file.access) {
                                "public" -> R.drawable.ic_public
                                "link" -> R.drawable.ic_link
                                "people" -> R.drawable.ic_shares
                                else -> null
                            }
                            ListItem(
                                modifier = Modifier.clickable {
                                    if (file.directory) {
                                        folder = file.path
                                    } else {
                                        try {
                                            context.startActivity(irisDriveViewFileIntent(file))
                                        } catch (_: android.content.ActivityNotFoundException) {
                                            openError = "No app can open ${file.name}"
                                        } catch (error: Exception) {
                                            openError = error.localizedMessage ?: "Could not open this file"
                                        }
                                    }
                                },
                                leadingContent = { Icon(painterResource(if (file.directory) R.drawable.ic_folder else R.drawable.ic_file), null, tint = Teal) },
                                headlineContent = { Text(file.name, maxLines = 2, overflow = TextOverflow.Ellipsis) },
                                supportingContent = if (!file.directory || accessIconRes != null) {
                                    {
                                        Row(verticalAlignment = Alignment.CenterVertically) {
                                            if (accessIconRes != null) {
                                                Icon(
                                                    painterResource(accessIconRes),
                                                    contentDescription = file.accessLabel,
                                                    modifier = Modifier.size(14.dp).padding(end = 4.dp),
                                                    tint = Muted,
                                                )
                                                Text(file.accessLabel, style = MaterialTheme.typography.bodySmall, color = Muted)
                                            }
                                            if (!file.directory) {
                                                val prefix = if (accessIconRes != null) " · " else ""
                                                Text("$prefix${byteString(file.size)}", style = MaterialTheme.typography.bodySmall, color = Muted)
                                            }
                                        }
                                    }
                                } else null,
                                trailingContent = {
                                    Box {
                                        IconButton(
                                            onClick = { itemMenu = true },
                                            modifier = Modifier.testTag("driveItemActions-${file.path}"),
                                        ) {
                                            Icon(painterResource(R.drawable.ic_more_vert), "Actions for ${file.name}")
                                        }
                                        DropdownMenu(expanded = itemMenu, onDismissRequest = { itemMenu = false }) {
                                            DropdownMenuItem(text = { Text("Share") }, onClick = {
                                                itemMenu = false
                                                shareTargetPath = file.path
                                            })
                                            DropdownMenuItem(text = { Text("Copy read-only link") }, onClick = {
                                                itemMenu = false
                                                openError = ""
                                                copyStatus = "Creating read-only link…"
                                                scope.launch {
                                                    try {
                                                        val url = withContext(Dispatchers.IO) {
                                                            shareClient.publishCopyLink(file.path)
                                                        }
                                                        onCopyText("Read-only link", url)
                                                        copyStatus = "Read-only link copied for ${file.name}"
                                                    } catch (error: Exception) {
                                                        copyStatus = ""
                                                        openError = error.localizedMessage ?: "Could not create copy link"
                                                    }
                                                }
                                            })
                                        }
                                    }
                                },
                            )
                        }
                    }
                }
            }
        }
    }
    createIn?.let { destination ->
        var name by rememberSaveable { mutableStateOf("") }
        AlertDialog(onDismissRequest = { createIn = null }, title = { Text("Create folder") },
            text = { OutlinedTextField(name, { name = it }, label = { Text("Folder name") }, singleLine = true) },
            confirmButton = {
                TextButton(enabled = name.isNotBlank() && transfer.progress == null, onClick = {
                    createIn = null
                    transfers.save("Creating folder") { store.add(destination, name.trim()) }
                }) { Text("Create") }
            },
            dismissButton = { TextButton(onClick = { createIn = null }) { Text("Cancel") } },
        )
    }
    shareTargetPath?.let { target ->
        DriveItemShareDialog(
            dataDir = store.directory,
            profileId = profile,
            path = target,
            onCopyText = onCopyText,
            onChanged = { refresh++ },
            onDismiss = { shareTargetPath = null },
        )
    }
}

@Composable
private fun FileStatus(text: String) {
    Text(text, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
        style = MaterialTheme.typography.bodySmall, color = Muted)
}
