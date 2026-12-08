package to.iris.drive.app

import android.content.Intent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import to.iris.drive.app.core.NativeCore

internal data class DriveShareMemberInfo(
    val profileId: String,
    val displayName: String,
    val npub: String,
    val role: String,
    val roleLabel: String,
    val isSelf: Boolean,
    val canChangeRole: Boolean,
    val canRevoke: Boolean,
)

internal data class DriveShareLinkContributorInfo(
    val profileId: String,
    val displayName: String,
    val npub: String,
)

internal data class DriveShareSearchContact(
    val pubkey: String,
    val npub: String,
    val displayName: String,
    val nip05: String?,
    val followDistance: Int?,
    val followedByFriends: Int,
) {
    val subtitle: String
        get() = when {
            followDistance == 1 -> "You follow them"
            followedByFriends > 0 ->
                if (followedByFriends == 1) "Followed by 1 friend"
                else "Followed by $followedByFriends friends"
            !nip05.isNullOrBlank() -> nip05
            npub.length > 18 -> "${npub.take(12)}…${npub.takeLast(6)}"
            else -> npub
        }
}

internal data class DriveItemShareInfo(
    val path: String,
    val displayName: String,
    val isDir: Boolean,
    val isDocument: Boolean,
    val access: String,
    val accessLabel: String,
    val accessDetail: String,
    val canSharePeople: Boolean,
    val shareId: String?,
    val canAdmin: Boolean,
    val joinLinkEditor: String?,
    val joinLinkReader: String?,
    val joinLinkCommenter: String?,
    val members: List<DriveShareMemberInfo>,
    val linkContributors: List<DriveShareLinkContributorInfo>,
    val canSetLinkAccess: Boolean,
    val linkAccess: String,
    val linkUrl: String?,
    val effectiveLinkAccess: String,
    val effectiveLinkUrl: String?,
    val inheritedFromPath: String?,
    val copyLink: String,
)

internal class DriveShareClient(val directory: String, val profileId: String) {
    fun info(path: String): DriveItemShareInfo =
        parseInfo(checked(NativeCore.browserShareInfoJson(directory, profileId, path)))

    fun createJoinLink(path: String, role: String): Pair<String, DriveItemShareInfo> {
        val obj = checked(NativeCore.browserShareCreateJoinLinkJson(directory, profileId, path, role))
        return obj.optString("url") to parseInfo(obj.getJSONObject("share_info"))
    }

    fun removeJoinLink(path: String, role: String, keepContributors: List<String> = emptyList()): DriveItemShareInfo =
        parseInfo(
            checked(
                if (keepContributors.isEmpty()) {
                    NativeCore.browserShareRemoveJoinLinkJson(directory, profileId, path, role)
                } else {
                    NativeCore.browserShareRemoveJoinLinkKeepingJson(
                        directory,
                        profileId,
                        path,
                        role,
                        JSONArray(keepContributors).toString(),
                    )
                },
            ).getJSONObject("share_info"),
        )

    fun promoteLinkContributor(path: String, contributorProfileId: String): DriveItemShareInfo =
        parseInfo(
            checked(
                NativeCore.browserSharePromoteLinkContributorJson(directory, profileId, path, contributorProfileId),
            ).getJSONObject("share_info"),
        )

    fun addPerson(path: String, pubkey: String, role: String, displayName: String = ""): DriveItemShareInfo =
        parseInfo(
            checked(NativeCore.browserShareAddPersonJson(directory, profileId, path, pubkey, role, displayName))
                .getJSONObject("share_info"),
        )

    fun searchPeople(query: String, limit: Int = 6): List<DriveShareSearchContact> {
        val obj = checked(NativeCore.searchSharePeopleJson(directory, query, limit))
        val array = obj.optJSONArray("contacts") ?: return emptyList()
        return List(array.length()) { index ->
            val item = array.getJSONObject(index)
            DriveShareSearchContact(
                pubkey = item.optString("pubkey"),
                npub = item.optString("npub"),
                displayName = item.optString("display_name"),
                nip05 = if (item.has("nip05") && !item.isNull("nip05")) item.optString("nip05") else null,
                followDistance = if (item.has("follow_distance") && !item.isNull("follow_distance")) {
                    item.optInt("follow_distance")
                } else {
                    null
                },
                followedByFriends = item.optInt("followed_by_friends", 0),
            )
        }
    }

