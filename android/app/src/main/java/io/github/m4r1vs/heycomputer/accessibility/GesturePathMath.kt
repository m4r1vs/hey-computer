package io.github.m4r1vs.heycomputer.accessibility

import kotlin.math.PI
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.pow
import kotlin.math.sin

/** Pure 2D display coordinate used by gesture math and overlay sampling. */
data class PathPt(val x: Float, val y: Float)

/** One cubic Bézier span from the previous point to [end] via control points [c1] and [c2]. */
data class CubicSegment(val c1: PathPt, val c2: PathPt, val end: PathPt)

/**
 * Pure, Android-free geometry helpers for `gesture_path` and `pinch`.
 *
 * Uses centripetal Catmull-Rom (`alpha = 0.5`) converted directly to cubic Bézier control points
 * so smooth paths pass exactly through every waypoint without cusps or overshoot, and wraps
 * tangents periodically whenever a path closes back on its start point.
 */
internal object GesturePathMath {
    private const val EPS = 1e-4f
    private const val ALPHA = 0.5f

    /** Collapses consecutive identical points so zero-length spans cannot degenerate knot spacing. */
    fun dedupeAdjacent(points: List<PathPt>): List<PathPt> {
        if (points.size <= 1) return points
        val out = ArrayList<PathPt>(points.size)
        for (pt in points) {
            if (out.isEmpty() || hypot(pt.x - out.last().x, pt.y - out.last().y) > EPS) {
                out.add(pt)
            }
        }
        return out
    }

    /**
     * Converts [points] (at least 3 distinct points, or a closed loop with `first == last` and
     * at least 4 points) into centripetal Catmull-Rom cubic Bézier segments starting at `points[0]`.
     */
    fun buildCatmullRomCubics(points: List<PathPt>): List<CubicSegment> {
        val clean = dedupeAdjacent(points)
        if (clean.size < 3) return emptyList()

        val isClosed = clean.size >= 4 &&
            hypot(clean.first().x - clean.last().x, clean.first().y - clean.last().y) <= EPS

        return if (isClosed) {
            val ring = clean.dropLast(1)
            val n = ring.size
            List(n) { i ->
                val p0 = ring[(i - 1 + n) % n]
                val p1 = ring[i]
                val p2 = ring[(i + 1) % n]
                val p3 = ring[(i + 2) % n]
                catmullRomSpan(p0, p1, p2, p3)
            }
        } else {
            val n = clean.size
            val phantomStart = PathPt(2f * clean[0].x - clean[1].x, 2f * clean[0].y - clean[1].y)
            val phantomEnd = PathPt(2f * clean[n - 1].x - clean[n - 2].x, 2f * clean[n - 1].y - clean[n - 2].y)
            List(n - 1) { i ->
                val p0 = if (i == 0) phantomStart else clean[i - 1]
                val p1 = clean[i]
                val p2 = clean[i + 1]
                val p3 = if (i + 2 < n) clean[i + 2] else phantomEnd
                catmullRomSpan(p0, p1, p2, p3)
            }
        }
    }

    private fun catmullRomSpan(p0: PathPt, p1: PathPt, p2: PathPt, p3: PathPt): CubicSegment {
        val d1 = hypot(p1.x - p0.x, p1.y - p0.y).coerceAtLeast(EPS).pow(ALPHA)
        val d2 = hypot(p2.x - p1.x, p2.y - p1.y).coerceAtLeast(EPS).pow(ALPHA)
        val d3 = hypot(p3.x - p2.x, p3.y - p2.y).coerceAtLeast(EPS).pow(ALPHA)

        val d1Sq = d1 * d1
        val d2Sq = d2 * d2
        val d3Sq = d3 * d3

        val denom1 = 3f * d1 * (d1 + d2)
        val c1x = (d1Sq * p2.x - d2Sq * p0.x + (2f * d1Sq + 3f * d1 * d2 + d2Sq) * p1.x) / denom1
        val c1y = (d1Sq * p2.y - d2Sq * p0.y + (2f * d1Sq + 3f * d1 * d2 + d2Sq) * p1.y) / denom1

        val denom2 = 3f * d3 * (d3 + d2)
        val c2x = (d3Sq * p1.x - d2Sq * p3.x + (2f * d3Sq + 3f * d3 * d2 + d2Sq) * p2.x) / denom2
        val c2y = (d3Sq * p1.y - d2Sq * p3.y + (2f * d3Sq + 3f * d3 * d2 + d2Sq) * p2.y) / denom2

        // Android AccessibilityService rejects strokes containing negative coordinates.
        return CubicSegment(
            c1 = PathPt(c1x.coerceAtLeast(0f), c1y.coerceAtLeast(0f)),
            c2 = PathPt(c2x.coerceAtLeast(0f), c2y.coerceAtLeast(0f)),
            end = PathPt(p2.x.coerceAtLeast(0f), p2.y.coerceAtLeast(0f)),
        )
    }

