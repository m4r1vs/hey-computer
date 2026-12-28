package io.github.m4r1vs.heycomputer.ui.card

import android.graphics.Bitmap
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.BiasAlignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.FirstBaseline
import androidx.compose.ui.layout.LastBaseline
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import io.github.m4r1vs.heycomputer.markdown.LoadedImage
import io.github.m4r1vs.heycomputer.markdown.MarkdownImages
import io.github.m4r1vs.heycomputer.ui.theme.Reforma1969FontFamily
import io.github.m4r1vs.heycomputer.widget.CardCover
import io.github.m4r1vs.heycomputer.widget.CardRoom
import io.github.m4r1vs.heycomputer.widget.FIGURE_GAP
import io.github.m4r1vs.heycomputer.widget.Figure
import io.github.m4r1vs.heycomputer.widget.FigureSize
import io.github.m4r1vs.heycomputer.widget.Scene
import io.github.m4r1vs.heycomputer.widget.figureColumns
import io.github.m4r1vs.heycomputer.widget.figureShapes
import io.github.m4r1vs.heycomputer.widget.figureWidths
import io.github.m4r1vs.heycomputer.widget.mostOfLine

/** Of words without a container in a card with a cover: they begin where those in its rows and on its picture do. */
internal val WORD_INSET = 16.dp

private val COVER_SHAPE = RoundedCornerShape(28.dp)

/** Until a scene is there. White words have to be read on it already. */
private val SCENE_GROUND = Color(0xFF26303D)

private val isDark: Boolean
    @Composable get() = MaterialTheme.colorScheme.surface.luminance() < 0.5f

/** The head of a card. [all] are the covers that can take its place: whichever is shown, what is below stays there. */
@Composable
internal fun CoverView(cover: CardCover, all: List<CardCover>) {
    val room = LocalCardRoom.current
    val photo = cover.url?.let { rememberPhoto(it) }
    Column {
        // Neither a photo nor a scene: words on a quiet ground are better than an empty picture.
        if (photo == null || photo is Photo.Missing && cover.scene == null) {
            // The pictures are calm and dark at the left, and in every language that is where the words are.
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) { SceneHead(cover, all, room) }
        } else {
            PhotoHead(cover, photo, room)
        }
        if (all.any { it.figures.isNotEmpty() }) {
            val isFading = photo == null && isDark && all.any { it.scene != null }
            Figures(cover, all, Modifier.padding(top = if (isFading) 20.dp - FADE_REST else 20.dp))
        }
    }
}

/** Words on a picture that was made for them. */
@Composable
private fun SceneHead(cover: CardCover, all: List<CardCover>, room: CardRoom) {
    // Whichever of them is shown, the head is as high as the highest needs.
    val heights = wordHeights(all, room)
    val hasNumber = all.any { it.figure != null }
    val least = (room.width * 0.45f).coerceIn(if (hasNumber) 264f else 232f, 316f).dp
    // Dark goes over into dark as if it were one. Into light it would be smoke, so there the picture has an edge.
    val isFading = isDark && all.any { it.scene != null }
    Box(Modifier.fillMaxWidth()) {
        val hasEdge = isFading && cover.scene == null
        ScenePicture(
            cover.scene,
            isFading && !hasEdge,
            Modifier.matchParentSize().padding(bottom = if (hasEdge) FADE_REST else 0.dp),
        )
        Crossfade(cover, animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(), label = "cover") { shown ->
            val color = if (shown.scene == null) MaterialTheme.colorScheme.onPrimaryContainer else Color.White
            CompositionLocalProvider(LocalContentColor provides color) {
                Column(
                    Modifier.fillMaxWidth().heightIn(min = least)
                        .padding(horizontal = WORD_INSET)
                        .padding(top = 18.dp, bottom = if (isFading) FADE - FADE_REST else 20.dp),
                    Arrangement.SpaceBetween,
                ) {
                    Over(shown, Modifier.padding(bottom = 12.dp), isSmall = !hasNumber)
                    if (!hasNumber) {
                        Name(shown, room)
                    } else {
                        NumberAndWords(shown, room, heights.max() - heights[all.indexOf(shown).coerceAtLeast(0)])
                    }
                }
            }
        }
    }
}

