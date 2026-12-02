package to.iris.drive.app

import android.content.Intent
import android.provider.DocumentsContract
import to.iris.drive.app.provider.IrisDriveDocumentStore

internal fun irisDriveFilesIntent(authority: String): Intent =
    Intent(Intent.ACTION_VIEW).setData(
        DocumentsContract.buildRootUri(authority, IrisDriveDocumentStore.ROOT_ID),
    )

internal fun irisDriveViewFileIntent(file: DriveFile): Intent {
    val id = IrisDriveDocumentStore.documentIdForPath(file.path)
    val uri = DocumentsContract.buildDocumentUri(BuildConfig.DOCUMENTS_PROVIDER_AUTHORITY, id)
    return Intent(Intent.ACTION_VIEW)
        .setDataAndType(uri, IrisDriveDocumentStore.inferMimeType(file.name))
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
}
