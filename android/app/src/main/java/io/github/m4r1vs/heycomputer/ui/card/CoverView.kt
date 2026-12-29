package io.github.m4r1vs.heycomputer.ui.card

import android.graphics.Bitmap
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.Crossfade
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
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
import androidx.compose.material3.Typography
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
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
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.FirstBaseline
import androidx.compose.ui.layout.LastBaseline
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import io.github.m4r1vs.heycomputer.markdown.MarkdownImages
import io.github.m4r1vs.heycomputer.ui.theme.familyOf
import io.github.m4r1vs.heycomputer.widget.CardCover
import io.github.m4r1vs.heycomputer.widget.CardPhotos
import io.github.m4r1vs.heycomputer.widget.CardRoom
import io.github.m4r1vs.heycomputer.widget.FIGURE_GAP
import io.github.m4r1vs.heycomputer.widget.Figure
import io.github.m4r1vs.heycomputer.widget.FigureSize
import io.github.m4r1vs.heycomputer.widget.Hours
import io.github.m4r1vs.heycomputer.widget.MOST_LAP
import io.github.m4r1vs.heycomputer.widget.Scene
import io.github.m4r1vs.heycomputer.widget.StoredPhoto
import io.github.m4r1vs.heycomputer.widget.Track
import io.github.m4r1vs.heycomputer.widget.fadeAt
import io.github.m4r1vs.heycomputer.widget.figureColumns
import io.github.m4r1vs.heycomputer.widget.figureShapes
import io.github.m4r1vs.heycomputer.widget.figureWidths
import io.github.m4r1vs.heycomputer.widget.headHeight
import io.github.m4r1vs.heycomputer.widget.isDrawn
import io.github.m4r1vs.heycomputer.widget.mostOfLine
import io.github.m4r1vs.heycomputer.widget.numberHeight
import kotlin.math.roundToInt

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
    val track = cover.track
    val hours = cover.hours
    val height = photoHeight(room)
    val photo = if (track == null && hours == null) rememberPhoto(cover, room, height) else Photo.Missing
    Column {
        if (track != null) {
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) { TrackHead(cover, track, room) }
        } else if (hours != null) {
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) { HoursHead(cover, hours, room) }
        } else {
            Closing(photo is Photo.Missing) { isMissing ->
                if (!isMissing) {
                    PhotoHead(cover, (photo as? Photo.Here)?.image, height, room)
                } else if (all.all { it.scene == null }) {
                    BareHead(cover, all, room)
                } else {
                    // The pictures are calm and dark at the left, and in every language that is where the words are.
                    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) { SceneHead(cover, all, room) }
                }
            }
        }
        if (all.any { it.figures.isNotEmpty() }) {
            val isFading = photo is Photo.Missing && isDark && all.any { it.scene != null }
            Figures(cover, all, Modifier.padding(top = if (isFading) 20.dp - FADE_REST else 20.dp))
        }
    }
}

/** An overview in the color of the theme, which sets it apart from what is below it. */
@Composable
private fun Overview(content: @Composable ColumnScope.() -> Unit) {
    val colors = MaterialTheme.colorScheme
    CompositionLocalProvider(LocalContentColor provides colors.onPrimaryContainer) {
        Column(
            Modifier.fillMaxWidth().clip(COVER_SHAPE).background(colors.primaryContainer).padding(top = 18.dp, bottom = 20.dp),
            content = content,
        )
    }
}

/** What it is about, and below that how far it has come. */
@Composable
private fun TrackHead(cover: CardCover, track: Track, room: CardRoom) {
    Overview {
        Column(Modifier.padding(horizontal = WORD_INSET)) {
            // The name of a merge request can be a paragraph, and it is a tap away.
            Over(cover, Modifier.padding(bottom = 12.dp), isSmall = false, most = if (room.isWide) 3 else 5)
            Name(cover, room, isBrief = true)
        }
        TrackView(track, Modifier.padding(top = 16.dp))
    }
}

/** When it is, and below that what is planned then. */
@Composable
private fun HoursHead(cover: CardCover, hours: Hours, room: CardRoom) {
    Overview {
        Column(Modifier.padding(horizontal = WORD_INSET)) {
            Over(cover, Modifier.padding(bottom = 14.dp), isSmall = false)
            if (cover.figure == null) Name(cover, room) else NumberAndWords(cover, rememberNumber(cover, room))
        }
        if (hours.isDrawn) HoursView(hours, Modifier.padding(top = 14.dp))
    }
}