    fun setMemberRole(path: String, memberProfileId: String, role: String): DriveItemShareInfo =
        parseInfo(
            checked(NativeCore.browserShareSetMemberRoleJson(directory, profileId, path, memberProfileId, role))
                .getJSONObject("share_info"),
        )

    fun removeMember(path: String, memberProfileId: String): DriveItemShareInfo =
        parseInfo(
            checked(NativeCore.browserShareRemoveMemberJson(directory, profileId, path, memberProfileId))
                .getJSONObject("share_info"),
        )

    fun setLinkAccess(path: String, access: String): DriveItemShareInfo =
        parseInfo(
            checked(NativeCore.browserShareSetLinkAccessJson(directory, profileId, path, access))
                .getJSONObject("share_info"),
        )

    fun publishCopyLink(path: String): String =
        checked(NativeCore.browserSharePublishCopyLinkJson(directory, profileId, path)).getString("url")

    private fun checked(text: String): JSONObject = JSONObject(text).also {
        val error = it.optString("error")
        if (error.isNotBlank()) throw IOException(error)
    }

    private fun optNullable(obj: JSONObject, key: String): String? =
        if (obj.isNull(key)) null else obj.optString(key).takeIf { it.isNotBlank() }

    private fun parseInfo(obj: JSONObject): DriveItemShareInfo {
        val membersJson = obj.optJSONArray("members")
        val members = buildList {
            if (membersJson != null) {
                for (i in 0 until membersJson.length()) {
                    val m = membersJson.getJSONObject(i)
                    add(
                        DriveShareMemberInfo(
                            profileId = m.getString("profile_id"),
                            displayName = m.optString("display_name", "Someone"),
                            npub = m.optString("npub"),
                            role = m.optString("role", "reader"),
                            roleLabel = m.optString("role_label", "Viewer"),
                            isSelf = m.optBoolean("is_self"),
                            canChangeRole = m.optBoolean("can_change_role"),
                            canRevoke = m.optBoolean("can_revoke"),
                        ),
                    )
                }
            }
        }
        val contributorsJson = obj.optJSONArray("link_contributors")
        val linkContributors = buildList {
            if (contributorsJson != null) {
                for (i in 0 until contributorsJson.length()) {
                    val c = contributorsJson.getJSONObject(i)
                    add(
                        DriveShareLinkContributorInfo(
                            profileId = c.getString("profile_id"),
                            displayName = c.optString("display_name", "Someone"),
                            npub = c.optString("npub"),
                        ),
                    )
                }
            }
        }
        return DriveItemShareInfo(
            path = obj.getString("path"),
            displayName = obj.optString("display_name"),
            isDir = obj.optBoolean("is_dir"),
            isDocument = obj.optBoolean("is_document"),
            access = obj.optString("access", "private"),
            accessLabel = obj.optString("access_label", "Private"),
            accessDetail = obj.optString("access_detail"),
            canSharePeople = obj.optBoolean("can_share_people"),
            shareId = optNullable(obj, "share_id"),
            canAdmin = obj.optBoolean("can_admin"),
            joinLinkEditor = optNullable(obj, "join_link_editor"),
            joinLinkReader = optNullable(obj, "join_link_reader"),
            joinLinkCommenter = optNullable(obj, "join_link_commenter"),
            members = members,
            linkContributors = linkContributors,
            canSetLinkAccess = obj.optBoolean("can_set_link_access"),
            linkAccess = obj.optString("link_access", "off"),
            linkUrl = optNullable(obj, "link_url"),
            effectiveLinkAccess = obj.optString("effective_link_access", "off"),
            effectiveLinkUrl = optNullable(obj, "effective_link_url"),
            inheritedFromPath = optNullable(obj, "inherited_from_path"),
            copyLink = obj.optString("copy_link"),
        )
    }
}

