package to.iris.drive.app

import android.content.Context
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.ActivityResultRegistryOwner
import androidx.activity.result.contract.ActivityResultContract
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.core.app.ActivityOptionsCompat
import androidx.core.content.FileProvider
import androidx.test.core.app.ApplicationProvider
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import to.iris.drive.app.core.AppState
import to.iris.drive.app.core.NativeActions
import to.iris.drive.app.core.NativeCore
import to.iris.drive.app.provider.IrisDriveDocumentStore

class DriveFilesBrowserTest {
    @get:Rule val compose = createComposeRule()
    @get:Rule val temporaryFolder = TemporaryFolder()

    @Test
    fun createsOpensAndUploadsIntoTheVisibleFolder() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val dir = temporaryFolder.newFolder()
        NativeCore.initializeAndroidContext(context)
        val handle = NativeCore.appNew(dir.absolutePath, "files-test")
        val state = try {
            NativeCore.dispatchJson(handle, NativeActions.createProfile("Files test"))
            NativeCore.dispatchJson(handle, """{"type":"replace_relays","urls":[]}""")
            NativeCore.dispatchJson(handle, """{"type":"replace_blossom_servers","urls":[]}""")
            NativeCore.dispatchJson(handle, NativeActions.stopSync())
            AppState.fromJson(NativeCore.stateJson(handle))
        } finally {
            NativeCore.appFree(handle)
        }
        assertEquals(dir.absolutePath, state.paths.dataDir)
        val bytes = "Picked from the Android file chooser".toByteArray()
        val source = File.createTempFile("picked-", ".txt", File(context.cacheDir, "updates").apply { mkdirs() })
        try {
            source.writeBytes(bytes)
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", source)
            val picker = object : ActivityResultRegistryOwner {
                override val activityResultRegistry = object : ActivityResultRegistry() {
                    override fun <I, O> onLaunch(requestCode: Int, contract: ActivityResultContract<I, O>, input: I, options: ActivityOptionsCompat?) {
                        assertTrue(contract is ActivityResultContracts.OpenDocument)
                        dispatchResult(requestCode, uri)
                    }
                }
            }
            compose.setContent {
                CompositionLocalProvider(LocalActivityResultRegistryOwner provides picker) {
                    IrisDriveTheme { DriveFilesBrowser(PaddingValues(), state, onDetails = {}) }
                }
            }
            waitForText("This folder is empty")
            compose.onNodeWithText("New").performClick()
            compose.onNodeWithText("Create folder").performClick()
            compose.onNodeWithText("Folder name").performTextInput("Projects")
            compose.onNodeWithText("Create").performClick()
            waitForText("Projects")
            compose.onNodeWithText("Projects").performClick()
            waitForText("This folder is empty")
            compose.onNodeWithText("New").performClick()
            compose.onNodeWithText("Upload file").performClick()
            waitForText(source.name)
            val store = IrisDriveDocumentStore(dir)
            val file = store.childDocuments(store.documentIdForFolder("Projects")).single()
            val read = store.readDocumentToTemp(file.documentId)
            try {
                assertArrayEquals(bytes, read.readBytes())
            } finally {
                read.delete()
            }
            compose.onNodeWithContentDescription("Back").performClick()
            waitForText("My Drive")
            compose.onNodeWithText(source.name).assertDoesNotExist()
            compose.onNodeWithText("Projects").assertIsDisplayed()

            val shareClient = DriveShareClient(dir.absolutePath, requireNotNull(state.profile).profileId)
            val (joinUrl, afterJoin) = shareClient.createJoinLink("Projects", "editor")
            assertTrue(joinUrl.startsWith("https://drive.iris.to/#/share-join/"))
            assertEquals("people", afterJoin.access)

            val afterLink = shareClient.setLinkAccess("Projects", "link")
            assertEquals("link", afterLink.linkAccess)
            assertTrue(afterLink.linkUrl.orEmpty().contains("?k="))

            val copyUrl = shareClient.publishCopyLink("Projects")
            val remote = RemoteLinkClient(dir.absolutePath, requireNotNull(state.profile).profileId)
            val inspected = remote.inspect(copyUrl, "")
            assertTrue(inspected.isDirectory)
            assertEquals(copyUrl, inspected.webUrl)
            assertEquals(listOf(source.name), inspected.entries.map { it.name })
            val saved = remote.save(copyUrl, "")
            assertEquals("directory", saved.kind)
            assertEquals("Projects (2)", saved.path)
        } finally {
            source.delete()
        }
    }

    private fun waitForText(text: String) {
        compose.waitUntil(10_000) { compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }
    }
}
