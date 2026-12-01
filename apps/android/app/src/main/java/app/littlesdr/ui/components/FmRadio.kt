package app.littlesdr.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.basicMarquee
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Router
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.Usb
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.littlesdr.engine.RdsInfo
import app.littlesdr.ui.INNER_CORNER
import app.littlesdr.ui.RadioViewModel
import app.littlesdr.ui.theme.FilledIconButton
import app.littlesdr.ui.theme.FilledTonalButton
import app.littlesdr.ui.theme.FilledTonalIconButton
import app.littlesdr.ui.theme.NEU_ROOM
import app.littlesdr.ui.theme.bleed
import app.littlesdr.ui.theme.neu
import app.littlesdr.ui.theme.neuSurface
import app.littlesdr.ui.theme.pillBorder
import java.util.Locale
import kotlin.math.abs

private fun fmMhz(hz: Double) = String.format(Locale.FRANCE, "%.1f", hz / 1e6)

/**
 * FM broadcast as a car radio: the display (frequency, RDS name and text, programme type,
 * stereo and RDS lights), seek ⏮ ⏭ and a 0.1 MHz nudge, the band's spectrum, and the
 * stations found by a scan as preset tiles (named by RDS as they are listened to).
 * Upright: the bar on top, the display, then the band and the stations; sideways: the display
 * on the left.
 */
@Composable
fun FmRadioScreen(
    rds: RdsInfo,
    frequency: Double,
    playing: Boolean,
    playEnabled: Boolean,
    stations: List<RadioViewModel.FmStation>,
    scan: Float?,
    source: String,
    usb: Boolean,
    space: AppSpace,
    cornerRadius: Dp,
    spectrum: @Composable (Modifier) -> Unit,
    onPlay: () -> Unit,
    onSeek: (Int) -> Unit,
    onNudge: (Int) -> Unit,
    onTune: (Double) -> Unit,
    onScan: () -> Unit,
    onSource: () -> Unit,
    onSettings: () -> Unit,
    onSpace: (AppSpace) -> Unit,
    modifier: Modifier = Modifier,
) {
    BoxWithConstraints(modifier) {
        val portrait = maxHeight > maxWidth
        val display = @Composable { m: Modifier ->
            val shape = if (portrait) RoundedCornerShape(INNER_CORNER)
            else RoundedCornerShape(topStart = cornerRadius, bottomStart = cornerRadius, topEnd = INNER_CORNER, bottomEnd = INNER_CORNER)
            FmDisplay(rds, frequency, playing, playEnabled, stations, shape, onPlay, onSeek, onNudge, m)
        }
        val panel = @Composable { m: Modifier, above: (@Composable (Modifier) -> Unit)? ->
            SpaceCappedPanel(
                space, onSpace, cornerRadius, portrait, m,
                head = { hm -> FmBar(source, usb, onSource, onSettings, hm) },
                above = above,
                aboveWeight = 0.46f,
            ) {
                Column(Modifier.fillMaxSize().padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    spectrum(Modifier.fillMaxWidth().weight(0.42f).clip(RoundedCornerShape(INNER_CORNER)))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            if (stations.isEmpty()) "Stations" else "Stations · ${stations.size}",
                            style = MaterialTheme.typography.titleSmall,
                            modifier = Modifier.weight(1f),
                        )
                        FilledTonalButton(onClick = onScan, enabled = playing && scan == null) {
                            Icon(Icons.Default.Search, null, Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(if (scan == null) "Rechercher" else "Recherche…")
                        }
                    }
                    if (scan != null) LinearProgressIndicator(progress = { scan }, modifier = Modifier.fillMaxWidth())
                    if (stations.isEmpty()) {
                        Text(
                            if (playing) "Lance une recherche pour lister les stations de la bande FM ; leurs noms (RDS) s'ajoutent quand tu les écoutes."
                            else "Lance l'écoute, puis une recherche des stations.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    } else {
                        LazyVerticalGrid(
                            columns = GridCells.Adaptive(120.dp),
                            modifier = Modifier.weight(0.58f).fillMaxWidth().bleed(),
                            contentPadding = PaddingValues(NEU_ROOM),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            items(stations, key = { it.hz }) { s -> FmTile(s, abs(s.hz - frequency) < 50e3) { onTune(s.hz) } }
                        }
                    }
                }
            }
        }
        if (portrait) {
            panel(Modifier.fillMaxSize(), display)
        } else {
            Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                display(Modifier.weight(1.1f).fillMaxHeight())
                panel(Modifier.weight(1f).fillMaxHeight(), null)
            }
        }
    }
}

