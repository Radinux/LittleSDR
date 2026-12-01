package app.littlesdr.ui

import app.littlesdr.ui.theme.NEU_ROOM
import app.littlesdr.ui.components.EvenGrid
import androidx.compose.ui.platform.LocalConfiguration
import android.content.res.Configuration
import androidx.compose.material3.RadioButton
import app.littlesdr.ui.components.color
import app.littlesdr.engine.BandPlan
import app.littlesdr.engine.BandKind
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RangeSlider
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.basicMarquee
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Palette
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Waves
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.graphics.vector.ImageVector
import app.littlesdr.ui.theme.neu
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.littlesdr.data.Appearance
import app.littlesdr.data.DisplaySettings
import app.littlesdr.ui.theme.Accent
import app.littlesdr.ui.theme.Palette
import app.littlesdr.ui.theme.ReadoutStyle
import app.littlesdr.ui.theme.dynamicColorAvailable
import kotlin.math.roundToInt

/** The two parts, each with its own version: the Android app, and the radio engine under it */
private enum class SettingsGroup { APP, ENGINE }

/** The settings, by subject and by part: one category shown at a time */
private enum class SettingsCategory(val label: String, val icon: ImageVector, val group: SettingsGroup) {
    APPEARANCE("Apparence", Icons.Default.Palette, SettingsGroup.APP),
    DISPLAY("Affichage", Icons.Default.Waves, SettingsGroup.APP),
    ONLINE("En ligne", Icons.Default.CloudDownload, SettingsGroup.APP),
    ABOUT("À propos", Icons.Default.Info, SettingsGroup.APP),
    RECEPTION("Réception", Icons.Default.Tune, SettingsGroup.ENGINE),
    SPECTRUM("Spectre", Icons.Default.GraphicEq, SettingsGroup.ENGINE),
    OPERATOR("Opérateur", Icons.Default.Person, SettingsGroup.ENGINE),
    ENGINE("Moteur", Icons.Default.Memory, SettingsGroup.ENGINE),
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(vm: RadioViewModel, onBack: () -> Unit) {
    val data by vm.data.collectAsStateWithLifecycle()
    val adv by vm.advanced.collectAsStateWithLifecycle()
    val playing by remember { derivedStateOf { vm.state.value.playing } }
    LaunchedEffect(Unit) { vm.refreshAdvanced() }
    var category by rememberSaveable { mutableStateOf(SettingsCategory.RECEPTION) }
    // Each part remembers its last category
    var lastApp by rememberSaveable { mutableStateOf(SettingsCategory.APPEARANCE) }
    var lastEngine by rememberSaveable { mutableStateOf(SettingsCategory.RECEPTION) }
    val pick = { c: SettingsCategory ->
        category = c
        if (c.group == SettingsGroup.APP) lastApp = c else lastEngine = c
    }
    val ctx = LocalContext.current
    val appVersion = remember {
        runCatching { ctx.packageManager.getPackageInfo(ctx.packageName, 0).versionName }.getOrNull() ?: "?"
    }
    var engine by remember { mutableStateOf(app.littlesdr.engine.EngineInfo()) }
    LaunchedEffect(Unit) { engine = app.littlesdr.engine.Engine.info() }
    val groupLabel = { g: SettingsGroup ->
        if (g == SettingsGroup.APP) "Application · $appVersion" else "LittleSDR Engine · ${engine.version.ifBlank { "?" }}"
    }

    val content: @Composable () -> Unit = {
        when (category) {
            SettingsCategory.RECEPTION -> {
                DemodSection(adv.demod, vm::setOption, vm::setOption)
                InputSection(adv.input, playing, vm::setOption, vm::setOption)
            }
            SettingsCategory.SPECTRUM -> FftSection(adv.fft, vm::setOption, vm::setOption)
            SettingsCategory.DISPLAY -> {
                SpectrumSection(data.display) { vm.setDisplay(it) }
                BandPlanSection(data.display) { vm.setDisplay(it) }
            }
            SettingsCategory.APPEARANCE -> {
                AppearanceSection(data.appearance) { vm.setAppearance(it) }
                PaletteSection(data.display) { vm.setDisplay(it) }
            }
            SettingsCategory.OPERATOR -> {
                val locating by vm.locating.collectAsStateWithLifecycle()
                OperatorSection(adv.operator, data.operator.autoLocator, locating, vm::setOptionString, vm::setAutoLocator)
            }
            SettingsCategory.ONLINE -> {
                val eibiStatus by vm.eibiStatus.collectAsStateWithLifecycle()
                EiBiSection(eibiStatus.season, eibiStatus.count, eibiStatus.updated, eibiStatus.updating) { vm.updateEibi() }
                LogosSection()
            }
            SettingsCategory.ABOUT -> AboutSection(appVersion, engine.version)
            SettingsCategory.ENGINE -> EngineSection(engine)
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Réglages") },
                navigationIcon = {
                    IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Retour") }
                },
                colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.surface),
            )
        },
        containerColor = MaterialTheme.colorScheme.surface,
    ) { padding ->
        val portrait = LocalConfiguration.current.orientation == Configuration.ORIENTATION_PORTRAIT
        run {
            if (portrait) {
                // Portrait: the categories on top (two even columns: whole names even with large
                // text), the chosen one scrolls below
                Column(Modifier.fillMaxSize().padding(padding)) {
                    // The part (app or engine, each with its version), then its categories
                    GroupSwitch(category.group, groupLabel, Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) { g ->
                        pick(if (g == SettingsGroup.APP) lastApp else lastEngine)
                    }
                    EvenGrid(
                        SettingsCategory.entries.filter { it.group == category.group }, minCell = 150.dp, hGap = 10.dp, vGap = 10.dp,
                        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 12.dp),
                    ) { c, mod ->
                        CategoryPill(c, c == category, mod) { pick(c) }
                    }
                    Column(
                        Modifier
                            .fillMaxSize()
                            .verticalScroll(rememberScrollState())
                            .windowInsetsPadding(WindowInsets.navigationBars)
                            .padding(horizontal = 16.dp, vertical = NEU_ROOM),
                        verticalArrangement = Arrangement.spacedBy(16.dp),
                    ) {
                        content()
                        Spacer(Modifier.height(16.dp))
                    }
                }
            } else {
                // Landscape: the categories in a column on the left, the chosen one on the right
                Row(
                    Modifier.fillMaxSize().padding(padding).windowInsetsPadding(WindowInsets.navigationBars),
                    horizontalArrangement = Arrangement.spacedBy(20.dp),
                ) {
                    Column(
                        Modifier.width(210.dp).verticalScroll(rememberScrollState()).padding(start = 24.dp, end = NEU_ROOM, top = NEU_ROOM, bottom = 16.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        // Both parts, one under the other, each under its name and version
                        SettingsGroup.entries.forEach { g ->
                            Text(
                                groupLabel(g),
                                style = MaterialTheme.typography.labelLarge,
                                color = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.padding(start = 6.dp, top = if (g == SettingsGroup.APP) 0.dp else 8.dp),
                            )
                            SettingsCategory.entries.filter { it.group == g }.forEach { c ->
                                CategoryPill(c, c == category, Modifier.fillMaxWidth(), start = true) { pick(c) }
                            }
                        }
                    }
                    Box(Modifier.weight(1f).fillMaxSize(), contentAlignment = Alignment.TopCenter) {
                        Column(
                            Modifier
                                .widthIn(max = 760.dp)
                                .fillMaxWidth()
                                .verticalScroll(rememberScrollState())
                                .padding(end = 24.dp, top = NEU_ROOM),
                            verticalArrangement = Arrangement.spacedBy(16.dp),
                        ) {
                            content()
                            Spacer(Modifier.height(16.dp))
                        }
                    }
                }
            }
        }
    }
}