/** How high the words of each cover are, without its number. */
@Composable
private fun wordHeights(covers: List<CardCover>, room: CardRoom): List<Dp> {
    if (covers.size < 2) return covers.map { 0.dp }
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val density = LocalDensity.current
    val type = MaterialTheme.typography
    return remember(covers, room, measurer, density, type) {
        val beside = if (room.isWide) NUMBER_ROOM else 0f
        val width = with(density) { (room.width - 2 * WORD_INSET.value - beside).dp.roundToPx() }
        val most = Constraints(maxWidth = width.coerceAtLeast(1))
        fun height(text: String?, style: TextStyle) =
            text?.let { measurer.measure(it, style, constraints = most).size.height } ?: 0
        covers.map {
            val heights = height(it.over, type.titleMediumEmphasized) + height(it.overNote, type.bodyMedium) +
                height(it.title, type.titleLargeEmphasized) + height(it.note, type.bodyLarge)
            with(density) { heights.toDp() }
        }
    }
}

private const val NUMBER_ROOM = 180f

private val FADE = 56.dp

/** The end of a fade is not seen: what follows can begin that much earlier. */
private val FADE_REST = 16.dp
private val PHOTO_FADE = 96.dp

/** A photo can be anything, so what it shows is left alone and the words stand below it. */
@Composable
private fun PhotoHead(cover: CardCover, photo: Photo, room: CardRoom) {
    val window = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.height.toDp().value }
    // On a phone that lies on its side it would be all there is to see.
    val height = (room.width * 0.66f).coerceIn(200f, 392f).coerceAtMost(maxOf(window * 0.55f, 180f)).dp
    val isFading = isDark
    Column {
        Box(Modifier.fillMaxWidth().takingLess(if (isFading) 44.dp else 0.dp).height(height)) {
            if (photo is Photo.Missing && cover.scene != null) {
                ScenePicture(cover.scene, isFading, Modifier.fillMaxSize(), hasWords = false)
            } else {
                val ground = MaterialTheme.colorScheme.surfaceContainerHighest
                Crossfade(
                    photo,
                    Modifier.fadingOut(if (isFading) PHOTO_FADE else 0.dp).clip(COVER_SHAPE).background(ground),
                    animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(),
                    label = "photo",
                ) { shown ->
                    if (shown is Photo.Here) {
                        val bitmap = shown.image.bitmap
                        Image(
                            bitmap.asImageBitmap(),
                            cover.alt.ifEmpty { null },
                            Modifier.fillMaxSize(),
                            // What an upright photo is about is seldom in its lower half.
                            BiasAlignment(0f, if (bitmap.height > bitmap.width) -0.3f else -0.08f),
                            ContentScale.Crop,
                        )
                    } else {
                        Spacer(Modifier.fillMaxSize())
                    }
                }
            }
        }
        val shown = LocalContentColor provides MaterialTheme.colorScheme.onSurface
        CompositionLocalProvider(shown) {
            Column(Modifier.padding(horizontal = WORD_INSET).padding(top = if (isFading) 0.dp else 16.dp)) {
                Over(cover, Modifier.padding(bottom = 4.dp), isSmall = cover.figure == null, isAside = true)
                if (cover.figure == null) Name(cover, room, isBelow = true) else NumberAndWords(cover, room)
            }
        }
    }
}

private sealed interface Photo {
    data object Loading : Photo
    data object Missing : Photo
    class Here(val image: LoadedImage) : Photo
}

@Composable
private fun rememberPhoto(url: String): Photo = key(url) {
    produceState(MarkdownImages.cached(url)?.let(Photo::Here) ?: Photo.Loading) {
        if (value is Photo.Loading) value = MarkdownImages.load(url)?.let(Photo::Here) ?: Photo.Missing
    }.value
}

/** What follows comes up onto its end. */
private fun Modifier.takingLess(by: Dp) = layout { measurable, constraints ->
    val whole = measurable.measure(constraints)
    layout(whole.width, (whole.height - by.roundToPx()).coerceAtLeast(0)) { whole.place(0, 0) }
}

