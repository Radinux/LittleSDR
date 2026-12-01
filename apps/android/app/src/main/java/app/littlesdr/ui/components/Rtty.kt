package app.littlesdr.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import app.littlesdr.engine.RttyState
import app.littlesdr.ui.INNER_CORNER
import app.littlesdr.ui.theme.FilterChip
import app.littlesdr.ui.theme.ReadoutStyle
import java.util.Locale
import kotlin.math.abs
import kotlin.math.roundToInt

/** Common RTTY transmissions: name, baud, shift (Hz) */
private val PRESETS = listOf(
    Triple("Radioamateur", 45.45, 170.0),
    Triple("Météo (DWD)", 50.0, 450.0),
    Triple("75 Bd", 75.0, 170.0),
    Triple("Marine 850", 50.0, 850.0),
)
private val BAUDS = listOf(45.45, 50.0, 75.0, 100.0)
private val SHIFTS = listOf(170.0, 425.0, 450.0, 850.0)

private fun num(v: Double) = if (v == v.roundToInt().toDouble()) "${v.roundToInt()}" else String.format(Locale.FRANCE, "%.2f", v)

/**
 * RTTY teleprinter decoding on the USB / LSB sound: the text as it comes, the usual
 * transmissions in one tap (amateur 45.45 Bd / 170 Hz, DWD weather 50 Bd / 450 Hz…), speed,
 * shift, the audio frequency the tones are centred on, polarity (found by itself), figures
 * set and squelch.
 */
@Composable
fun RttyTab(
    rtty: RttyState,
    onSet: (String, Double) -> Unit,
    onWatch: (Boolean) -> Unit,
) {
    DisposableEffect(Unit) {
        onWatch(true)
        onDispose { onWatch(false) }
    }
    val cs = MaterialTheme.colorScheme
    val ssb = rtty.mode == "Usb" || rtty.mode == "Lsb"
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                SectionLabel("Décodage RTTY")
                Text(
                    when {
                        !rtty.enabled -> "Arrêté"
                        !ssb -> "Passe en USB ou LSB : le décodeur lit le son"
                        rtty.open -> "Signal RTTY · polarité ${if (rtty.reversed) "inversée" else "normale"}${if (rtty.polarity < 0) " (auto)" else ""}"
                        else -> "En écoute · tonalités ${(rtty.tones * 100).roundToInt()} % du son"
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = if (rtty.enabled && rtty.open && ssb) cs.primary else cs.onSurfaceVariant,
                )
            }
            Switch(checked = rtty.enabled, onCheckedChange = { onSet("enabled", if (it) 1.0 else 0.0) })
        }
        if (!rtty.enabled) {
            Text(
                "Téléscripteur : radioamateurs (45,45 bauds, 170 Hz), bulletins météo du DWD (50 bauds, 450 Hz, 4583, 7646, " +
                    "10100,8 kHz)… En USB, accorde pour que les deux tonalités encadrent la fréquence centrale réglée ci-dessous.",
                style = MaterialTheme.typography.bodySmall,
                color = cs.onSurfaceVariant,
            )
            return@Column
        }

        // The text, newest at the bottom
        Surface(shape = RoundedCornerShape(INNER_CORNER), color = cs.surfaceContainerHigh, modifier = Modifier.fillMaxWidth()) {
            Column(Modifier.padding(start = 12.dp, end = 4.dp, top = 8.dp, bottom = 4.dp)) {
                val scroll = rememberScrollState()
                LaunchedEffect(rtty.text.length) { scroll.animateScrollTo(scroll.maxValue) }
                Text(
                    rtty.text.ifBlank { "En attente de texte…" },
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    color = if (rtty.text.isBlank()) cs.onSurfaceVariant else cs.onSurface,
                    modifier = Modifier.fillMaxWidth().heightIn(min = 60.dp, max = 220.dp).verticalScroll(scroll).padding(end = 8.dp),
                )
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                    TextButton(onClick = { onSet("clear", 1.0) }, enabled = rtty.text.isNotBlank()) { Text("Effacer") }
                }
            }
        }

        SectionLabel("Émission")
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            PRESETS.forEach { (name, baud, shift) ->
                FilterChip(
                    selected = abs(rtty.baud - baud) < 0.01 && abs(rtty.shift - shift) < 1,
                    onClick = { onSet("baud", baud); onSet("shift", shift) },
                    label = { Text("$name · ${num(baud)} Bd / ${num(shift)} Hz") },
                )
            }
        }
        Text("Vitesse (bauds)", style = MaterialTheme.typography.labelLarge)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            BAUDS.forEach { b -> FilterChip(selected = abs(rtty.baud - b) < 0.01, onClick = { onSet("baud", b) }, label = { Text(num(b)) }) }
        }
        Text("Écart entre les tonalités (Hz)", style = MaterialTheme.typography.labelLarge)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            SHIFTS.forEach { sh -> FilterChip(selected = abs(rtty.shift - sh) < 1, onClick = { onSet("shift", sh) }, label = { Text(num(sh)) }) }
        }

        // Audio centre: where the two tones sit in the sound (committed on release)
        var center by remember(rtty.center) { mutableFloatStateOf(rtty.center.toFloat()) }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Centre des tonalités dans le son", style = MaterialTheme.typography.labelLarge, modifier = Modifier.weight(1f))
            Text("${center.roundToInt()} Hz", style = ReadoutStyle, color = cs.primary)
        }
        Slider(
            value = center,
            onValueChange = { center = (it / 10).roundToInt() * 10f },
            onValueChangeFinished = { onSet("center", center.toDouble()) },
            valueRange = 500f..2800f,
        )

        Text("Polarité", style = MaterialTheme.typography.labelLarge)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            listOf(-1 to "Automatique", 0 to "Normale", 1 to "Inversée").forEach { (v, l) ->
                FilterChip(selected = rtty.polarity == v, onClick = { onSet("rev", v.toDouble()) }, label = { Text(l) })
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text("Chiffres internationaux (ITA2)", style = MaterialTheme.typography.bodyLarge)
                Text("Sinon la variante américaine des radioamateurs", style = MaterialTheme.typography.bodySmall, color = cs.onSurfaceVariant)
            }
            Switch(checked = rtty.ita2, onCheckedChange = { onSet("ita2", if (it) 1.0 else 0.0) })
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text("Squelch", style = MaterialTheme.typography.bodyLarge)
                Text("N'écrit rien tant qu'aucun signal RTTY n'est reçu", style = MaterialTheme.typography.bodySmall, color = cs.onSurfaceVariant)
            }
            Switch(checked = rtty.squelch, onCheckedChange = { onSet("sql", if (it) 1.0 else 0.0) })
        }
    }
}