/** App or engine: a two-way switch naming each part with its version */
@Composable
private fun GroupSwitch(group: SettingsGroup, label: (SettingsGroup) -> String, modifier: Modifier, onPick: (SettingsGroup) -> Unit) {
    SingleChoiceSegmentedButtonRow(modifier.fillMaxWidth()) {
        SettingsGroup.entries.forEachIndexed { i, g ->
            SegmentedButton(
                selected = g == group,
                onClick = { if (g != group) onPick(g) },
                shape = SegmentedButtonDefaults.itemShape(i, SettingsGroup.entries.size),
            ) { Text(label(g), maxLines = 1, modifier = Modifier.basicMarquee()) }
        }
    }
}

/** A category: raised pill, pressed in (accent colour) when shown */
@Composable
private fun CategoryPill(c: SettingsCategory, selected: Boolean, modifier: Modifier, start: Boolean = false, onClick: () -> Unit) {
    val pill = RoundedCornerShape(50)
    val tint = if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface
    Row(
        modifier
            // On the screen's background, not a card's: its shadows come from that colour
            .neu(pill, pressed = selected, surface = MaterialTheme.colorScheme.surface)
            .clip(pill)
            .background(MaterialTheme.colorScheme.surface)
            .selectable(selected = selected, role = Role.Tab, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 9.dp),
        horizontalArrangement = if (start) Arrangement.Start else Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(c.icon, null, Modifier.size(18.dp), tint = if (selected) tint else MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.width(8.dp))
        Text(c.label, style = MaterialTheme.typography.labelLarge, color = tint, maxLines = 1)
    }
}