    /**
     * Samples a polyline or smooth Catmull-Rom stroke into evenly spaced points for overlay
     * animation and accurate bounding-box calculation.
     */
    fun sampleStrokePolyline(
        points: List<PathPt>,
        smooth: Boolean,
        maxStepPx: Float = 24f,
    ): List<PathPt> {
        val clean = dedupeAdjacent(points)
        if (clean.size <= 1) return clean
        val safeStep = maxStepPx.coerceAtLeast(4f)
        if (!smooth || clean.size == 2) {
            return clean
        }
        val cubics = buildCatmullRomCubics(clean)
        if (cubics.isEmpty()) return clean
        val out = ArrayList<PathPt>(cubics.size * 8 + 1)
        var start = clean.first()
        out.add(start)
        for (seg in cubics) {
            val chord = hypot(seg.c1.x - start.x, seg.c1.y - start.y) +
                hypot(seg.c2.x - seg.c1.x, seg.c2.y - seg.c1.y) +
                hypot(seg.end.x - seg.c2.x, seg.end.y - seg.c2.y)
            val steps = ceil(chord / safeStep).toInt().coerceIn(4, 24)
            for (k in 1..steps) {
                out.add(evalCubic(start, seg.c1, seg.c2, seg.end, k.toFloat() / steps))
            }
            start = seg.end
        }
        return out
    }

    fun evalCubic(p0: PathPt, c1: PathPt, c2: PathPt, p3: PathPt, t: Float): PathPt {
        val u = 1f - t
        val u2 = u * u
        val t2 = t * t
        val x = u2 * u * p0.x + 3f * u2 * t * c1.x + 3f * u * t2 * c2.x + t2 * t * p3.x
        val y = u2 * u * p0.y + 3f * u2 * t * c1.y + 3f * u * t2 * c2.y + t2 * t * p3.y
        return PathPt(x, y)
    }

    /**
     * Computes opposing two-finger paths centered at ([cx], [cy]) transitioning from
     * [startDistance] to [endDistance] along [angleDeg], optionally twisting by [rotationDeg].
     */
    fun pinchPaths(
        cx: Float,
        cy: Float,
        startDistance: Float,
        endDistance: Float,
        angleDeg: Float = 45f,
        rotationDeg: Float = 0f,
        steps: Int = 16,
    ): Pair<List<PathPt>, List<PathPt>> {
        val sampleCount = if (rotationDeg == 0f) 1 else steps.coerceIn(4, 32)
        val r0 = startDistance / 2f
        val r1 = endDistance / 2f
        val a0 = angleDeg * (PI.toFloat() / 180f)
        val da = rotationDeg * (PI.toFloat() / 180f)
        val fingerA = ArrayList<PathPt>(sampleCount + 1)
        val fingerB = ArrayList<PathPt>(sampleCount + 1)
        for (i in 0..sampleCount) {
            val t = i.toFloat() / sampleCount
            val r = r0 + (r1 - r0) * t
            val a = a0 + da * t
            val dx = r * cos(a)
            val dy = r * sin(a)
            fingerA.add(PathPt((cx + dx).coerceAtLeast(0f), (cy + dy).coerceAtLeast(0f)))
            fingerB.add(PathPt((cx - dx).coerceAtLeast(0f), (cy - dy).coerceAtLeast(0f)))
        }
        return fingerA to fingerB
    }
}
