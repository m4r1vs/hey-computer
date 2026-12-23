package io.github.m4r1vs.heycomputer.markdown

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.PlatformTextStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.intl.LocaleList
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextMotion
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import io.github.m4r1vs.heycomputer.R
import io.github.m4r1vs.heycomputer.ui.theme.Reforma1969FontFamily

/*
 * The look of an answer: `assets/viewer.css` as `assets/macos-canvas.css` changes it. Numbers in the
 * markdown package are the ones of those files, in their units.
 */

/** `html { font-size: 10pt }` */
internal const val REM = 40f / 3f

internal val Float.rem: Dp get() = (this * REM).dp
internal val Float.remText: TextUnit get() = (this * REM).sp

internal val JetBrainsMonoFontFamily = FontFamily(
    Font(R.font.jetbrains_mono_regular, FontWeight.Normal, FontStyle.Normal),
    Font(R.font.jetbrains_mono_italic, FontWeight.Normal, FontStyle.Italic),
    Font(R.font.jetbrains_mono_bold, FontWeight.Bold, FontStyle.Normal),
    Font(R.font.jetbrains_mono_bold_italic, FontWeight.Bold, FontStyle.Italic),
)

@Immutable
data class MarkdownTheme(
    val isDark: Boolean,
    val accent: Color,
    val link: Color,
) {
    private fun pick(light: Long, dark: Long) = Color(if (isDark) dark else light)

    /** The paper of the desktop viewer. Not drawn, since an answer lies on the given surface. */
    val page = pick(0xFFF2F0E5, 0xFF100F0F)
    val text = pick(0xFF100F0F, 0xFFEBE1E1)
    internal val secondaryText = pick(0xFF6B7280, 0xFF9CA3AF)
    internal val mutedText = pick(0xFF6F6E69, 0xFF878580)
    private val raised = pick(0xFFFFFCF0, 0xFF1C1B1A)
    private val recessed = pick(0xFFE6E4D9, 0xFF282726)

    private val red = pick(0xFFAF3029, 0xFFD14D41)
    private val orange = pick(0xFFBC5215, 0xFFDA702C)
    private val yellow = pick(0xFFAD8301, 0xFFD0A215)
    private val green = pick(0xFF66800B, 0xFF879A39)
    private val cyan = pick(0xFF24837B, 0xFF3AA99F)
    private val blue = pick(0xFF205EA6, 0xFF4385BE)
    private val purple = pick(0xFF5E409D, 0xFF8B7EC8)
    private val magenta = pick(0xFFA02F6F, 0xFFCE5D97)

    internal val surface = raised.copy(alpha = 0.72f)
    internal val strongSurface = raised.copy(alpha = if (isDark) 0.82f else 0.84f)
    internal val subtleSurface = recessed.copy(alpha = 0.52f)
    internal val hairline = text.copy(alpha = if (isDark) 0.09f else 0.08f)
    internal val cardBorder = accent.copy(alpha = 0.18f)
    internal val strongBorder = text.copy(alpha = if (isDark) 0.22f else 0.18f)
    internal val highlight = Color.White.copy(alpha = if (isDark) 0.06f else 0.52f)
    internal val inlineCode = secondaryText.copy(alpha = 0.12f)
    internal val lineNumber = secondaryText.copy(alpha = 0.65f)
    internal val scrollThumb = secondaryText.copy(alpha = 0.24f)

    /** `--shadow-soft` */
    internal val shadows = if (isDark) {
        listOf(BoxShadow(2.dp, 12.dp, Color.Black.copy(alpha = 0.28f)))
    } else {
        listOf(
            BoxShadow(2.dp, 10.dp, Color(0xFF100F0F).copy(alpha = 0.035f)),
            BoxShadow(1.dp, 2.dp, Color(0xFF100F0F).copy(alpha = 0.025f)),
        )
    }

    /** WebKit's checkbox in a page that does not allow changing it. */
    internal val checkboxFill = pick(0xFFFFFFFF, 0xFF1E1E1E)
    internal val checkboxBorder = pick(0xFFBFBFBF, 0xFF5C5C5C)
    internal val checkedFill = pick(0xFFF8F8F8, 0xFF232323)
    internal val checkMark = pick(0xFF919191, 0xFF858585)

    internal fun callout(kind: CalloutKind): Color = when (kind) {
        CalloutKind.NOTE -> blue
        CalloutKind.TIP -> green
        CalloutKind.IMPORTANT -> purple
        CalloutKind.WARNING -> orange
        CalloutKind.CAUTION -> red
    }

    internal fun code(token: CodeToken): Color = when (token) {
        CodeToken.FOREGROUND -> pick(0xFF100F0F, 0xFFCECDC3)
        CodeToken.COMMENT -> mutedText
        CodeToken.DOC -> pick(0xFFB7B5AC, 0xFF575653)
        CodeToken.KEYWORD -> green
        CodeToken.OPERATOR -> red
        CodeToken.STRING -> cyan
        CodeToken.FUNCTION, CodeToken.ENTITY -> orange
        CodeToken.TYPE -> yellow
        CodeToken.PROPERTY -> blue
        CodeToken.NUMBER -> purple
        CodeToken.META -> magenta
    }

    internal val body = TextStyle(
        color = text,
        fontFamily = Reforma1969FontFamily,
        // All ligatures and other letter shapes, as in viewer.css.
        fontFeatureSettings = "'liga', 'dlig', 'salt', 'ss07'",
        // Blanca has the weight 300 and Gris 500. A browser that looks for 400 takes Gris.
        fontWeight = FontWeight.Medium,
        fontSize = 1.25f.remText,
        lineHeight = 1.8.em,
        // CSS: half of the extra space above and half below, for every line by itself.
        lineHeightStyle = LineHeightStyle(
            alignment = LineHeightStyle.Alignment.Center,
            trim = LineHeightStyle.Trim.None,
            mode = LineHeightStyle.Mode.PerLine,
        ),
        platformStyle = PlatformTextStyle(includeFontPadding = false),
        // Letters where the font puts them, not on whole pixels: lines break as on the desktop.
        textMotion = TextMotion.Animated,
        // Fills each line, as a browser does. `<p>` is hyphenated in ParagraphText.
        lineBreak = LineBreak.Simple,
        hyphens = Hyphens.None,
        // The page is `lang="en"`, which picks the hyphenation.
        localeList = LocaleList("en-US"),
    )

    internal val mono = body.copy(
        fontFamily = JetBrainsMonoFontFamily,
        fontWeight = FontWeight.Normal,
        fontSize = 1f.remText,
    )
}

/** [accent] marks quotes and the edges of cards. The defaults are those of the Mac viewer. */
@Composable
fun rememberMarkdownTheme(
    isDark: Boolean = isSystemInDarkTheme(),
    accent: Color = if (isDark) Color(0xFF4385BE) else Color(0xFF205EA6),
    link: Color = if (isDark) Color(0xFF3AA99F) else Color(0xFF24837B),
): MarkdownTheme = remember(isDark, accent, link) { MarkdownTheme(isDark, accent, link) }
