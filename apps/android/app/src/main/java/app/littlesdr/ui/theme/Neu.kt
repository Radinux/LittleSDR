package app.littlesdr.ui.theme

import android.graphics.BlurMaskFilter
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.ui.layout.layout
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.RowScope
import androidx.compose.material3.ButtonColors
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ButtonElevation
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.IconButtonColors
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SelectableChipColors
import androidx.compose.material3.SelectableChipElevation
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.addOutline
import androidx.compose.ui.graphics.asAndroidPath
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/*
 * Neumorphism, after costachung/neumorphic (SwiftUI, MIT): a control is made of the same
 * material as the panel it sits on. Two soft shadows of the panel's own colour, one darker
 * down-right and one lighter up-left, lift it out of the surface; its face is a shallow dish
 * (a faint gradient, no edge). Pressed (or a selected chip), the shadows fall inside it and
 * it is hollow. The accent only colours its
 * icon or label, except for the main action (filled button).
 *
 * The Material buttons below are drop-in replacements (same parameters): only the import
 * changes. The touch target keeps its 48 dp (around the button, as Material does), but the
 * effect follows the visible shape.
 */

/** The colour of the panel the controls sit on (their material and their shadows' base) */
val LocalNeuSurface = compositionLocalOf<Color?> { null }

/**
 * Room the raised shadows need around a button (offset + blur, at most 5 + 5.5 dp): what a
 * container that clips (scroll, card) must leave between its edge and the buttons inside.
 */
val NEU_ROOM = 12.dp

/**
 * For a scrolling row or column of neumorphic buttons: its clip reaches [room] beyond its
 * place on each side (into the parent's padding), and its content is padded back by as
 * much, so the buttons stay where they were but their shadows are no longer cut. The parent
 * must not clip within that room.
 */
fun Modifier.bleed(horizontal: Dp = NEU_ROOM, vertical: Dp = NEU_ROOM): Modifier = layout { m, c ->
    val h = horizontal.roundToPx()
    val v = vertical.roundToPx()
    val grown = c.copy(
        minWidth = c.minWidth + 2 * h,
        maxWidth = if (c.hasBoundedWidth) c.maxWidth + 2 * h else c.maxWidth,
        minHeight = c.minHeight + 2 * v,
        maxHeight = if (c.hasBoundedHeight) c.maxHeight + 2 * v else c.maxHeight,
    )
    val p = m.measure(grown)
    layout((p.width - 2 * h).coerceAtLeast(0), (p.height - 2 * v).coerceAtLeast(0)) { p.place(-h, -v) }
}

@Composable
fun neuSurface(): Color = LocalNeuSurface.current ?: MaterialTheme.colorScheme.surfaceContainerLow

/** Shadow pair for a surface: darker below-right, lighter above-left */
@Composable
private fun shadows(surface: Color): Pair<Color, Color> {
    val dark = surface.luminance() < 0.5f
    return if (dark) {
        lerp(surface, Color.Black, 0.55f) to lerp(surface, Color.White, 0.10f)
    } else {
        lerp(surface, Color(0xFF8C9AB4), 0.35f) to Color.White
    }
}

/**
 * Neumorphic relief on a component of this [shape]: raised ([pressed] false) or hollow
 * (pressed). The shadows' size follows the component's (about 8 % of its smaller side).
 */
