package io.github.m4r1vs.heycomputer.markdown

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import java.text.BreakIterator
import java.util.Locale

@Immutable
private class Cell(val inline: InlineLayout, val style: TextStyle, val minimum: Int, val preferred: Int)

@Composable
internal fun TableBlock(table: Block.Table, style: TextStyle) {
    val markdown = LocalMarkdown.current
    val theme = markdown.theme
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val columns = table.header.size
    val cells = remember(table, style, markdown, measurer) {
        val headerStyle = theme.mono.copy(
            fontSize = 0.82f.remText,
            fontWeight = FontWeight.SemiBold,
            fontStyle = style.fontStyle,
            letterSpacing = 0.04.em,
        )
        val cellStyle = style.copy(fontSize = 1.05f.remText, lineHeight = 1.55.em)
        (listOf(table.header) + table.rows).flatMapIndexed { row, contents ->
            List(columns) { column ->
                val align = when (table.alignments.getOrNull(column)) {
                    ColumnAlignment.CENTER -> TextAlign.Center
                    ColumnAlignment.RIGHT -> TextAlign.End
                    ColumnAlignment.LEFT, ColumnAlignment.NONE, null -> TextAlign.Start
                }
                val aligned = (if (row == 0) headerStyle else cellStyle).copy(textAlign = align)
                val inline = layOutInline(
                    contents.getOrElse(column) { emptyList() }, aligned, markdown, uppercase = row == 0,
                )
                Cell(
                    inline,
                    aligned,
                    minimum = measurer.widthOf(inline, inline.oneWordPerLine(), aligned),
                    preferred = measurer.widthOf(inline, inline.text, aligned),
                )
            }
        }
    }

    if (columns == 0) return
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val density = LocalDensity.current
        val available = constraints.maxWidth
        val grid = remember(cells, density, available) {
            with(density) {
                val border = 1.dp.roundToPx()
                val side = 0.92f.rem.roundToPx()
                TableGrid(
                    border = border,
                    side = side,
                    widths = columnWidths(
                        minimum = cells.widest(columns) { it.minimum + 2 * side },
                        preferred = cells.widest(columns) { it.preferred + 2 * side },
                        available = available - 2 * border,
                    ),
                )
            }
        }
        // On the desktop a table that is too wide runs over the edge of the page. Here it scrolls.
        val scroll = rememberScrollState()
        val overflows = grid.width > available
        Box(if (overflows) Modifier.horizontalScroll(scroll) else Modifier) {
            TableCells(cells, grid, theme)
        }
    }
}

private class TableGrid(val border: Int, val side: Int, val widths: IntArray) {
    val width = widths.sum() + 2 * border

    /** Where each row begins. Set by the measuring that comes before every drawing. */
    var rowTops = IntArray(0)
}

@Composable
private fun TableCells(cells: List<Cell>, grid: TableGrid, theme: MarkdownTheme) {
    Layout(
        content = { for (cell in cells) InlineText(cell.inline, cell.style) },
        modifier = Modifier
            .cssBox(
                background = theme.strongSurface,
                border = theme.cardBorder,
                highlight = theme.highlight,
                shadows = theme.shadows,
                clipContent = true,
            )
            .drawBehind {
                val line = 1.dp.toPx()
                val body = grid.rowTops.drop(1)
                body.firstOrNull()?.let {
                    drawRect(theme.subtleSurface, size = Size(size.width, it.toFloat()))
                }
                for (top in body) drawRect(theme.hairline, Offset(0f, top - line), Size(size.width, line))
            },
    ) { measurables, _ ->
        val columns = grid.widths.size
        val rows = measurables.mapIndexed { index, measurable ->
            measurable.measure(Constraints.fixedWidth(grid.widths[index % columns] - 2 * grid.side))
        }.chunked(columns)
        val paddings = IntArray(rows.size) { (if (it == 0) 0.68f else 0.64f).rem.roundToPx() }
        val tops = IntArray(rows.size)
        var y = grid.border
        rows.forEachIndexed { row, placeables ->
            tops[row] = y
            y += placeables.maxOf { it.height } + 2 * paddings[row]
            if (row < rows.lastIndex) y += grid.border
        }
        grid.rowTops = tops
        layout(grid.width, y + grid.border) {
            rows.forEachIndexed { row, placeables ->
                var x = grid.border
                placeables.forEachIndexed { column, placeable ->
                    placeable.place(x + grid.side, tops[row] + paddings[row])
                    x += grid.widths[column]
                }
            }
        }
    }
}

private inline fun List<Cell>.widest(columns: Int, width: (Cell) -> Int): IntArray {
    val widest = IntArray(columns)
    forEachIndexed { index, cell -> widest[index % columns] = maxOf(widest[index % columns], width(cell)) }
    return widest
}

private fun TextMeasurer.widthOf(inline: InlineLayout, text: AnnotatedString, style: TextStyle): Int {
    val placeholders = inline.placeholdersIn(text)
    return measure(text, style, softWrap = false, placeholders = placeholders).size.width + 1
}

/** As wide as the longest piece that cannot be broken. Compose counts the space after it too. */
private fun InlineLayout.oneWordPerLine(): AnnotatedString = buildAnnotatedString {
    val source = this@oneWordPerLine.text
    val breaks = BreakIterator.getLineInstance(Locale.ENGLISH).apply { setText(breakableText()) }
    var start = breaks.first()
    var end = breaks.next()
    while (end != BreakIterator.DONE) {
        val last = source.text.substring(start, end).trimEnd().length
        if (last > 0) {
            if (length > 0) append('\n')
            append(source.subSequence(start, start + last))
        }
        start = end
        end = breaks.next()
    }
}