@Composable
internal fun DriveItemShareDialog(
    dataDir: String,
    profileId: String,
    path: String,
    onCopyText: (String, String) -> Unit,
    onChanged: () -> Unit,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val client = remember(dataDir, profileId) { DriveShareClient(dataDir, profileId) }
    var info by remember(path) { mutableStateOf<DriveItemShareInfo?>(null) }
    var loading by remember(path) { mutableStateOf(true) }
    var busyLabel by remember { mutableStateOf<String?>(null) }
    var errorMessage by remember { mutableStateOf("") }
    var statusMessage by remember { mutableStateOf("") }
    var copyTab by remember(path) { mutableStateOf(false) }
    var joinRole by remember(path) { mutableStateOf("reader") }
    var personKey by remember(path) { mutableStateOf("") }
    var personRole by remember(path) { mutableStateOf("editor") }
    var personSuggestions by remember(path) { mutableStateOf<List<DriveShareSearchContact>>(emptyList()) }
    var searchingPeople by remember(path) { mutableStateOf(false) }
    var confirmPublic by remember { mutableStateOf(false) }
    var confirmRemoveEditLink by remember { mutableStateOf(false) }
    var publishedCopyUrl by remember(path) { mutableStateOf<String?>(null) }

    fun shareText(url: String) {
        val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, url)
        context.startActivity(Intent.createChooser(send, "Share link"))
    }

    fun runAction(label: String, onSuccess: (DriveItemShareInfo) -> Unit = {}, work: () -> DriveItemShareInfo) {
        scope.launch {
            busyLabel = label
            errorMessage = ""
            statusMessage = ""
            try {
                val updated = withContext(Dispatchers.IO) { work() }
                info = updated
                onSuccess(updated)
                onChanged()
            } catch (error: Exception) {
                errorMessage = error.localizedMessage ?: "Action failed"
            } finally {
                busyLabel = null
            }
        }
    }

    LaunchedEffect(client, path) {
        loading = true
        errorMessage = ""
        try {
            info = withContext(Dispatchers.IO) { client.info(path) }
        } catch (error: Exception) {
            errorMessage = error.localizedMessage ?: "Could not load sharing options"
        } finally {
            loading = false
        }
    }

    LaunchedEffect(client, personKey) {
        val trimmed = personKey.trim()
        if (trimmed.isEmpty()) {
            personSuggestions = emptyList()
            searchingPeople = false
            return@LaunchedEffect
        }
        searchingPeople = true
        delay(200)
        val found = try {
            withContext(Dispatchers.IO) { client.searchPeople(trimmed, 6) }
        } catch (_: Exception) {
            emptyList()
        }
        searchingPeople = false
        personSuggestions = found
    }

    if (confirmRemoveEditLink) {
        val contributors = info?.linkContributors.orEmpty()
        val names = contributors.joinToString(", ") { it.displayName }
        AlertDialog(
            onDismissRequest = { confirmRemoveEditLink = false },
            title = { Text("Remove edit link?") },
            text = {
                Text(
                    "$names edited via this link. Keep them as permanent editors after removing the link?",
                    color = Muted,
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    confirmRemoveEditLink = false
                    runAction("Removing link…", onSuccess = {
                        statusMessage = "Link removed; editors kept"
                    }) { client.removeJoinLink(path, "editor", contributors.map { it.profileId }) }
                }) { Text("Keep as editors") }
            },
            dismissButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = { confirmRemoveEditLink = false }) { Text("Cancel") }
                    TextButton(onClick = {
                        confirmRemoveEditLink = false
                        runAction("Removing link…", onSuccess = {
                            statusMessage = "Link removed"
                        }) { client.removeJoinLink(path, "editor") }
                    }) { Text("Remove only", color = Danger) }
                }
            },
        )
    }

    if (confirmPublic) {
        AlertDialog(
            onDismissRequest = { confirmPublic = false },
            title = { Text("Make public?") },
            text = { Text("Anyone can find and open this item without a secret link.", color = Muted) },
            confirmButton = {
                TextButton(onClick = {
                    confirmPublic = false
                    runAction("Publishing link…", onSuccess = { updated ->
                        updated.linkUrl?.let {
                            onCopyText("Link", it)
                            statusMessage = "Public link ready and copied"
                        }
                    }) { client.setLinkAccess(path, "public") }
                }) { Text("Make public") }
            },
            dismissButton = { TextButton(onClick = { confirmPublic = false }) { Text("Cancel") } },
        )
    }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(
            modifier = Modifier.fillMaxWidth().padding(16.dp).testTag("itemShareDialog"),
            shape = RoundedCornerShape(20.dp),
            tonalElevation = 6.dp,
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(20.dp).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        text = info?.let { "Share “${it.displayName}”" } ?: "Share",
                        style = MaterialTheme.typography.titleLarge,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = onDismiss) { Text("Done") }
                }

                if (loading || busyLabel != null) {
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                    busyLabel?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = Muted) }
                }
                if (errorMessage.isNotBlank()) Notice(errorMessage)
                if (statusMessage.isNotBlank()) {
                    Text(statusMessage, style = MaterialTheme.typography.bodySmall, color = Teal)
                }

                val loaded = info
                if (loaded != null) {
                    if (loaded.canSharePeople) {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (!copyTab) {
                                Button(onClick = {}, modifier = Modifier.weight(1f).testTag("shareTabPeople")) { Text("Share") }
                                OutlinedButton(onClick = { copyTab = true }, modifier = Modifier.weight(1f).testTag("shareTabCopy")) { Text("Read-only copy") }
                            } else {
                                OutlinedButton(onClick = { copyTab = false }, modifier = Modifier.weight(1f).testTag("shareTabPeople")) { Text("Share") }
                                Button(onClick = {}, modifier = Modifier.weight(1f).testTag("shareTabCopy")) { Text("Read-only copy") }
                            }
                        }
                    }

                    if (!copyTab || !loaded.canSharePeople) {
                        if (loaded.canSharePeople && loaded.canAdmin) {
                            Text("Share by link", fontWeight = FontWeight.SemiBold)
                            if (loaded.path.endsWith(".irisform", ignoreCase = true)) {
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Button(onClick = { joinRole = "reader" }) { Text("Respond") }
                                    TextButton(onClick = { joinRole = "editor" }) { Text("Form collaborators") }
                                }
                                Text(if (joinRole == "editor") "Edit form link" else "Response link", style = MaterialTheme.typography.bodySmall)
                            } else Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                buildList {
                        val item = loaded.path.lowercase()
                        add("reader" to "View")
                        if (listOf(".irisdoc", ".irissheet", ".irisslides").any { item.endsWith(it) }) add("commenter" to "Comment")
                        add("editor" to "Edit")
                    }.forEach { (value, label) ->
                                    if (joinRole == value) {
                                        Button(onClick = {}, enabled = busyLabel == null) { Text(label) }
                                    } else {
                                        OutlinedButton(onClick = { joinRole = value }, enabled = busyLabel == null) { Text(label) }
                                    }
                                }
                            }
                            val activeJoin = when(joinRole) { "editor" -> loaded.joinLinkEditor; "commenter" -> loaded.joinLinkCommenter; else -> loaded.joinLinkReader }
                            if (activeJoin != null) {
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Button(onClick = { shareText(activeJoin) }, enabled = busyLabel == null) { Text("Send link") }
                                    OutlinedButton(onClick = {
                                        onCopyText("Invite link", activeJoin)
                                        statusMessage = "Invite link copied"
                                    }, enabled = busyLabel == null) { Text("Copy link") }
                                }
                            } else {
                                Button(
                                    onClick = {
                                        scope.launch {
                                            busyLabel = "Creating invite link…"
                                            errorMessage = ""
                                            try {
                                                val (url, updated) = withContext(Dispatchers.IO) {
                                                    client.createJoinLink(path, joinRole)
                                                }
                                                info = updated
                                                if (url.isNotBlank()) {
                                                    onCopyText("Invite link", url)
                                                    statusMessage = "Invite link created and copied"
                                                }
                                                onChanged()
                                            } catch (error: Exception) {
                                                errorMessage = error.localizedMessage ?: "Failed to create invite link"
                                            } finally {
                                                busyLabel = null
                                            }
                                        }
                                    },
                                    enabled = busyLabel == null,
                                    modifier = Modifier.testTag("itemShareCreateJoinLink"),
                                ) { Text("Create link") }
                            }
                            if (activeJoin != null) {
                                TextButton(
                                    onClick = {
                                        if (joinRole == "editor" && loaded.linkContributors.isNotEmpty()) {
                                            confirmRemoveEditLink = true
                                        } else {
                                            runAction("Removing link…", onSuccess = {
                                                statusMessage = "Link removed"
                                            }) { client.removeJoinLink(path, joinRole) }
                                        }
                                    },
                                    enabled = busyLabel == null,
                                ) { Text("Remove link", color = Danger) }
                            }

                            HorizontalDivider()
                            Text("Add person", fontWeight = FontWeight.SemiBold)
                            OutlinedTextField(
                                value = personKey,
                                onValueChange = { personKey = it },
                                label = { Text("Search name, nip05, or npub1…") },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth().testTag("itemShareAddPersonInput"),
                            )
                            if (searchingPeople && personSuggestions.isEmpty()) {
                                Text(
                                    "Searching Nostr social graph…",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = Muted,
                                )
                            }
                            if (personSuggestions.isNotEmpty()) {
                                Surface(
                                    shape = RoundedCornerShape(10.dp),
                                    tonalElevation = 1.dp,
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Column {
                                        personSuggestions.forEachIndexed { index, contact ->
                                            Row(
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .clickable(enabled = busyLabel == null) {
                                                        runAction("Adding ${contact.displayName}…", onSuccess = {
                                                            personKey = ""
                                                            personSuggestions = emptyList()
                                                            statusMessage = "Added ${contact.displayName}"
                                                        }) {
                                                            client.addPerson(
                                                                path,
                                                                contact.npub,
                                                                personRole,
                                                                contact.displayName,
                                                            )
                                                        }
                                                    }
                                                    .padding(horizontal = 12.dp, vertical = 8.dp),
                                                verticalAlignment = Alignment.CenterVertically,
                                            ) {
                                                Column(Modifier.weight(1f)) {
                                                    Text(
                                                        contact.displayName,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                    )
                                                    Text(
                                                        contact.subtitle,
                                                        style = MaterialTheme.typography.bodySmall,
                                                        color = Muted,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                    )
                                                }
                                                Text(
                                                    "Add",
                                                    style = MaterialTheme.typography.labelMedium,
                                                    color = MaterialTheme.colorScheme.primary,
                                                )
                                            }
                                            if (index < personSuggestions.lastIndex) {
                                                HorizontalDivider()
                                            }
                                        }
                                    }
                                }
                            }
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                listOf("reader" to "View", "editor" to "Edit", "admin" to "Admin").forEach { (value, label) ->
                                    if (personRole == value) {
                                        Button(onClick = {}, enabled = busyLabel == null) { Text(label) }
                                    } else {
                                        OutlinedButton(onClick = { personRole = value }, enabled = busyLabel == null) { Text(label) }
                                    }
                                }
                            }
                            Button(
                                onClick = {
                                    val key = personKey.trim()
                                    runAction("Adding person…", onSuccess = {
                                        personKey = ""
                                        personSuggestions = emptyList()
                                        statusMessage = "Person added"
                                    }) { client.addPerson(path, key, personRole) }
                                },
                                enabled = personKey.isNotBlank() && busyLabel == null,
                                modifier = Modifier.testTag("itemShareAddPersonButton"),
                            ) { Text("Add person") }
                        }

                        if (loaded.canAdmin && loaded.linkContributors.isNotEmpty()) {
                            HorizontalDivider()
                            Text("Edited via link", fontWeight = FontWeight.SemiBold)
                            loaded.linkContributors.forEach { contributor ->
                                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                    Column(Modifier.weight(1f)) {
                                        Text(contributor.displayName)
                                        if (contributor.npub.isNotBlank()) {
                                            Text(
                                                contributor.npub.take(14) + "…",
                                                style = MaterialTheme.typography.bodySmall,
                                                color = Muted,
                                            )
                                        }
                                    }
                                    OutlinedButton(
                                        onClick = {
                                            runAction("Adding editor…", onSuccess = {
                                                statusMessage = "${contributor.displayName} is now an editor"
                                            }) { client.promoteLinkContributor(path, contributor.profileId) }
                                        },
                                        enabled = busyLabel == null,
                                    ) { Text("Make editor") }
                                }
                            }
                        }

                        if (loaded.members.isNotEmpty()) {
                            HorizontalDivider()
                            Text("People with access", fontWeight = FontWeight.SemiBold)
                            loaded.members.forEach { member ->
                                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                    Column(Modifier.weight(1f)) {
                                        Text(if (member.isSelf) "${member.displayName} (You)" else member.displayName)
                                        if (member.npub.isNotBlank()) {
                                            Text(
                                                member.npub.take(14) + "…",
                                                style = MaterialTheme.typography.bodySmall,
                                                color = Muted,
                                            )
                                        }
                                    }
                                    if (member.canChangeRole) {
                                        var menuOpen by remember { mutableStateOf(false) }
                                        Box {
                                            TextButton(onClick = { menuOpen = true }, enabled = busyLabel == null) {
                                                Text(member.roleLabel)
                                            }
                                            DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                                                listOf("reader" to "View", "editor" to "Edit", "admin" to "Admin").forEach { (r, label) ->
                                                    DropdownMenuItem(text = { Text(label) }, onClick = {
                                                        menuOpen = false
                                                        runAction("Updating role…") {
                                                            client.setMemberRole(path, member.profileId, r)
                                                        }
                                                    })
                                                }
                                                if (member.canRevoke) {
                                                    DropdownMenuItem(text = { Text("Remove", color = Danger) }, onClick = {
                                                        menuOpen = false
                                                        runAction("Removing person…") {
                                                            client.removeMember(path, member.profileId)
                                                        }
                                                    })
                                                }
                                            }
                                        }
                                    } else {
                                        Text(member.roleLabel, color = Muted, style = MaterialTheme.typography.bodySmall)
                                    }
                                }
                            }
                        }

                        HorizontalDivider()
                        Text("General access", fontWeight = FontWeight.SemiBold)
                        if (loaded.canSetLinkAccess) {
                            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                listOf("off" to "Restricted", "link" to "With link", "public" to "Public").forEach { (value, label) ->
                                    val selected = loaded.linkAccess == value
                                    val onClick = {
                                        if (!selected) {
                                            if (value == "public") {
                                                confirmPublic = true
                                            } else {
                                                runAction(
                                                    if (value == "off") "Turning link off…" else "Publishing link…",
                                                    onSuccess = { updated ->
                                                        if (value != "off") {
                                                            updated.linkUrl?.let {
                                                                onCopyText("Link", it)
                                                                statusMessage = "Link ready and copied"
                                                            }
                                                        } else {
                                                            statusMessage = "Link turned off"
                                                        }
                                                    },
                                                ) { client.setLinkAccess(path, value) }
                                            }
                                        }
                                    }
                                    if (selected) {
                                        Button(onClick = onClick, enabled = busyLabel == null, modifier = Modifier.testTag("generalAccess_$value")) { Text(label) }
                                    } else {
                                        OutlinedButton(onClick = onClick, enabled = busyLabel == null, modifier = Modifier.testTag("generalAccess_$value")) { Text(label) }
                                    }
                                }
                            }
                        } else {
                            Text(loaded.accessLabel, color = Muted)
                        }
                        if (loaded.inheritedFromPath != null && loaded.linkAccess == "off") {
                            Text("Opened through “${loaded.inheritedFromPath}”", style = MaterialTheme.typography.bodySmall, color = Muted)
                        }
                        Text(loaded.accessDetail, style = MaterialTheme.typography.bodySmall, color = Muted)
                        if (loaded.canSetLinkAccess && loaded.linkAccess != "off") {
                            TextButton(onClick = {
                                runAction("Removing link…", onSuccess = { statusMessage = "Link removed" }) {
                                    client.setLinkAccess(path, "off")
                                }
                            }, enabled = busyLabel == null) { Text("Remove link", color = Danger) }
                        }
                        val activeLinkUrl = loaded.linkUrl ?: loaded.effectiveLinkUrl
                        if (!activeLinkUrl.isNullOrBlank()) {
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Button(onClick = { shareText(activeLinkUrl) }, enabled = busyLabel == null) { Text("Share link") }
                                OutlinedButton(onClick = {
                                    onCopyText("Link", activeLinkUrl)
                                    statusMessage = "Link copied"
                                }, enabled = busyLabel == null) { Text("Copy link") }
                            }
                        }
                    }

                    if (copyTab || !loaded.canSharePeople) {
                        HorizontalDivider()
                        Text("Read-only copy", fontWeight = FontWeight.SemiBold)
                        Text(
                            "Creates a fixed snapshot link anyone can view without signing in. Future edits won't change it.",
                            style = MaterialTheme.typography.bodySmall,
                            color = Muted,
                        )
                        val readyCopy = publishedCopyUrl
                        if (readyCopy != null) {
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Button(onClick = { shareText(readyCopy) }, enabled = busyLabel == null) { Text("Send copy link") }
                                OutlinedButton(onClick = {
                                    onCopyText("Read-only link", readyCopy)
                                    statusMessage = "Read-only link copied"
                                }, enabled = busyLabel == null) { Text("Copy link") }
                            }
                        } else {
                            Button(
                                onClick = {
                                    scope.launch {
                                        busyLabel = "Uploading snapshot…"
                                        errorMessage = ""
                                        try {
                                            val url = withContext(Dispatchers.IO) { client.publishCopyLink(path) }
                                            publishedCopyUrl = url
                                            onCopyText("Read-only link", url)
                                            statusMessage = "Read-only link copied"
                                        } catch (error: Exception) {
                                            errorMessage = error.localizedMessage ?: "Failed to create copy link"
                                        } finally {
                                            busyLabel = null
                                        }
                                    }
                                },
                                enabled = busyLabel == null,
                                modifier = Modifier.testTag("copyLinkPublish"),
                            ) { Text("Create & copy read-only link") }
                        }
                    }
                    Spacer(Modifier.height(4.dp))
                }
            }
        }
    }
}