@Composable
fun Modifier.neu(shape: Shape, pressed: Boolean = false, surface: Color = neuSurface()): Modifier {
    val (darkC, lightC) = shadows(surface)
    val dark = darkC.toArgb()
    val light = lightC.toArgb()
    // The dish at rest: a shade over whatever the button's fill is, so it suits the accent too
    val night = surface.luminance() < 0.5f
    val dishDark = Color.Black.copy(alpha = if (night) 0.22f else 0.07f)
    val dishLight = Color.White.copy(alpha = if (night) 0.07f else 0.45f)
    return drawWithCache {
        // Offset d and blur 1.1 d: at most ~11.5 dp around the button, within NEU_ROOM
        val d = (minOf(size.width, size.height) * 0.08f).coerceIn(2.dp.toPx(), 5.dp.toPx())
        val path = Path().apply { addOutline(shape.createOutline(size, layoutDirection, this@drawWithCache)) }
        // Everything outside the shape: shifted, its blurred edge falls inside (inner shadow)
        val frame = Path().apply {
            fillType = PathFillType.EvenOdd
            addRect(Rect(-size.width, -size.height, size.width * 2, size.height * 2))
            addPath(path)
        }
        val p = path.asAndroidPath()
        val f = frame.asAndroidPath()
        fun paint(argb: Int, blur: Float) = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply {
            color = argb
            maskFilter = BlurMaskFilter(blur, BlurMaskFilter.Blur.NORMAL)
        }
        val outDark = paint(dark, d * 1.1f)
        val outLight = paint(light, d * 1.1f)
        val inDark = paint(dark, d * 0.8f)
        val inLight = paint(light, d * 0.8f)
        // Concave: shaded under the upper-left rim, lit toward the lower-right, fading out
        // smoothly toward the middle (eased stops: no band where a gradient ends), so no edge
        // shows anywhere
        fun eased(c: Color, from: Float, to: Float): Brush {
            val stops = (0..8).map { i ->
                val t = i / 8f
                val x = ((t - from) / (to - from)).coerceIn(0f, 1f)
                t to c.copy(alpha = c.alpha * (x * x * (3 - 2 * x)))
            }.toTypedArray()
            return Brush.linearGradient(*stops, start = Offset.Zero, end = Offset(size.width, size.height))
        }
        val dishShade = eased(dishDark, 0.6f, 0f)
        val dishLit = eased(dishLight, 0.45f, 1f)
        // The blurred shadows are drawn once, into a bitmap, when the size or the state changes:
        // blurring them on every frame (the screen redraws constantly while receiving) took
        // the drawing thread to its limit and lagged the whole interface
        val w = size.width.toInt()
        val h = size.height.toInt()
        val pad = kotlin.math.ceil(d * 2.2f + 2f).toInt()
        val outer = if (!pressed && w > 0 && h > 0) {
            android.graphics.Bitmap.createBitmap(w + 2 * pad, h + 2 * pad, android.graphics.Bitmap.Config.ARGB_8888).also { bm ->
                val c = android.graphics.Canvas(bm)
                c.translate(pad + d, pad + d); c.drawPath(p, outDark)
                c.translate(-2 * d, -2 * d); c.drawPath(p, outLight)
            }.asImageBitmap()
        } else null
        val inner = if (pressed && w > 0 && h > 0) {
            android.graphics.Bitmap.createBitmap(w, h, android.graphics.Bitmap.Config.ARGB_8888).also { bm ->
                val c = android.graphics.Canvas(bm)
                val k = d * 0.7f
                c.clipPath(p)
                c.save(); c.translate(k, k); c.drawPath(f, inDark); c.restore()
                c.save(); c.translate(-k, -k); c.drawPath(f, inLight); c.restore()
            }.asImageBitmap()
        } else null
        onDrawWithContent {
            outer?.let { drawImage(it, topLeft = Offset(-pad.toFloat(), -pad.toFloat())) }
            drawContent()
            if (!pressed) {
                drawPath(path, dishShade)
                drawPath(path, dishLit)
            }
            inner?.let { drawImage(it) }
        }
    }
}

/**
 * Hosts a Material component with the effect: [modifier] (size, weight…) applies to the host,
 * which passes its minimum size on; the component draws at its visible size (its own 48 dp
 * margin is off, the host keeps the room instead). Pressed, it sinks in.
 */
@Composable
private fun NeuHost(
    modifier: Modifier,
    shape: Shape,
    interactionSource: MutableInteractionSource?,
    sunk: Boolean = false,
    content: @Composable (Modifier, MutableInteractionSource) -> Unit,
) {
    val source = interactionSource ?: remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    Box(modifier.minimumInteractiveComponentSize(), contentAlignment = Alignment.Center, propagateMinConstraints = true) {
        CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides Dp.Unspecified) {
            content(Modifier.neu(shape, pressed = pressed || sunk), source)
        }
    }
}

/** Main action (play...): the accent colour, raised like the others */
@Composable
fun FilledIconButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    shape: Shape = IconButtonDefaults.filledShape,
    colors: IconButtonColors = IconButtonDefaults.filledIconButtonColors(),
    interactionSource: MutableInteractionSource? = null,
    content: @Composable () -> Unit,
) = NeuHost(modifier, shape, interactionSource) { m, s ->
    androidx.compose.material3.FilledIconButton(onClick, m, enabled, shape, colors, s, content)
}