/** Without a picture. An empty place would only say that one is missing, so the words stand on the card itself. */
@Composable
private fun BareHead(cover: CardCover, all: List<CardCover>, room: CardRoom) {
    val heights = rememberHeights(all, room, gap = 14.dp)
    CompositionLocalProvider(LocalContentColor provides MaterialTheme.colorScheme.onSurface) {
        Crossfade(cover, animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(), label = "cover") { shown ->
            Column(
                Modifier.fillMaxWidth().padding(horizontal = WORD_INSET).padding(top = 8.dp).heightIn(min = heights?.highest ?: 0.dp),
                Arrangement.SpaceBetween,
            ) {
                Over(shown, Modifier.padding(bottom = if (heights != null) 14.dp else 4.dp), isSmall = heights == null)
                if (heights == null) {
                    Name(shown, room, isBare = true)
                } else {
                    NumberAndWords(shown, rememberNumber(shown, room), isBare = true)
                }
            }
        }
    }
}

/** Words on a picture that was made for them. One of [all] can have none: it keeps the room, and has the ground of the card. */
@Composable
private fun SceneHead(cover: CardCover, all: List<CardCover>, room: CardRoom) {
    val heights = rememberHeights(all, room, gap = 12.dp)
    val ofPicture = (room.width * 0.45f).coerceIn(if (heights != null) 264f else 232f, 316f).dp
    // Dark goes over into dark as if it were one. Into light it would be smoke, so there the picture has an edge.
    val isFading = isDark && all.any { it.scene != null }
    val bottom = if (isFading) FADE - FADE_REST else 20.dp
    val least = maxOf(ofPicture - 18.dp - bottom, heights?.highest ?: 0.dp)
    Box(Modifier.fillMaxWidth()) {
        ScenePicture(cover.scene, isFading, Modifier.matchParentSize())
        Crossfade(cover, animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(), label = "cover") { shown ->
            val isBare = shown.scene == null
            val color = if (isBare) MaterialTheme.colorScheme.onSurface else Color.White
            CompositionLocalProvider(LocalContentColor provides color) {
                Column(
                    Modifier.fillMaxWidth().padding(horizontal = WORD_INSET).padding(top = 18.dp, bottom = bottom)
                        .heightIn(min = least),
                    Arrangement.SpaceBetween,
                ) {
                    Over(shown, Modifier.padding(bottom = 12.dp), isSmall = heights == null)
                    if (heights == null) {
                        Name(shown, room, isBare = isBare)
                    } else {
                        val number = remember(shown, heights, isBare, least) {
                            if (isBare) heights.largePlan(shown, least) else heights.numberPlan(shown, NUMBERS)
                        }
                        NumberAndWords(shown, number, isBare)
                    }
                }
            }
        }
    }
}

/**
 * How high each of [covers] is, from its first word to its last with [gap] below the first. Null if they have no number:
 * then none of them can take the place of another.
 */
@Composable
private fun rememberHeights(covers: List<CardCover>, room: CardRoom, gap: Dp): HeadHeights? {
    if (covers.none { it.figure != null }) return null
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val density = LocalDensity.current
    val type = MaterialTheme.typography
    return remember(covers, room, gap, measurer, density, type) { HeadHeights(covers, room, gap, type, measurer, density) }
}

