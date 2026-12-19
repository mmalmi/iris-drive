package to.iris.drive.app

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import to.iris.drive.app.core.DriveDestination

internal enum class MainTab(
    val id: String,
    val testTag: String,
    val iconRes: Int,
) {
    MyDrive("drive", "tabMyDrive", R.drawable.ic_folder),
    Devices("devices", "tabDevices", R.drawable.ic_devices),
    Shares("shares", "tabShares", R.drawable.ic_shares),
    Backups("backups", "tabBackups", R.drawable.ic_backup),
    Settings("settings", "tabSettings", R.drawable.ic_settings),
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AppTopBar(page: DriveDestination) {
    TopAppBar(
        title = {
            Column {
                Text(page.title, fontWeight = FontWeight.SemiBold)
                if (page.summary.isNotEmpty()) {
                    Text(page.summary, color = Muted, style = MaterialTheme.typography.labelMedium, maxLines = 1)
                }
            }
        },
        colors = TopAppBarDefaults.topAppBarColors(
            containerColor = MaterialTheme.colorScheme.surface,
            titleContentColor = Ink,
            actionIconContentColor = Teal,
        ),
    )
}

@Composable
internal fun MainNavigationBar(
    pages: List<DriveDestination>,
    selectedTab: MainTab,
    onSelectTab: (MainTab) -> Unit,
) {
    NavigationBar(containerColor = MaterialTheme.colorScheme.surface) {
        pages.forEach { page ->
            val tab = MainTab.entries.first { it.id == page.id }
            NavigationBarItem(
                selected = selectedTab == tab,
                onClick = { onSelectTab(tab) },
                modifier = Modifier.testTag(tab.testTag),
                icon = {
                    BadgedBox(badge = {
                        if (page.badge > 0) Badge { Text(page.badge.toString()) }
                    }) {
                        Icon(painter = painterResource(tab.iconRes), contentDescription = null)
                    }
                },
                label = { Text(page.title, maxLines = 1) },
            )
        }
    }
}