/** Secondary round buttons: the panel's material, the icon in the accent colour */
@Composable
fun FilledTonalIconButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    shape: Shape = IconButtonDefaults.filledShape,
    colors: IconButtonColors = IconButtonDefaults.filledTonalIconButtonColors(
        containerColor = neuSurface(),
        contentColor = MaterialTheme.colorScheme.primary,
        disabledContainerColor = neuSurface(),
    ),
    interactionSource: MutableInteractionSource? = null,
    content: @Composable () -> Unit,
) = NeuHost(modifier, shape, interactionSource) { m, s ->
    androidx.compose.material3.FilledTonalIconButton(onClick, m, enabled, shape, colors, s, content)
}

@Composable
fun Button(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    shape: Shape = ButtonDefaults.shape,
    colors: ButtonColors = ButtonDefaults.buttonColors(),
    elevation: ButtonElevation? = null,
    border: BorderStroke? = null,
    contentPadding: PaddingValues = ButtonDefaults.ContentPadding,
    interactionSource: MutableInteractionSource? = null,
    content: @Composable RowScope.() -> Unit,
) = NeuHost(modifier, shape, interactionSource) { m, s ->
    androidx.compose.material3.Button(onClick, m, enabled, shape, colors, elevation, border, contentPadding, s, content)
}

/** Secondary buttons: the panel's material, the label in the accent colour */
@Composable
fun FilledTonalButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    shape: Shape = ButtonDefaults.filledTonalShape,
    colors: ButtonColors = ButtonDefaults.filledTonalButtonColors(
        containerColor = neuSurface(),
        contentColor = MaterialTheme.colorScheme.primary,
        disabledContainerColor = neuSurface(),
    ),
    elevation: ButtonElevation? = null,
    border: BorderStroke? = null,
    contentPadding: PaddingValues = ButtonDefaults.ContentPadding,
    interactionSource: MutableInteractionSource? = null,
    content: @Composable RowScope.() -> Unit,
) = NeuHost(modifier, shape, interactionSource) { m, s ->
    androidx.compose.material3.FilledTonalButton(onClick, m, enabled, shape, colors, elevation, border, contentPadding, s, content)
}

/** Outlined: like the secondary buttons (the relief replaces the outline) */
@Composable
fun OutlinedButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    shape: Shape = ButtonDefaults.outlinedShape,
    colors: ButtonColors = ButtonDefaults.outlinedButtonColors(containerColor = neuSurface()),
    elevation: ButtonElevation? = null,
    border: BorderStroke? = null,
    contentPadding: PaddingValues = ButtonDefaults.ContentPadding,
    interactionSource: MutableInteractionSource? = null,
    content: @Composable RowScope.() -> Unit,
) = NeuHost(modifier, shape, interactionSource) { m, s ->
    androidx.compose.material3.OutlinedButton(onClick, m, enabled, shape, colors, elevation, border, contentPadding, s, content)
}

/** Chips: raised; the selected one pressed in, its label in the accent colour */
@Composable
fun FilterChip(
    selected: Boolean,
    onClick: () -> Unit,
    label: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    leadingIcon: @Composable (() -> Unit)? = null,
    trailingIcon: @Composable (() -> Unit)? = null,
    shape: Shape = FilterChipDefaults.shape,
    colors: SelectableChipColors = FilterChipDefaults.filterChipColors(
        containerColor = neuSurface(),
        selectedContainerColor = neuSurface(),
        selectedLabelColor = MaterialTheme.colorScheme.primary,
        selectedLeadingIconColor = MaterialTheme.colorScheme.primary,
        selectedTrailingIconColor = MaterialTheme.colorScheme.primary,
        disabledContainerColor = neuSurface(),
    ),
    elevation: SelectableChipElevation? = null,
    border: BorderStroke? = null,
    interactionSource: MutableInteractionSource? = null,
) = NeuHost(modifier, shape, interactionSource, sunk = selected) { m, s ->
    androidx.compose.material3.FilterChip(selected, onClick, label, m, enabled, leadingIcon, trailingIcon, shape, colors, elevation, border, s)
}