@Composable
private fun Section(title: String, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(title, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary,
            modifier = Modifier.padding(start = 4.dp))
        Card(
            colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
            shape = RoundedCornerShape(INNER_CORNER),
        ) {
            Column(Modifier.padding(vertical = 8.dp)) { content() }
        }
    }
}

@Composable
private fun SettingLabel(title: String, subtitle: String? = null, modifier: Modifier = Modifier) {
    Column(modifier) {
        Text(title, style = MaterialTheme.typography.bodyLarge)
        if (subtitle != null) {
            Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

// ---------------------------------------------------------------- Appearance

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AppearanceSection(a: Appearance, onChange: (Appearance) -> Unit) {
    Section("Apparence") {
        // Theme mode
        Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            SettingLabel("Thème")
            val modes = listOf("Système", "Sombre", "Clair")
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                modes.forEachIndexed { i, label ->
                    SegmentedButton(
                        selected = a.themeMode == i,
                        onClick = { onChange(a.copy(themeMode = i)) },
                        shape = SegmentedButtonDefaults.itemShape(i, modes.size),
                    ) { Text(label) }
                }
            }
        }
        HorizontalDivider(Modifier.padding(horizontal = 20.dp, vertical = 8.dp))

        // Material You
        ListItem(
            headlineContent = { Text("Couleurs dynamiques") },
            supportingContent = {
                Text(if (dynamicColorAvailable) "Couleurs tirées du fond d'écran (Material You)" else "Nécessite Android 12 ou plus")
            },
            trailingContent = {
                Switch(
                    checked = a.dynamicColor && dynamicColorAvailable,
                    onCheckedChange = { onChange(a.copy(dynamicColor = it)) },
                    enabled = dynamicColorAvailable,
                )
            },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier = Modifier.padding(horizontal = 4.dp),
        )

        // Accent color
        val accentEnabled = !(a.dynamicColor && dynamicColorAvailable)
        Column(
            Modifier.padding(horizontal = 20.dp, vertical = 8.dp).alpha(if (accentEnabled) 1f else 0.38f),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            SettingLabel("Couleur d'accent", if (accentEnabled) null else "Désactive les couleurs dynamiques pour choisir")
            // Even columns: every circle under the one above, whatever its name's length
            EvenGrid(Accent.entries, minCell = 64.dp, hGap = 8.dp, vGap = 12.dp) { accent, mod ->
                    val selected = a.accent == accent.ordinal
                    Column(mod, horizontalAlignment = Alignment.CenterHorizontally) {
                        Box(
                            Modifier
                                .size(48.dp)
                                .clip(CircleShape)
                                .background(Color(accent.primary))
                                .border(
                                    width = if (selected) 3.dp else 0.dp,
                                    color = if (selected) MaterialTheme.colorScheme.onSurface else Color.Transparent,
                                    shape = CircleShape,
                                )
                                .selectable(
                                    selected = selected,
                                    enabled = accentEnabled,
                                    role = Role.RadioButton,
                                    onClick = { onChange(a.copy(accent = accent.ordinal)) },
                                ),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (selected) Icon(Icons.Default.Check, null, tint = Color(accent.onPrimary))
                        }
                        Spacer(Modifier.height(4.dp))
                        Text(accent.label, style = MaterialTheme.typography.labelSmall, maxLines = 1)
                    }
            }
        }
    }
}

// ---------------------------------------------------------------- Spectrum & waterfall

@Composable
private fun SpectrumSection(d: DisplaySettings, onChange: (DisplaySettings) -> Unit) {
    Section("Spectre et waterfall") {
        // dB range (applied when the finger lifts: avoids rewriting the store on every move)
        var range by remember(d.dbMin, d.dbMax) { mutableStateOf(d.dbMin..d.dbMax) }
        Column(Modifier.padding(horizontal = 20.dp, vertical = 4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                SettingLabel("Plage d'affichage", "Bas et haut de l'échelle du spectre et des couleurs", Modifier.weight(1f))
                Text("${range.start.roundToInt()} … ${range.endInclusive.roundToInt()} dB", style = ReadoutStyle,
                    color = MaterialTheme.colorScheme.primary)
            }
            RangeSlider(
                value = range,
                onValueChange = { if (it.endInclusive - it.start >= 10f) range = it },
                onValueChangeFinished = { onChange(d.copy(dbMin = range.start, dbMax = range.endInclusive)) },
                valueRange = -160f..0f,
            )
        }

        var fraction by remember(d.spectrumFraction) { mutableFloatStateOf(d.spectrumFraction) }
        Column(Modifier.padding(horizontal = 20.dp, vertical = 4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                SettingLabel("Hauteur du spectre", "Part de la courbe au-dessus du waterfall", Modifier.weight(1f))
                Text("${(fraction * 100).roundToInt()} %", style = ReadoutStyle, color = MaterialTheme.colorScheme.primary)
            }
            Slider(
                value = fraction,
                onValueChange = { fraction = it },
                onValueChangeFinished = { onChange(d.copy(spectrumFraction = fraction)) },
                valueRange = 0.15f..0.7f,
            )
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), horizontalArrangement = Arrangement.End) {
            TextButton(onClick = {
                onChange(DisplaySettings(palette = d.palette, bandPlan = d.bandPlan, ituRegion = d.ituRegion))
            }) { Text("Valeurs par défaut") }
        }
    }
}