/** Receiver (tap: its settings) and settings, beside the space switcher */
@Composable
private fun FmBar(source: String, usb: Boolean, onSource: () -> Unit, onSettings: () -> Unit, modifier: Modifier) {
    val cs = MaterialTheme.colorScheme
    Row(modifier.padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        Surface(onClick = onSource, shape = RoundedCornerShape(50), color = cs.surfaceContainerHigh, modifier = Modifier.weight(1f, fill = false)) {
            Row(Modifier.padding(horizontal = 10.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(if (usb) Icons.Default.Usb else Icons.Default.Router, null, Modifier.size(18.dp))
                Spacer(Modifier.width(6.dp))
                Text(source, style = MaterialTheme.typography.labelLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        Spacer(Modifier.weight(0.001f))
        IconButton(onClick = onSettings) { Icon(Icons.Default.Settings, "Réglages") }
    }
}

@Composable
private fun FmDisplay(
    rds: RdsInfo,
    frequency: Double,
    playing: Boolean,
    playEnabled: Boolean,
    stations: List<RadioViewModel.FmStation>,
    shape: androidx.compose.ui.graphics.Shape,
    onPlay: () -> Unit,
    onSeek: (Int) -> Unit,
    onNudge: (Int) -> Unit,
    modifier: Modifier,
) {
    val cs = MaterialTheme.colorScheme
    // The RDS name, else the one learnt for this frequency
    val known = stations.firstOrNull { abs(it.hz - frequency) < 50e3 }?.name
    val name = rds.ps.ifBlank { null }.takeIf { playing } ?: known
    Surface(color = cs.surfaceContainerLow, shape = shape, border = pillBorder(), modifier = modifier) {
        Column(Modifier.fillMaxSize().padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(fmMhz(frequency), style = MaterialTheme.typography.displayMedium, fontWeight = FontWeight.Bold, maxLines = 1)
                Text("MHz", style = MaterialTheme.typography.titleMedium, color = cs.onSurfaceVariant, modifier = Modifier.weight(1f))
                Light("STÉRÉO", playing && rds.stereo)
                Light("RDS", playing && rds.active)
            }
            Text(
                when {
                    !playing -> "Radio à l'arrêt"
                    name != null -> name
                    else -> "—"
                },
                style = MaterialTheme.typography.headlineMedium,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
                modifier = Modifier.basicMarquee(),
            )
            if (playing && rds.rt.isNotBlank()) {
                Text(rds.rt, style = MaterialTheme.typography.titleMedium, color = cs.primary, maxLines = 1, modifier = Modifier.basicMarquee())
            }
            if (playing && rds.pty.isNotBlank()) {
                Text(rds.pty, style = MaterialTheme.typography.bodyMedium, color = cs.onSurfaceVariant, maxLines = 1)
            }
            Spacer(Modifier.weight(1f))
            // Transport: nudge, seek, play, seek, nudge
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterHorizontally)) {
                FilledTonalButton(onClick = { onNudge(-1) }, enabled = playing, contentPadding = PaddingValues(horizontal = 10.dp)) { Text("−0,1") }
                FilledTonalIconButton(onClick = { onSeek(-1) }, enabled = playing, modifier = Modifier.size(60.dp)) {
                    Icon(Icons.Default.SkipPrevious, "Station précédente (recherche)", Modifier.size(32.dp))
                }
                FilledIconButton(
                    onClick = onPlay,
                    enabled = playEnabled,
                    modifier = Modifier.size(72.dp),
                    colors = if (playing) IconButtonDefaults.filledIconButtonColors(containerColor = cs.secondaryContainer, contentColor = cs.onSecondaryContainer)
                    else IconButtonDefaults.filledIconButtonColors(),
                ) {
                    Icon(if (playing) Icons.Default.Stop else Icons.Default.PlayArrow, if (playing) "Arrêter" else "Écouter", Modifier.size(40.dp))
                }
                FilledTonalIconButton(onClick = { onSeek(1) }, enabled = playing, modifier = Modifier.size(60.dp)) {
                    Icon(Icons.Default.SkipNext, "Station suivante (recherche)", Modifier.size(32.dp))
                }
                FilledTonalButton(onClick = { onNudge(1) }, enabled = playing, contentPadding = PaddingValues(horizontal = 10.dp)) { Text("+0,1") }
            }
        }
    }
}

/** A light of the display: lit in the accent colour, else dim */
@Composable
private fun Light(label: String, on: Boolean) {
    val cs = MaterialTheme.colorScheme
    Box(
        Modifier
            .clip(RoundedCornerShape(6.dp))
            .background(if (on) cs.primary else cs.surfaceContainerHighest)
            .padding(horizontal = 8.dp, vertical = 3.dp),
    ) {
        Text(label, style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.Bold, color = if (on) cs.onPrimary else cs.onSurfaceVariant)
    }
}

/** A station: raised tile, pressed in (accent) when tuned */
@Composable
private fun FmTile(s: RadioViewModel.FmStation, current: Boolean, onClick: () -> Unit) {
    val shape = RoundedCornerShape(INNER_CORNER)
    val cs = MaterialTheme.colorScheme
    Column(
        Modifier
            .fillMaxWidth()
            .neu(shape, pressed = current)
            .clip(shape)
            .background(neuSurface())
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
    ) {
        Text(
            s.name ?: fmMhz(s.hz),
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.Bold,
            color = if (current) cs.primary else cs.onSurface,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(if (s.name != null) "${fmMhz(s.hz)} MHz" else "MHz", style = MaterialTheme.typography.labelMedium, color = cs.onSurfaceVariant)
    }
}
