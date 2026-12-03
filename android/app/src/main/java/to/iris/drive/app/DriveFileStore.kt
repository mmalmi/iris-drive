package to.iris.drive.app

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import org.json.JSONObject
import to.iris.drive.app.core.NativeCore

internal data class DriveFile(
    val path: String,
    val name: String,
    val directory: Boolean,
    val size: Long,
    val access: String = "private",
    val accessLabel: String = "Private",
    val canShare: Boolean = true,
)

internal data class DriveListing(
    val entries: List<DriveFile>,
    val writable: Boolean,
    val folderAccess: String = "private",
    val canShare: Boolean = false,
)

internal class DriveFileStore(val directory: String, val profileId: String) {
    fun list(folder: String): DriveListing {
        check(directory.isNotBlank()) { "Drive storage is unavailable" }
        val listing = checked(NativeCore.browserListJson(directory, profileId, folder))
        val entries = listing.getJSONArray("entries")
        return DriveListing(
            entries = List(entries.length()) { index ->
                val item = entries.getJSONObject(index)
                DriveFile(
                    path = item.getString("path"),
                    name = item.getString("display_name"),
                    directory = item.getString("kind") == "directory",
                    size = item.getLong("size"),
                    access = item.optString("access", "private"),
                    accessLabel = item.optString("access_label", "Private"),
                    canShare = item.optBoolean("can_share", true),
                )
            },
            writable = listing.getBoolean("writable"),
            folderAccess = listing.optString("folder_access", "private"),
            canShare = listing.optBoolean("can_share", false),
        )
    }

    fun add(folder: String, name: String, source: String = ""): String =
        checked(NativeCore.browserAddJson(directory, profileId, folder, name, source)).getString("path")

    suspend fun import(context: Context, folder: String, uri: Uri, report: (FileProgress) -> Unit): String {
        val resolver = context.contentResolver
        val columns = arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        val (name, size) = resolver.query(uri, columns, null, null, null)?.use { cursor ->
            if (!cursor.moveToFirst()) return@use null
            val nameColumn = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            val sizeColumn = cursor.getColumnIndex(OpenableColumns.SIZE)
            val filename = if (nameColumn >= 0) cursor.getString(nameColumn) else null
            val total = if (sizeColumn >= 0 && !cursor.isNull(sizeColumn)) cursor.getLong(sizeColumn) else null
            filename?.let { it to total }
        } ?: throw IOException("The selected file has no name")

        val job = currentCoroutineContext()
        val source = File.createTempFile("drive-import-", ".partial", context.cacheDir)
        try {
            val input = resolver.openInputStream(uri) ?: throw IOException("The selected file could not be opened")
            report(FileProgress("Copying $name"))
            input.use { stream ->
                source.outputStream().use { output ->
                    copyPickedFile(stream, output, size) { percent ->
                        report(FileProgress("Copying $name", percent / 100f))
                    }
                }
            }
            job.ensureActive()
            report(FileProgress("Saving $name on this device"))
            return add(folder, name, source.absolutePath)
        } finally {
            source.delete()
        }
    }

    private fun checked(text: String): JSONObject = JSONObject(text).also {
        val error = it.optString("error")
        if (error.isNotBlank()) throw IOException(error)
    }
}

/** Android providers may expose streams without a length. Compare sizes only when the picker supplied one. */
internal suspend fun copyPickedFile(
    input: InputStream,
    output: OutputStream,
    size: Long?,
    onPercent: (Int) -> Unit,
) {
    val job = currentCoroutineContext()
    val buffer = ByteArray(128 * 1024)
    var copied = 0L
    var lastPercent = -1
    while (true) {
        job.ensureActive()
        val count = input.read(buffer)
        if (count < 0) break
        output.write(buffer, 0, count)
        copied += count
        if (size != null && size > 0) {
            val percent = (100.0 * copied / size).toInt().coerceIn(0, 100)
            if (percent != lastPercent) {
                lastPercent = percent
                onPercent(percent)
            }
        }
    }
    if (size != null && size >= 0 && size != copied) throw IOException("The selected file was incomplete")
}