// ---------------------------------------------------------------- Waterfall palette

@Composable
private fun PaletteSection(d: DisplaySettings, onChange: (DisplaySettings) -> Unit) {
    Section("Palette du waterfall") {
        // Even columns of compact tiles: three or four across in portrait instead of one
        EvenGrid(Palette.entries, minCell = 84.dp, hGap = 8.dp, vGap = 8.dp, modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) { p, mod ->
            PaletteTile(p, selected = d.palette == p.ordinal, modifier = mod) { onChange(d.copy(palette = p.ordinal)) }
        }
    }
}

// ---------------------------------------------------------------- Band plan

@Composable
private fun BandPlanSection(d: DisplaySettings, onChange: (DisplaySettings) -> Unit) {
    Section("Plan de bandes") {
        ListItem(
            headlineContent = { Text("Bandes sous le waterfall") },
            supportingContent = { Text("Bandeau coloré : radioamateur, radiodiffusion, CB…") },
            trailingContent = { Switch(checked = d.bandPlan, onCheckedChange = { onChange(d.copy(bandPlan = it)) }) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier = Modifier.padding(horizontal = 4.dp),
        )
        Column(
            Modifier.padding(horizontal = 20.dp, vertical = 8.dp).alpha(if (d.bandPlan) 1f else 0.38f),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            SettingLabel("Zone radio (région UIT)", "Les attributions de fréquences diffèrent selon la région du monde")
            BandPlan.REGIONS.forEach { (id, name) ->
                Row(
                    Modifier.fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .selectable(selected = d.ituRegion == id, enabled = d.bandPlan, role = Role.RadioButton) {
                            onChange(d.copy(ituRegion = id))
                        }
                        .padding(vertical = 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    RadioButton(selected = d.ituRegion == id, onClick = null, enabled = d.bandPlan)
                    Text(name, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(start = 8.dp))
                }
            }
            // Legend
            FlowRow(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                BandKind.entries.forEach { k ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.size(12.dp).clip(RoundedCornerShape(3.dp)).background(k.color))
                        Text(k.label, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(start = 6.dp))
                    }
                }
            }
        }
    }
}