private class HeadHeights(
    covers: List<CardCover>, private val room: CardRoom, private val gap: Dp, private val type: Typography,
    private val measurer: TextMeasurer, private val density: Density,
) {
    /** Whichever of them is shown, the head is that high, so that nothing below it moves. */
    val highest: Dp = with(density) { covers.maxOf { heightOf(it, numberPlan(it, NUMBERS)) }.toDp() }

    fun numberPlan(cover: CardCover, sizes: List<Float>) = numberPlan(cover, room, sizes, measurer, density)

    /** Where there is no picture, the number takes some of its room, as far as the head stays in [most]. */
    fun largePlan(cover: CardCover, most: Dp): NumberPlan {
        val large = LARGE_NUMBERS.map { numberPlan(cover, listOf(it)) }
        return large.firstOrNull { it.fits && heightOf(cover, it) <= with(density) { most.roundToPx() } } ?: numberPlan(cover, NUMBERS)
    }

    private fun heightOf(cover: CardCover, number: NumberPlan): Int = with(density) {
        fun measure(text: String?, style: TextStyle, width: Float) = text?.let {
            measurer.measure(it, style, constraints = Constraints(maxWidth = width.dp.roundToPx().coerceAtLeast(1)))
        }
        val whole = room.inside(2 * WORD_INSET.value).width
        val above = listOfNotNull(
            measure(cover.over, type.titleMediumEmphasized, whole),
            measure(cover.overNote, type.bodyMedium, whole),
        ).sumOf { it.size.height }
        val words = listOfNotNull(
            measure(cover.title, type.titleLargeEmphasized.balanced(cover.title.orEmpty(), number.words), number.words.width),
            measure(cover.note, type.bodyLarge.balanced(cover.note.orEmpty(), number.words), number.words.width),
        )
        val below = words.lastOrNull()?.let { it.size.height - it.lastBaseline.roundToInt() } ?: 0
        above + gap.roundToPx() +
            headHeight(numberHeight(number.size.sp.toPx()) + if (number.isBeside) 0 else NUMBER_GAP.roundToPx(), words.sumOf { it.size.height }, below, number.isBeside)
    }
}

private val FADE = 56.dp

/** The end of a fade is not seen: what follows can begin that much earlier. */
private val FADE_REST = 16.dp
private val PHOTO_FADE = 96.dp

/** So far up onto a photo the words come. It can be white, and they as well. */
private val PHOTO_LAP = PHOTO_FADE * MOST_LAP

/**
 * The head of a card that a photo was announced for. Its room is there from the start, so that nothing moves when it
 * comes. If there is none after all, the card becomes one without a photo, once.
 */
@Composable
private fun Closing(isMissing: Boolean, content: @Composable (isMissing: Boolean) -> Unit) {
    val scroll by rememberUpdatedState(LocalScrollBy.current)
    val place = remember { HeadPlace() }
    val motion = MaterialTheme.motionScheme
    AnimatedContent(
        isMissing,
        // Who reads on below it must not see any of it.
        Modifier.onGloballyPositioned { head -> place.move(head)?.let { scroll(it) } },
        transitionSpec = {
            val size = if (place.isPassed) snap() else motion.defaultSpatialSpec<IntSize>()
            fadeIn(motion.defaultEffectsSpec()) togetherWith fadeOut(motion.fastEffectsSpec()) using SizeTransform { _, _ -> size }
        },
        contentAlignment = Alignment.BottomStart,
        label = "photo",
    ) { content(it) }
}

/** Where the head of a card was last. */
private class HeadPlace {
    /** Its upper edge has left the screen. */
    var isPassed = false
        private set
    private var height = -1

    /** How far what is below has to go back, if the head has changed out of sight. */
    fun move(head: LayoutCoordinates): Float? {
        val grown = if (height < 0 || !isPassed) 0 else head.size.height - height
        height = head.size.height
        val top = head.positionInWindow().y
        val seen = head.boundsInWindow()
        isPassed = if (seen.isEmpty) top < 0 else seen.top > top + 1
        return grown.takeIf { it != 0 }?.toFloat()
    }
}

/** Scrolls what an answer is in by some pixels at once. */
internal val LocalScrollBy = staticCompositionLocalOf<(Float) -> Unit> { {} }

internal val LocalStoredPhoto = staticCompositionLocalOf<StoredPhoto?> { null }

@Composable
private fun photoHeight(room: CardRoom): Dp {
    val window = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.height.toDp().value }
    // On a phone that lies on its side it would be all there is to see.
    return (room.width * 0.66f).coerceIn(200f, 392f).coerceAtMost(maxOf(window * 0.55f, 180f)).dp
}

