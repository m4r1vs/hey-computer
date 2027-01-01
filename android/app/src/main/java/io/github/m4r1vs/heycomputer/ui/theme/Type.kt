package io.github.m4r1vs.heycomputer.ui.theme

import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Typography
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp

private val Blanca = FontWeight.Normal
private val Gris = FontWeight.Medium
private val Negra = FontWeight.Bold

/**
 * The type of the app: Reforma speaks, Roboto works. Reforma is for answers, questions and the one large value of a
 * card; what the app itself says, also the names of its pages and of the conversations, is in Roboto.
 *
 * Reforma's small letters are 0.49 em high and Roboto's 0.53, so Reforma gets about 6 % more size than
 * Material's token to look as large. It is dark enough in Gris from 38 sp down; above, the light
 * Blanca carries. Emphasis is always Negra.
 *
 * Its ink, from the dots of an Ü to the tail of a g, is 1.17 em high. The lines are 1.2 em apart, so
 * that a German headline can have the one under the other.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
internal val HeyComputerTypography: Typography = with(Typography()) {
    Typography(
        displayLarge = displayLarge.reforma(60.sp, 72.sp, (-0.015).em, Blanca),
        displayMedium = displayMedium.reforma(48.sp, 58.sp, (-0.01).em, Blanca),
        displaySmall = displaySmall.reforma(38.sp, 46.sp, (-0.01).em, Gris),
        headlineLarge = headlineLarge.reforma(34.sp, 41.sp, (-0.005).em, Gris),
        headlineMedium = headlineMedium.reforma(30.sp, 36.sp, 0.em, Gris),
        headlineSmall = headlineSmall.reforma(25.sp, 30.sp, 0.em, Gris),
        titleLarge = titleLarge.roboto(FontWeight.Medium, 0.em).hyphenated(),
        titleMedium = titleMedium.roboto(FontWeight.Medium, 0.em).hyphenated(),
        titleSmall = titleSmall.roboto(FontWeight.Medium, 0.em).hyphenated(),
        bodyLarge = bodyLarge.roboto(FontWeight.Normal, 0.01.em),
        bodyMedium = bodyMedium.roboto(FontWeight.Normal, 0.01.em),
        bodySmall = bodySmall.roboto(FontWeight.Normal, 0.02.em),
        labelLarge = labelLarge.roboto(FontWeight.Medium, 0.em).tabular(),
        labelMedium = labelMedium.roboto(FontWeight.Medium, 0.02.em).tabular(),
        labelSmall = labelSmall.roboto(FontWeight.Medium, 0.03.em).tabular(),
        displayLargeEmphasized = displayLarge.reforma(60.sp, 72.sp, (-0.015).em, Negra),
        displayMediumEmphasized = displayMedium.reforma(48.sp, 58.sp, (-0.01).em, Negra),
        displaySmallEmphasized = displaySmall.reforma(38.sp, 46.sp, (-0.01).em, Negra),
        headlineLargeEmphasized = headlineLarge.reforma(34.sp, 41.sp, (-0.005).em, Negra),
        headlineMediumEmphasized = headlineMedium.reforma(30.sp, 36.sp, 0.em, Negra),
        headlineSmallEmphasized = headlineSmall.reforma(25.sp, 30.sp, 0.em, Negra),
        titleLargeEmphasized = titleLarge.roboto(FontWeight.Bold, 0.em).hyphenated(),
        titleMediumEmphasized = titleMedium.roboto(FontWeight.Bold, 0.em).hyphenated(),
        titleSmallEmphasized = titleSmall.roboto(FontWeight.Bold, 0.em).hyphenated(),
        bodyLargeEmphasized = bodyLarge.roboto(FontWeight.SemiBold, 0.01.em),
        bodyMediumEmphasized = bodyMedium.roboto(FontWeight.SemiBold, 0.01.em),
        bodySmallEmphasized = bodySmall.roboto(FontWeight.SemiBold, 0.02.em),
        labelLargeEmphasized = labelLarge.roboto(FontWeight.Bold, 0.em).tabular(),
        labelMediumEmphasized = labelMedium.roboto(FontWeight.Bold, 0.02.em).tabular(),
        labelSmallEmphasized = labelSmall.roboto(FontWeight.Bold, 0.03.em).tabular(),
    )
}

/** The name of a page. It is no word of Computer, so it is not set in Reforma. */
internal val Typography.pageTitle: TextStyle get() = titleLarge.copy(fontSize = 34.sp, lineHeight = 42.sp)

/** The name of a conversation above it, for the same reason. */
internal val Typography.conversationTitle: TextStyle get() = titleLarge

/** The one sentence of a page that is about the app, such as how many things are left to set up. */
internal val Typography.statement: TextStyle get() = titleLarge.copy(fontSize = 25.sp, lineHeight = 30.sp)

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
internal val Typography.emphasizedStatement: TextStyle
    get() = titleLargeEmphasized.copy(fontSize = 25.sp, lineHeight = 30.sp)

/** What Computer asks, which it says as it says an answer. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
internal val Typography.question: TextStyle get() = headlineSmallEmphasized

/** One of many lines, with the room for it. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
internal val Typography.longQuestion: TextStyle
    get() = headlineSmallEmphasized.copy(fontSize = 20.sp, lineHeight = 25.sp)

private fun TextStyle.reforma(size: TextUnit, line: TextUnit, tracking: TextUnit, weight: FontWeight) = copy(
    fontFamily = Reforma1969FontFamily,
    fontWeight = weight,
    fontSize = size,
    lineHeight = line,
    letterSpacing = tracking,
    // Not LineBreak.Heading: it evens out the lines, and a title of at most two lines is then cut off sooner.
    lineBreak = LineBreak.Paragraph,
).hyphenated()

/**
 * For the German compound that is longer than the line, which is otherwise torn apart without a hyphen.
 * It needs the language of the text: with the patterns of another one it can find no place to break.
 */
private fun TextStyle.hyphenated() = copy(hyphens = Hyphens.Auto)

private fun TextStyle.roboto(weight: FontWeight, tracking: TextUnit) =
    copy(fontWeight = weight, letterSpacing = tracking)

/** Times and counts change in place. Roboto's digits are equally wide anyway, those of a font chosen in One UI may not be. */
private fun TextStyle.tabular() = copy(fontFeatureSettings = "'tnum', 'lnum'")
