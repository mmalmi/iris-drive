package to.iris.drive.app.core

import android.content.Context
import android.system.Os
import org.json.JSONObject

internal object NativeCore {
    init {
        // The embedded gateway otherwise starts one Tokio worker per CPU.
        // Set the app process default before Rust starts, preserving overrides.
        Os.setenv("TOKIO_WORKER_THREADS", "1", false)
        System.loadLibrary("iris_drive_app_core")
    }

    external fun initializeAndroidContext(context: Context)
    external fun appNew(dataDir: String, appVersion: String): Long
    external fun appFree(handle: Long)
    external fun stateJson(handle: Long): String
    external fun refreshJson(handle: Long): String
    external fun dispatchJson(handle: Long, actionJson: String): String
    external fun qrMatrixJson(text: String): String
    external fun classifyLinkInputJson(text: String): String
    external fun validateDeviceInviteInputJson(text: String): String
    external fun validateDeviceApprovalInputJson(text: String): String
    external fun exportRecoverySecretJson(dataDir: String): String
    external fun exportCalendarJson(dataDir: String): String
    external fun generateRecoveryKeyJson(): String
    external fun recoveryPubkeyForPhraseJson(recoveryPhrase: String): String
    external fun updateWatchStart(
        dataDir: String,
        currentVersion: String,
        receive: java.util.function.Consumer<String>,
    ): Long
    external fun updateWatchStop(token: Long)
    external fun updateDownloadJson(
        dataDir: String,
        currentVersion: String,
        mode: String,
        downloadDir: String,
    ): String
    external fun photoBackupPublishJson(dataDir: String, expectedProfileId: String, allowNetwork: Boolean): String
    external fun photoBackupImportJson(
        dataDir: String,
        expectedProfileId: String,
        resourceId: String,
        originalFilename: String,
        sourcePath: String,
    ): String
    external fun browserListJson(dataDir: String, profileId: String, parent: String): String
    external fun browserAddJson(dataDir: String, profileId: String, parent: String, name: String, source: String): String
    external fun browserPublishJson(dataDir: String, profileId: String, allowNetwork: Boolean): String
    external fun browserShareInfoJson(dataDir: String, profileId: String, path: String): String
    external fun browserShareCreateJoinLinkJson(dataDir: String, profileId: String, path: String, role: String): String
    external fun browserShareRemoveJoinLinkJson(dataDir: String, profileId: String, path: String, role: String): String
    external fun browserShareRemoveJoinLinkKeepingJson(
        dataDir: String,
        profileId: String,
        path: String,
        role: String,
        keepContributorsJson: String,
    ): String
    external fun browserSharePromoteLinkContributorJson(
        dataDir: String,
        profileId: String,
        path: String,
        contributorProfileId: String,
    ): String
    external fun browserShareDisableJoinLinksJson(dataDir: String, profileId: String, path: String): String
    external fun browserShareAddPersonJson(
        dataDir: String,
        profileId: String,
        path: String,
        pubkey: String,
        role: String,
        displayName: String,
    ): String
    external fun searchSharePeopleJson(
        dataDir: String,
        query: String,
        limit: Int,
    ): String
    external fun browserShareSetMemberRoleJson(
        dataDir: String,
        profileId: String,
        path: String,
        memberProfileId: String,
        role: String,
    ): String
    external fun browserShareRemoveMemberJson(
        dataDir: String,
        profileId: String,
        path: String,
        memberProfileId: String,
    ): String
    external fun browserShareSetLinkAccessJson(dataDir: String, profileId: String, path: String, access: String): String
    external fun browserSharePublishCopyLinkJson(dataDir: String, profileId: String, path: String): String
    external fun remoteLinkInspectJson(dataDir: String, link: String, subpath: String): String
    external fun remoteLinkReadFileJson(dataDir: String, link: String, subpath: String, outputPath: String): String
    external fun remoteLinkSaveJson(
        dataDir: String,
        profileId: String,
        link: String,
        subpath: String,
        destParent: String,
    ): String
    external fun providerListJson(dataDir: String): String
    external fun providerReadJson(dataDir: String, path: String, outputPath: String): String
    external fun providerWriteJson(dataDir: String, path: String, sourcePath: String): String
    external fun providerMkdirJson(dataDir: String, path: String): String
    external fun providerDeleteJson(dataDir: String, path: String): String
    external fun providerRenameJson(dataDir: String, oldPath: String, newPath: String): String
    external fun providerImportSharedFileJson(
        dataDir: String,
        displayName: String,
        sourcePath: String,
    ): String
    external fun providerResolvePathJson(
        dataDir: String,
        parentPath: String,
        displayName: String,
        excludingPath: String,
    ): String
    external fun providerNormalizePathJson(path: String): String
    external fun providerIsChildDocumentJson(parentPath: String, documentPath: String): String
    external fun applyOwnerSnapshotForTest(ownerDataDir: String, linkedDataDir: String): String

    fun classifyLinkInput(text: String): JSONObject =
        runCatching {
            JSONObject(classifyLinkInputJson(text))
        }.getOrDefault(JSONObject().put("kind", "unknown"))

    fun isCompleteDeviceInviteInput(text: String): Boolean =
        runCatching {
            JSONObject(validateDeviceInviteInputJson(text.trim())).optBoolean("is_complete")
        }.getOrDefault(false)

    fun isCompleteDeviceApprovalInput(text: String): Boolean =
        runCatching {
            JSONObject(validateDeviceApprovalInputJson(text.trim())).optBoolean("is_complete")
        }.getOrDefault(false)

    fun normalizedProviderPath(path: String): String? {
        val json = JSONObject(providerNormalizePathJson(path))
        val error = json.optString("error").takeIf { it.isNotBlank() }
        return if (error != null) {
            null
        } else {
            json.optString("path").takeIf { it.isNotBlank() }
        }
    }

    fun providerPathIsChildDocument(parentPath: String, documentPath: String): Boolean =
        runCatching {
            val json = JSONObject(providerIsChildDocumentJson(parentPath, documentPath))
            val error = json.optString("error").takeIf { it.isNotBlank() }
            error == null && json.optBoolean("is_child")
        }.getOrDefault(false)
}