/** A photo can be anything, so what it shows is left alone and the words stand below it. */
@Composable
private fun PhotoHead(cover: CardCover, photo: ImageBitmap?, height: Dp, room: CardRoom) {
    val isFading = isDark
    Column {
        // Until it is here its place has the color of the card: a box would say more than the words.
        Crossfade(
            photo,
            Modifier.fillMaxWidth().takingLess(if (isFading) PHOTO_LAP else 0.dp).height(height),
            animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(),
            label = "photo",
        ) { shown ->
            if (shown == null) {
                Spacer(Modifier.fillMaxSize())
            } else {
                Image(
                    shown,
                    cover.alt.ifEmpty { null },
                    Modifier.fillMaxSize().fadingOut(if (isFading) PHOTO_FADE else 0.dp).clip(COVER_SHAPE),
                    // What an upright photo is about is seldom in its lower half.
                    BiasAlignment(0f, if (shown.height > shown.width) -0.3f else -0.08f),
                    ContentScale.Crop,
                )
            }
        }
        val shown = LocalContentColor provides MaterialTheme.colorScheme.onSurface
        CompositionLocalProvider(shown) {
            Column(Modifier.padding(horizontal = WORD_INSET).padding(top = if (isFading) 0.dp else 16.dp)) {
                Over(cover, Modifier.padding(bottom = 4.dp), isSmall = cover.figure == null, isAside = true)
                if (cover.figure == null) Name(cover, room, isBelow = true) else NumberAndWords(cover, rememberNumber(cover, room))
            }
        }
    }
}

private sealed interface Photo {
    /** Announced, and on its way. */
    data object Coming : Photo

    /** Never announced, or there is none after all. */
    data object Missing : Photo

    class Here(val image: ImageBitmap) : Photo
}

private fun photoOf(image: ImageBitmap?) = if (image == null) Photo.Missing else Photo.Here(image)

@Composable
private fun rememberPhoto(cover: CardCover, room: CardRoom, height: Dp): Photo {
    val stored = LocalStoredPhoto.current
    val url = cover.url
    return when {
        url != null -> key(url) {
            val first = remember {
                val here = MarkdownImages.cached(url)?.bitmap?.asImageBitmap()
                // Or it would fold up again each time the card is scrolled back.
                if (here == null && stored?.photos?.hasFailed(url) != true) Photo.Coming else photoOf(here)
            }
            produceState(first) {
                if (value !is Photo.Coming) return@produceState
                value = photoOf(MarkdownImages.load(url)?.bitmap?.asImageBitmap())
                if (value is Photo.Missing) stored?.photos?.fail(url)
            }.value
        }
        cover.stored && stored != null -> key(stored.key) {
            val window = LocalWindowInfo.current.containerSize
            // Large enough for when the phone is turned as well.
            val least = (maxOf(window.width, window.height) / CardPhotos.ENOUGH).roundToInt()
            val size = with(LocalDensity.current) { IntSize(maxOf(room.width.dp.roundToPx(), least), height.roundToPx()) }
            val first = remember {
                val here = stored.photos.seen(stored.key)
                if (here == null && !stored.photos.isMissing(stored.key, stored.rev)) Photo.Coming else photoOf(here)
            }
            // The one of the version before stays until it is known whether this one has another.
            produceState(first, stored, size) {
                value = photoOf(stored.photos.load(stored.key, stored.rev, size))
            }.value
        }
        else -> Photo.Missing
    }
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
        val stops = Array(FADE_STOPS + 1) { step ->
            val part = step / FADE_STOPS.toFloat()
            part to Color.Black.copy(alpha = fadeAt(part))
        }
        val brush = Brush.verticalGradient(*stops, startY = size.height - height.toPx(), endY = size.height)
        drawRect(brush, blendMode = BlendMode.DstIn)
    }
}

private const val FADE_STOPS = 12