@Composable
private fun PaletteTile(p: Palette, selected: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val shape = RoundedCornerShape(INNER_CORNER)
    Column(
        modifier
            .clip(shape)
            .border(
                width = if (selected) 2.dp else 1.dp,
                color = if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant,
                shape = shape,
            )
            .selectable(selected = selected, role = Role.RadioButton, onClick = onClick)
            .padding(8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            Modifier
                .fillMaxWidth()
                .height(22.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(Brush.horizontalGradient(p.stops())),
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(p.label, style = MaterialTheme.typography.labelMedium, maxLines = 1, modifier = Modifier.weight(1f).basicMarquee())
            if (selected) Icon(Icons.Default.Check, null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(16.dp))
        }
    }
}

// ---------------------------------------------------------------- Station logos

@Composable
private fun LogosSection() {
    val on by app.littlesdr.data.StationLogos.enabled.collectAsStateWithLifecycle()
    val mobile by app.littlesdr.data.StationLogos.mobileData.collectAsStateWithLifecycle()
    Section("Logos des stations") {
        ListItem(
            headlineContent = { Text("Logos depuis internet") },
            supportingContent = { Text("DAB+ et DRM : logo de la station tant qu'elle n'envoie pas d'image (annuaire radio-browser.info : seuls le nom de la station et le pays sont envoyés)") },
            trailingContent = { Switch(checked = on, onCheckedChange = { app.littlesdr.data.StationLogos.setEnabled(it) }) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        ListItem(
            headlineContent = { Text("Aussi via données mobiles") },
            supportingContent = { Text("Sinon en Wi-Fi seulement. Chaque logo n'est téléchargé qu'une fois (quelques ko).") },
            trailingContent = { Switch(checked = mobile, enabled = on, onCheckedChange = { app.littlesdr.data.StationLogos.setMobileData(it) }) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
    }
}

// ---------------------------------------------------------------- About

@Composable
private fun AboutSection(appVersion: String, engineVersion: String) {
    Section("Application") {
        ListItem(
            headlineContent = { Text("LittleSDR $appVersion") },
            supportingContent = { Text("L'application Android : interface Jetpack Compose Material 3, espaces SDR, FM, DAB+, DRM, LRPT, ADS-B, VOR, FT8") },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        ListItem(
            headlineContent = { Text("Sur LittleSDR Engine ${engineVersion.ifBlank { "?" }}") },
            supportingContent = { Text("Le moteur radio a sa propre version : voir Moteur") },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        ListItem(
            headlineContent = { Text("Licence") },
            supportingContent = { Text("GPL-3.0") },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
    }
}

// ---------------------------------------------------------------- Engine

@Composable
private fun EngineSection(e: app.littlesdr.engine.EngineInfo) {
    val modeLabel = { m: String -> if (m == "Adsb") "ADS-B" else m.uppercase() }
    Section("LittleSDR Engine") {
        ListItem(
            headlineContent = { Text("Version ${e.version.ifBlank { "?" }}") },
            supportingContent = {
                // "majeure.ajouts.corrections": generation (2: stable), features added, fixes
                val (adds, fixes) = e.version.trimEnd('+').split('.').let { it.getOrNull(1) to it.getOrNull(2) }
                Text(
                    (if (adds != null && fixes != null) "$adds ajouts de fonctionnalités, $fixes corrections" else "Version du moteur") +
                        (if (e.version.endsWith("+")) ", plus des changements pas encore enregistrés" else "") +
                        (if (e.commit.isNotBlank()) " · commit ${e.commit}" else ""),
                )
            },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        ListItem(
            headlineContent = { Text("Moteur radio en Rust") },
            supportingContent = { Text("Récepteurs, traitement du signal, démodulateurs et décodeurs, rendu Vulkan du spectre ; le même pour Android et Linux") },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        if (e.receivers.isNotEmpty()) ListItem(
            headlineContent = { Text("Récepteurs") },
            supportingContent = { Text(e.receivers.joinToString(" · ")) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        if (e.modes.isNotEmpty()) ListItem(
            headlineContent = { Text("Modes") },
            supportingContent = { Text(e.modes.joinToString(" · ", transform = modeLabel)) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        ListItem(
            headlineContent = { Text("Décodeurs audio") },
            supportingContent = {
                Text("AAC (FAAD2) : ${if (e.aac) "oui" else "non"} · xHE-AAC (libxaac) : ${if (e.xheaac) "oui" else "non"}")
            },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        ListItem(
            headlineContent = { Text("Licence") },
            supportingContent = { Text("GPL-3.0 ou ultérieure") },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
    }
}
