package io.github.c1oudreamw.lumatile

import android.content.res.Configuration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SystemUiPolicyTest {
    @Test
    fun convertsPixelsToCssPixelsSafely() {
        assertEquals(24, pxToCssPx(72, 3.0f))
        assertEquals(33, pxToCssPx(90, 2.75f))
        assertEquals(0, pxToCssPx(0, 3.0f))
        assertEquals(0, pxToCssPx(-20, 3.0f))
        assertEquals(0, pxToCssPx(72, 0f))
        assertEquals(0, pxToCssPx(72, -2f))
        assertEquals(0, pxToCssPx(72, Float.NaN))
        assertEquals(0, pxToCssPx(72, Float.POSITIVE_INFINITY))
    }

    @Test
    fun resolvesLightAndDarkSystemBarAppearances() {
        val light = resolveSystemBarAppearance(dark = false)
        assertTrue(light.lightStatusBars)
        assertTrue(light.lightNavigationBars)
        assertEquals(LIGHT_SURFACE_ARGB, light.surfaceColorArgb)

        val dark = resolveSystemBarAppearance(dark = true)
        assertFalse(dark.lightStatusBars)
        assertFalse(dark.lightNavigationBars)
        assertEquals(DARK_SURFACE_ARGB, dark.surfaceColorArgb)
    }

    @Test
    fun detectsNightUiModeFromConfigurationMask() {
        assertTrue(isNightUiMode(Configuration.UI_MODE_NIGHT_YES))
        assertTrue(isNightUiMode(Configuration.UI_MODE_NIGHT_YES or Configuration.UI_MODE_TYPE_NORMAL))
        assertFalse(isNightUiMode(Configuration.UI_MODE_NIGHT_NO))
        assertFalse(isNightUiMode(Configuration.UI_MODE_NIGHT_UNDEFINED))
    }

    @Test
    fun buildsClampedSafeAreaInjectionScript() {
        val normal = buildSafeAreaInjectionScript(topCssPx = 38, bottomCssPx = 16)
        assertTrue(normal.contains("'--safe-area-inset-top', '38px'"))
        assertTrue(normal.contains("'--safe-area-inset-bottom', '16px'"))

        val clamped = buildSafeAreaInjectionScript(topCssPx = -10, bottomCssPx = -5)
        assertTrue(clamped.contains("'--safe-area-inset-top', '0px'"))
        assertTrue(clamped.contains("'--safe-area-inset-bottom', '0px'"))
    }
}
