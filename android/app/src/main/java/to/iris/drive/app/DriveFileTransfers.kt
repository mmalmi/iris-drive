package to.iris.drive.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import to.iris.drive.app.core.NativeCore

internal data class FileProgress(val label: String, val fraction: Float? = null)
internal data class FileTransferState(
    val progress: FileProgress? = null,
    val revision: Long = 0,
    val message: String = "",
    val error: String = "",
)

/** Local imports survive tab switches and configuration changes. Native code verifies the profile on commit. */
internal class DriveFileTransfers : ViewModel() {
    val state = MutableStateFlow(FileTransferState())

    fun save(label: String, operation: suspend ((FileProgress) -> Unit) -> String) {
        val previous = state.value
        if (previous.progress != null) return
        state.value = previous.copy(progress = FileProgress(label), message = "", error = "")
        viewModelScope.launch {
            try {
                val path = withContext(Dispatchers.IO) {
                    operation { progress -> state.value = state.value.copy(progress = progress) }
                }
                state.value = FileTransferState(revision = previous.revision + 1, message = "Saved $path on this device")
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                state.value = FileTransferState(revision = previous.revision, error = error.localizedMessage ?: "Could not save")
            }
        }
    }
}

/** Serialize UI and background publication of the same durable queue. */
internal object DriveFilePublication {
    @Synchronized
    fun publish(directory: String, profileId: String, allowNetwork: Boolean): JSONObject =
        JSONObject(NativeCore.browserPublishJson(directory, profileId, allowNetwork))
}

internal fun isDriveNetworkAvailable(context: Context): Boolean {
    val manager = context.getSystemService(ConnectivityManager::class.java) ?: return false
    return manager.getNetworkCapabilities(manager.activeNetwork)
        ?.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) == true
}

internal fun driveNetworkChanges(context: Context) = callbackFlow {
    val manager = context.getSystemService(ConnectivityManager::class.java)
    val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) { trySend(isDriveNetworkAvailable(context)) }
        override fun onLost(network: Network) { trySend(isDriveNetworkAvailable(context)) }
        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
            trySend(caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET))
        }
    }
    manager.registerDefaultNetworkCallback(callback)
    trySend(isDriveNetworkAvailable(context))
    awaitClose { manager.unregisterNetworkCallback(callback) }
}.distinctUntilChanged()
