package app.littlesdr.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * Items in columns of equal width, as many as fit ([minCell] each), with rows as even as can
 * be (9 items in 4 columns make 3 rows of 3, not 4 + 4 + 1); a short last row keeps the
 * columns of the others. [cell] gets the modifier that sizes it.
 */
@Composable
fun <T> EvenGrid(
    items: List<T>,
    minCell: Dp,
    modifier: Modifier = Modifier,
    hGap: Dp = 8.dp,
    vGap: Dp = 8.dp,
    cell: @Composable (T, Modifier) -> Unit,
) {
    if (items.isEmpty()) return
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val fit = ((maxWidth + hGap) / (minCell + hGap)).toInt().coerceIn(1, items.size)
        val rows = (items.size + fit - 1) / fit
        val perRow = (items.size + rows - 1) / rows
        Column(verticalArrangement = Arrangement.spacedBy(vGap)) {
            items.chunked(perRow).forEach { row ->
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(hGap)) {
                    row.forEach { cell(it, Modifier.weight(1f)) }
                    repeat(perRow - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}
