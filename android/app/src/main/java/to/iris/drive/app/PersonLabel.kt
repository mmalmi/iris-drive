package to.iris.drive.app

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import to.iris.drive.app.core.SharePerson

@Composable
internal fun PersonLabel(
    person: SharePerson?,
    name: String,
    detail: String = "",
    modifier: Modifier = Modifier,
) {
    val avatar = remember(person?.avatarPng) {
        person?.avatarPng?.takeIf { it.isNotEmpty() }?.let {
            val data = Base64.decode(it, Base64.DEFAULT)
            BitmapFactory.decodeByteArray(data, 0, data.size)?.asImageBitmap()
        }
    }
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(9.dp), verticalAlignment = Alignment.CenterVertically) {
        if (avatar != null) Image(avatar, contentDescription = null, modifier = Modifier.size(28.dp))
        Column {
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(name, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                if (person != null && person.badge.isNotEmpty()) {
                    Canvas(Modifier.size(14.dp).semantics { contentDescription = person.badge }) {
                        drawCircle(if (person.indirect) Color(0xFF8E8E93) else Color(0xFF0A84FF))
                        val d = size.width
                        val corner = Offset(.42f * d, .68f * d)
                        drawLine(Color.White, Offset(.24f * d, .5f * d), corner, d * .11f, StrokeCap.Round)
                        drawLine(Color.White, corner, Offset(.76f * d, .34f * d), d * .11f, StrokeCap.Round)
                    }
                }
            }
            if (detail.isNotEmpty()) {
                Text(detail, style = MaterialTheme.typography.bodySmall, color = Muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}
