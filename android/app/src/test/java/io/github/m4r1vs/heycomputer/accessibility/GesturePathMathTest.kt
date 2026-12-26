package io.github.m4r1vs.heycomputer.accessibility

import kotlin.math.hypot
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GesturePathMathTest {

    @Test
    fun dedupeAdjacentRemovesDuplicatesWhilePreservingClosure() {
        val pts = listOf(
            PathPt(10f, 20f),
            PathPt(10f, 20f),
            PathPt(100f, 20f),
            PathPt(100f, 120f),
            PathPt(10f, 20f),
        )
        val clean = GesturePathMath.dedupeAdjacent(pts)
        assertEquals(4, clean.size)
        assertEquals(PathPt(10f, 20f), clean.first())
        assertEquals(PathPt(10f, 20f), clean.last())
    }

    @Test
    fun openCatmullRomPassesThroughEveryWaypointWithoutNegativeControlPoints() {
        val pts = listOf(
            PathPt(0f, 100f),
            PathPt(120f, 20f),
            PathPt(260f, 220f),
            PathPt(400f, 80f),
        )
        val cubics = GesturePathMath.buildCatmullRomCubics(pts)
        assertEquals(3, cubics.size)
        assertEquals(pts[1], cubics[0].end)
        assertEquals(pts[2], cubics[1].end)
        assertEquals(pts[3], cubics[2].end)
        for (seg in cubics) {
            assertTrue("c1 non-negative", seg.c1.x >= 0f && seg.c1.y >= 0f)
            assertTrue("c2 non-negative", seg.c2.x >= 0f && seg.c2.y >= 0f)
        }
    }

    @Test
    fun closedLoopSmoothCircleWrapsTangentsSymmetrically() {
        val cx = 500f
        val cy = 1000f
        val r = 100f
        // 5-point closed loop (top -> right -> bottom -> left -> top)
        val loop = listOf(
            PathPt(cx, cy - r),
            PathPt(cx + r, cy),
            PathPt(cx, cy + r),
            PathPt(cx - r, cy),
            PathPt(cx, cy - r),
        )
        val cubics = GesturePathMath.buildCatmullRomCubics(loop)
        assertEquals(4, cubics.size)
        assertEquals(loop.first(), cubics.last().end)

        // All sampled points along the smooth closed loop stay smoothly curved around (cx, cy).
        val sampled = GesturePathMath.sampleStrokePolyline(loop, smooth = true, maxStepPx = 15f)
        assertTrue("sampled smooth loop has many points (${sampled.size})", sampled.size >= 24)
        for (pt in sampled) {
            val dist = hypot(pt.x - cx, pt.y - cy)
            assertTrue("radius stayed near $r (got $dist)", dist in 85f..110f)
        }
    }

    @Test
    fun straightPolylineSamplingPreservesExactCorners() {
        val pts = listOf(PathPt(100f, 200f), PathPt(400f, 200f), PathPt(400f, 600f))
        val sampled = GesturePathMath.sampleStrokePolyline(pts, smooth = false)
        assertEquals(pts, sampled)
    }

    @Test
    fun pinchPathsExpandSymmetricallyAndRotateWhenRequested() {
        val (a, b) = GesturePathMath.pinchPaths(
            cx = 500f,
            cy = 1000f,
            startDistance = 200f,
            endDistance = 600f,
            angleDeg = 0f,
            rotationDeg = 0f,
        )
        assertEquals(2, a.size)
        assertEquals(2, b.size)
        assertEquals(600f, a.first().x, 0.01f)
        assertEquals(400f, b.first().x, 0.01f)
        assertEquals(800f, a.last().x, 0.01f)
        assertEquals(200f, b.last().x, 0.01f)

        val (ra, rb) = GesturePathMath.pinchPaths(
            cx = 500f,
            cy = 1000f,
            startDistance = 200f,
            endDistance = 200f,
            angleDeg = 0f,
            rotationDeg = 90f,
            steps = 8,
        )
        assertEquals(9, ra.size)
        assertEquals(500f, ra.last().x, 0.5f)
        assertEquals(1100f, ra.last().y, 0.5f)
        assertEquals(500f, rb.last().x, 0.5f)
        assertEquals(900f, rb.last().y, 0.5f)
    }
}