/** Whatever the card lies on shows through, so that no edge is seen there. */
private fun Modifier.fadingOut(height: Dp) = if (height == 0.dp) this else {
    graphicsLayer(compositingStrategy = CompositingStrategy.Offscreen).drawWithContent {
        drawContent()
        // Eased at both ends, or the eye would see a line where it begins.
        val stops = Array(FADE_STOPS + 1) { step ->
            val part = step / FADE_STOPS.toFloat()
            part to Color.Black.copy(alpha = 1 - part * part * (3 - 2 * part))
        }
        val brush = Brush.verticalGradient(*stops, startY = size.height - height.toPx(), endY = size.height)
        drawRect(brush, blendMode = BlendMode.DstIn)
    }
}

private const val FADE_STOPS = 12

/** The one that is shown stays until the next one is there. Without a [scene] it is a quiet ground in the color of the theme. */
@Composable
private fun ScenePicture(scene: Scene?, isFading: Boolean, modifier: Modifier, hasWords: Boolean = true) {
    val assets = LocalContext.current.assets
    var room by remember { mutableStateOf(IntSize.Zero) }
    var shown by remember { mutableStateOf(scene?.let(CardScenes::cached)) }
    LaunchedEffect(scene, room) {
        if (scene == null) {
            shown = null
        } else if (room != IntSize.Zero) {
            shown = CardScenes.load(assets, scene, room)
        }
    }
    val ground = if (scene == null) MaterialTheme.colorScheme.primaryContainer else SCENE_GROUND
    Crossfade(
        shown,
        modifier.onSizeChanged { room = it }
            .fadingOut(if (isFading) FADE else 0.dp)
            .clip(COVER_SHAPE)
            .background(ground)
            .drawWithContent {
                drawContent()
                if (scene != null && hasWords) scrim()
            },
        animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(),
        label = "scene",
    ) { bitmap: Bitmap? ->
        if (bitmap != null) {
            Image(
                bitmap.asImageBitmap(),
                null,
                Modifier.fillMaxSize(),
                BiasAlignment(2 * CardScenes.FOCUS - 1, 0f),
                ContentScale.Crop,
            )
        } else {
            Spacer(Modifier.fillMaxSize())
        }
    }
}

/** Shade where the words are, and none where there is something to see. */
private fun DrawScope.scrim() {
    fun shade(alpha: Float, from: Offset, to: Offset) = drawRect(
        Brush.linearGradient(
            listOf(Color.Black.copy(alpha = alpha), Color.Transparent),
            Offset(from.x * size.width, from.y * size.height),
            Offset(to.x * size.width, to.y * size.height),
        ),
    )
    shade(0.36f, Offset(0f, 1f), Offset(0.66f, 0.2f))
    shade(0.30f, Offset(0.5f, 1f), Offset(0.5f, 0.45f))
    shade(0.30f, Offset(0f, 0f), Offset(0.4f, 0.42f))
}

/** Holds white words off a bright cloud. On a quiet ground nobody sees it. */
@Composable
private fun TextStyle.onPicture(): TextStyle {
    if (LocalContentColor.current != Color.White) return this
    val blur = with(LocalDensity.current) { 9.dp.toPx() }
    return copy(shadow = Shadow(Color.Black.copy(alpha = 0.35f), Offset(0f, blur / 9), blur))
}

@Composable
private fun Over(cover: CardCover, modifier: Modifier, isSmall: Boolean, isAside: Boolean = false) {
    val type = MaterialTheme.typography
    val color = if (isAside) MaterialTheme.colorScheme.onSurfaceVariant else LocalContentColor.current
    Column(modifier) {
        cover.over?.let {
            val style = if (isSmall) type.labelLarge else type.titleMediumEmphasized
            Text(it, color = color, style = style.onPicture())
        }
        cover.overNote?.let {
            Text(it, color = color.copy(alpha = color.alpha * 0.9f), style = type.bodyMedium.onPicture())
        }
    }
}

/** What the card is about, in the face of the app's headlines. */
@Composable
private fun Name(cover: CardCover, room: CardRoom, isBelow: Boolean = false) {
    val color = LocalContentColor.current
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        cover.title?.let { said ->
            // Android breaks no word after its hyphen by itself.
            val title = said.replace(HYPHEN, "$0\u200B")
            val width = room.inside(2 * WORD_INSET.value).width.dp
            Text(title, Modifier.semantics { heading() }, style = nameStyle(title, width, isBelow).onPicture())
        }
        cover.note?.let {
            val aside = if (isBelow) MaterialTheme.colorScheme.onSurfaceVariant else color.copy(alpha = 0.92f)
            Text(it, color = aside, style = MaterialTheme.typography.bodyLarge.onPicture())
        }
    }
}