/** The one that is shown stays until the next one is there. Without a [scene] there is nothing. */
@Composable
private fun ScenePicture(scene: Scene?, isFading: Boolean, modifier: Modifier) {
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
    val presence by animateFloatAsState(
        if (scene == null) 0f else 1f, MaterialTheme.motionScheme.defaultEffectsSpec(), label = "presence",
    )
    Crossfade(
        shown,
        modifier.onSizeChanged { room = it }
            .fadingOut(if (isFading) FADE else 0.dp)
            .clip(COVER_SHAPE)
            .drawWithContent {
                drawRect(SCENE_GROUND, alpha = presence)
                drawContent()
                scrim(presence)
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
private fun DrawScope.scrim(presence: Float) {
    fun shade(alpha: Float, from: Offset, to: Offset) = drawRect(
        Brush.linearGradient(
            listOf(Color.Black.copy(alpha = alpha), Color.Transparent),
            Offset(from.x * size.width, from.y * size.height),
            Offset(to.x * size.width, to.y * size.height),
        ),
        alpha = presence,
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
private fun Over(cover: CardCover, modifier: Modifier, isSmall: Boolean, isAside: Boolean = false, most: Int = Int.MAX_VALUE) {
    val type = MaterialTheme.typography
    val color = if (isAside) MaterialTheme.colorScheme.onSurfaceVariant else LocalContentColor.current
    Column(modifier) {
        cover.over?.let {
            val style = if (isSmall) type.labelLarge else type.titleMediumEmphasized
            Text(it, color = color, style = style.onPicture(), maxLines = most, overflow = TextOverflow.Ellipsis)
        }
        cover.overNote?.let {
            Text(it, color = color.copy(alpha = color.alpha * 0.9f), style = type.bodyMedium.onPicture())
        }
    }
}

/** What the card is about, in the face of the app's headlines. If it [isBrief], one smaller line is better than two. */
@Composable
private fun Name(
    cover: CardCover, room: CardRoom, isBelow: Boolean = false, isBrief: Boolean = false, isBare: Boolean = false,
) {
    val color = LocalContentColor.current
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        cover.title?.let { said ->
            val title = breakingAtHyphens(said)
            val width = room.inside(2 * WORD_INSET.value).width.dp
            val style = nameStyle(title, width, isBelow, isBrief).onPicture()
            Text(title, Modifier.semantics { heading() }, if (isBare) MaterialTheme.colorScheme.primary else color, style = style)
        }
        cover.note?.let {
            val aside = if (isBelow || isBare) MaterialTheme.colorScheme.onSurfaceVariant else color.copy(alpha = 0.92f)
            Text(it, color = aside, style = MaterialTheme.typography.bodyLarge.onPicture())
        }
    }
}

/** As large as it can be without breaking a word, in two lines, or in three small ones. */
@Composable
private fun nameStyle(title: String, width: Dp, isBelow: Boolean, isBrief: Boolean): TextStyle {
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val density = LocalDensity.current
    return remember(title, width, isBelow, isBrief, density, measurer) {
        val room = with(density) { width.roundToPx() }
        val words = title.split(' ', '\u200B')
        val family = familyOf(title)
        val styles = (if (isBelow) BELOW_SIZES else NAME_SIZES).map { size ->
            TextStyle(
                fontFamily = family,
                fontWeight = FontWeight.Bold,
                fontSize = size.sp,
                lineHeight = 1.12.em,
                letterSpacing = (-0.01).em,
                hyphens = Hyphens.None,
            )
        }
        val inOneLine = if (!isBrief) null else styles.firstOrNull {
            it.fontSize.value >= LEAST_BRIEF && measurer.measure(title, it, softWrap = false).size.width <= room
        }
        inOneLine ?: styles.firstOrNull { style ->
            val lines = if (style.fontSize.value > 32) 2 else 3
            words.all { measurer.measure(it, style, softWrap = false).size.width <= room } &&
                measurer.measure(title, style, constraints = Constraints(maxWidth = room)).lineCount <= lines
        } ?: styles.last().copy(hyphens = Hyphens.Auto)
    }
}

private val NAME_SIZES = listOf(52, 44, 38, 32, 28, 24)
private const val LEAST_BRIEF = 32
private val BELOW_SIZES = listOf(42, 38, 34, 30, 26)

/** The large number, and what it means: beside it where there is room, else below it. */
@Composable
private fun NumberAndWords(cover: CardCover, number: NumberPlan, isBare: Boolean = false) {
    val type = MaterialTheme.typography
    val words = @Composable { modifier: Modifier ->
        Column(modifier) {
            cover.title?.let {
                val style = type.titleLargeEmphasized.balanced(it, number.words)
                Text(it, Modifier.semantics { heading() }, style = style.onPicture())
            }
            cover.note?.let {
                val color = if (isBare) MaterialTheme.colorScheme.onSurfaceVariant else LocalContentColor.current.copy(alpha = 0.92f)
                Text(it, color = color, style = type.bodyLarge.balanced(it, number.words).onPicture())
            }
        }
    }
    val color = if (isBare) MaterialTheme.colorScheme.primary else LocalContentColor.current
    if (number.isBeside) {
        Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
            Number(cover.figure, Modifier.alignBy(LastBaseline), number.size, color)
            words(Modifier.weight(1f).alignBy(LastBaseline))
        }
    } else {
        Column(verticalArrangement = Arrangement.spacedBy(NUMBER_GAP)) {
            Number(cover.figure, Modifier, number.size, color)
            words(Modifier)
        }
    }
}

private val CardRoom.isWide: Boolean get() = width >= 470 * fontScale.coerceAtLeast(1f)

private const val LEAST_BESIDE = 160f
private val NUMBER_GAP = 6.dp
private val NUMBERS = listOf(104f, 83f, 64f, 52f)
private val LARGE_NUMBERS = listOf(156f, 130f)

/** The number of a head in sp, and the room for the [words] with it. */
private class NumberPlan(val size: Float, val fits: Boolean, val isBeside: Boolean, val words: CardRoom)

/** With the largest of [sizes] that the number fits with. */
private fun numberPlan(
    cover: CardCover, room: CardRoom, sizes: List<Float>, measurer: TextMeasurer, density: Density,
): NumberPlan = with(density) {
    val text = cover.figure ?: "0"
    val most = room.inside(2 * WORD_INSET.value).width
    fun widthOf(size: Float): Float {
        val digits = measurer.measure(digits(text.removeSuffix("°")), numberStyle(text, size), softWrap = false).size.width
        return digits.toDp().value + if (text.endsWith('°')) (0.25f * size).sp.toDp().value else 0f
    }
    val size = sizes.firstOrNull { widthOf(it) <= most } ?: sizes.last()
    val width = widthOf(size)
    val beside = most - width - 20
    // The numbers of a course differ in width, and its words should not jump. That of a calendar is alone.
    val isBeside = if (cover.hours == null) room.isWide else beside >= LEAST_BESIDE * room.fontScale.coerceAtLeast(1f)
    NumberPlan(size, fits = width <= most, isBeside, room.copy(width = if (isBeside) beside else most))
}

@Composable
private fun rememberNumber(cover: CardCover, room: CardRoom): NumberPlan {
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val density = LocalDensity.current
    return remember(cover, room, density, measurer) { numberPlan(cover, room, NUMBERS, measurer, density) }
}

private fun numberStyle(text: String, size: Float) = TextStyle(
    fontFamily = familyOf(text),
    fontWeight = FontWeight.Normal,
    fontSize = size.sp,
    // Its lines are far higher than its digits.
    lineHeight = 0.84.em,
    lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
    letterSpacing = (-0.03).em,
    fontFeatureSettings = "'lnum'",
)

/** Signs are made for text, so among large digits they are too large or too low. */
private fun digits(number: String) = buildAnnotatedString {
    number.forEachIndexed { index, sign ->
        when {
            sign == MINUS && index == 0 -> withStyle(MINUS_STYLE) { append(sign) }
            sign == ':' || sign == '–' -> withStyle(BETWEEN_STYLE) { append(sign) }
            else -> append(sign)
        }
    }
}

/**
 * The font leaves half a line above its digits, which would be a hole below the words there, so it is as high as its
 * digits are, and stands on their baseline. The sign of a degree is too large as well, and has no part in either.
 */
@Composable
private fun Number(figure: String?, modifier: Modifier, size: Float, color: Color) {
    // Where the number of a day is not known, its place stays free, or the head would shrink.
    val text = figure ?: "0"
    val style = numberStyle(text, size).copy(color = color).onPicture()
    val spoken = if (figure != null) Modifier.semantics(mergeDescendants = true) {} else Modifier.alpha(0f).clearAndSetSemantics {}
    Layout(
        content = {
            Text(digits(text.removeSuffix("°")), maxLines = 1, softWrap = false, style = style)
            if (text.endsWith('°')) {
                Text("°", maxLines = 1, softWrap = false, style = style.copy(fontSize = (0.6f * size).sp, lineHeight = 0.7.em))
            }
        },
        modifier.then(spoken),
    ) { measurables, constraints ->
        val parts = measurables.map { it.measure(constraints.copy(minWidth = 0, minHeight = 0)) }
        val digits = parts.first()
        val height = numberHeight(size.sp.toPx())
        val top = height - digits[FirstBaseline]
        layout(parts.sumOf { it.width }, height, mapOf(FirstBaseline to height, LastBaseline to height)) {
            digits.place(0, top)
            // Its top is that of the digits.
            parts.getOrNull(1)?.place(digits.width, top + (size / 8).sp.roundToPx())
        }
    }
}

private const val MINUS = '−'

/** At the middle of the digits, and not of small letters. */
private val BETWEEN_STYLE = SpanStyle(baselineShift = BaselineShift(0.12f))

/** As large as the digits it would be a dash. */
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