/** As large as it can be without breaking a word, in two lines, or in three small ones. */
@Composable
private fun nameStyle(title: String, width: Dp, isBelow: Boolean): TextStyle {
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val density = LocalDensity.current
    return remember(title, width, isBelow, density, measurer) {
        val room = with(density) { width.roundToPx() }
        val words = title.split(' ', '\u200B')
        val styles = (if (isBelow) BELOW_SIZES else NAME_SIZES).map { size ->
            TextStyle(
                fontFamily = Reforma1969FontFamily,
                fontWeight = FontWeight.Bold,
                fontSize = size.sp,
                lineHeight = 1.12.em,
                letterSpacing = (-0.01).em,
                hyphens = Hyphens.None,
            )
        }
        styles.firstOrNull { style ->
            val lines = if (style.fontSize.value > 32) 2 else 3
            words.all { measurer.measure(it, style, softWrap = false).size.width <= room } &&
                measurer.measure(title, style, constraints = Constraints(maxWidth = room)).lineCount <= lines
        } ?: styles.last().copy(hyphens = Hyphens.Auto)
    }
}

private val HYPHEN = Regex("(?<=\\p{L})-(?=\\p{L})")

private val NAME_SIZES = listOf(52, 44, 38, 32, 28, 24)
private val BELOW_SIZES = listOf(42, 38, 34, 30, 26)

/**
 * The large number, and what it means: beside it where there is room, else below it. Another cover needs the [reserve],
 * so that nothing below moves when that one is chosen.
 */
@Composable
private fun NumberAndWords(cover: CardCover, room: CardRoom, reserve: Dp = 0.dp) {
    val type = MaterialTheme.typography
    val words = @Composable { modifier: Modifier ->
        Column(modifier) {
            cover.title?.let {
                Text(it, Modifier.semantics { heading() }, style = type.titleLargeEmphasized.onPicture())
            }
            cover.note?.let {
                Text(it, color = LocalContentColor.current.copy(alpha = 0.92f), style = type.bodyLarge.onPicture())
            }
        }
    }
    if (room.isWide) {
        Row(Modifier.padding(top = reserve), Arrangement.spacedBy(20.dp)) {
            Number(cover.figure, Modifier.alignBy(LastBaseline))
            words(Modifier.weight(1f).alignBy(LastBaseline))
        }
    } else {
        Column(Modifier.padding(top = reserve)) {
            Number(cover.figure)
            words(Modifier)
        }
    }
}

private val CardRoom.isWide: Boolean get() = width >= 470 * fontScale.coerceAtLeast(1f)

/** The sign of a degree is made for text, and too large beside a large number. */
@Composable
private fun Number(figure: String?, modifier: Modifier = Modifier) {
    // Where the number of a day is not known, its place stays free, or the head would shrink.
    val text = figure ?: "0"
    val isKnown = figure != null
    val isDegree = text.endsWith('°')
    val style = TextStyle(
        fontFamily = Reforma1969FontFamily,
        fontWeight = FontWeight.Normal,
        fontSize = 104.sp,
        // Its lines are far higher than its digits.
        lineHeight = 0.84.em,
        lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
        letterSpacing = (-0.03).em,
        fontFeatureSettings = "'lnum'",
    ).onPicture()
    val spoken = if (isKnown) Modifier.semantics(mergeDescendants = true) {} else Modifier.alpha(0f).clearAndSetSemantics {}
    Row(modifier.then(spoken)) {
        val digits = buildAnnotatedString {
            val number = if (isDegree) text.dropLast(1) else text
            // As large as the digits it would be a dash.
            if (number.startsWith(MINUS)) withStyle(MINUS_STYLE) { append(MINUS) }
            append(number.removePrefix(MINUS.toString()))
        }
        Text(digits, Modifier.alignBy(FirstBaseline), maxLines = 1, softWrap = false, style = style)
        if (isDegree) {
            Text(
                "°",
                // Its top is that of the digits.
                Modifier.padding(top = with(LocalDensity.current) { 13.sp.toDp() }),
                maxLines = 1,
                softWrap = false,
                style = style.copy(fontSize = 62.sp, lineHeight = 0.7.em),
            )
        }
    }
}

private const val MINUS = '−'

private val MINUS_STYLE = SpanStyle(fontSize = 0.62.em, baselineShift = BaselineShift(0.12f))

/** A few numbers beside each other, each below the word for it. Where they have no room for that, each has a line. */
@Composable
private fun Figures(cover: CardCover, all: List<CardCover>, modifier: Modifier) {
    val room = LocalCardRoom.current.inside(2 * WORD_INSET.value)
    val sizes = figureSizes(all)
    val widths = remember(sizes) { sizes.map { figures -> figures.map { it.width } } }
    val columns = remember(widths, room) { widths.map(room::figureColumns) }
    val figures = @Composable { shown: CardCover ->
        val index = all.indexOf(shown).coerceAtLeast(0)
        val own = remember(widths, room, index) { room.figureWidths(widths[index], columns[index]) }
        FigureGrid(shown.figures, columns[index], own, room.mostOfLine)
    }
    Box(modifier.padding(horizontal = WORD_INSET)) {
        // Whichever of them is shown, what is below stays there: the room is that of the highest.
        val shapes = remember(sizes, room) { room.figureShapes(sizes) }
        for (shape in shapes) Box(Modifier.alpha(0f).clearAndSetSemantics {}) { figures(all[shape]) }
        Crossfade(cover, animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(), label = "figures") { figures(it) }
    }
}

@Composable
private fun FigureGrid(figures: List<Figure>, columns: Int, widths: List<Float>, mostOfLine: Float) {
    val isListed = columns == 1 && figures.size > 1
    Column(verticalArrangement = Arrangement.spacedBy(if (isListed) 8.dp else 12.dp)) {
        for (line in figures.chunked(columns)) {
            when {
                isListed -> FigureLine(line.single(), mostOfLine)
                columns == 1 -> FigureView(line.single(), Modifier)
                else -> Row(horizontalArrangement = Arrangement.spacedBy(FIGURE_GAP.dp)) {
                    line.forEachIndexed { index, figure ->
                        FigureView(figure, Modifier.width(widths[index].dp))
                    }
                }
            }
        }
    }
}

/** Of the figures of each cover, in dp. */
@Composable
private fun figureSizes(covers: List<CardCover>): List<List<FigureSize>> {
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val density = LocalDensity.current
    val type = MaterialTheme.typography
    return remember(covers, measurer, density, type) {
        covers.map { cover ->
            cover.figures.map { figure ->
                val label = measurer.measure(figure.label, type.bodyMedium, softWrap = false)
                val value = measurer.measure(valueOf(figure, type.bodyMedium.toSpanStyle()), type.titleMediumEmphasized, softWrap = false)
                // Rounded up, or the last letter would wrap.
                with(density) { FigureSize(label.size.width.toDp().value + 1, value.size.width.toDp().value + 1) }
            }
        }
    }
}

private fun valueOf(figure: Figure, ofUnit: SpanStyle) = buildAnnotatedString {
    append(figure.value)
    figure.unit?.let { withStyle(ofUnit) { append("\u00A0$it") } }
}

@Composable
private fun FigureView(figure: Figure, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    Column(modifier.semantics(mergeDescendants = true) {}) {
        Text(figure.label, color = colors.onSurfaceVariant, style = type.bodyMedium)
        Text(
            valueOf(figure, type.bodyMedium.toSpanStyle().copy(color = colors.onSurfaceVariant)),
            color = colors.onSurface,
            style = type.titleMediumEmphasized,
        )
    }
}

/** The word at the start of the line, and the number at its end. */
@Composable
private fun FigureLine(figure: Figure, mostOfLine: Float) {
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    Row(
        Modifier.fillMaxWidth().semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(FIGURE_GAP.dp),
    ) {
        Text(figure.label, Modifier.weight(1f).alignByBaseline(), color = colors.onSurfaceVariant, style = type.bodyMedium)
        Text(
            valueOf(figure, type.bodyMedium.toSpanStyle().copy(color = colors.onSurfaceVariant)),
            Modifier.alignByBaseline().widthIn(max = mostOfLine.dp),
            color = colors.onSurface,
            textAlign = TextAlign.End,
            style = type.titleMediumEmphasized,
        )
    }
}
