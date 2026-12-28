package io.github.c1oudreamw.lumatile

import android.content.res.Configuration
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin
import kotlin.math.roundToInt

internal const val LIGHT_SURFACE_ARGB = 0xFFF3F6FB.toInt()
internal const val DARK_SURFACE_ARGB = 0xFF0F1420.toInt()

internal data class SystemBarAppearance(
    val lightStatusBars: Boolean,
    val lightNavigationBars: Boolean,
    val surfaceColorArgb: Int,
)

internal fun pxToCssPx(px: Int, density: Float): Int {
    if (px <= 0 || !density.isFinite() || density <= 0f) return 0
    return (px / density).roundToInt().coerceAtLeast(0)
}

internal fun isNightUiMode(uiMode: Int): Boolean =
    (uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES

internal fun resolveSystemBarAppearance(dark: Boolean): SystemBarAppearance =
    if (dark) {
        SystemBarAppearance(
            lightStatusBars = false,
            lightNavigationBars = false,
            surfaceColorArgb = DARK_SURFACE_ARGB,
        )
    } else {
        SystemBarAppearance(
            lightStatusBars = true,
            lightNavigationBars = true,
            surfaceColorArgb = LIGHT_SURFACE_ARGB,
        )
    }

internal fun buildSafeAreaInjectionScript(topCssPx: Int, bottomCssPx: Int): String {
    val safeTop = topCssPx.coerceAtLeast(0)
    val safeBottom = bottomCssPx.coerceAtLeast(0)
    return """
        if (document.documentElement) {
          document.documentElement.style.setProperty('--safe-area-inset-top', '${safeTop}px');
          document.documentElement.style.setProperty('--safe-area-inset-bottom', '${safeBottom}px');
        }
    """.trimIndent()
}

/**
 * 纯外观系统栏桥接插件：仅暴露安全区 Insets 查询与浅/深色图标极性切换。
 */
@CapacitorPlugin(name = "SystemUi")
class SystemUiPlugin : Plugin() {
    @PluginMethod
    fun getSystemBarInsets(call: PluginCall) {
        val host = activity ?: run {
            call.resolve(JSObject().put("top", 0).put("bottom", 0))
            return
        }
        host.runOnUiThread {
            val (top, bottom) = if (host is MainActivity) {
                host.currentSafeAreaInsetsCssPx()
            } else {
                0 to 0
            }
            call.resolve(JSObject().put("top", top).put("bottom", bottom))
        }
    }

    @PluginMethod
    fun setSystemBarAppearance(call: PluginCall) {
        val dark = call.getBoolean("dark")
        if (dark == null) {
            call.reject("Missing required boolean parameter: dark")
            return
        }
        val followSystem = call.getBoolean("followSystem", false) == true
        val host = activity ?: run {
            call.resolve()
            return
        }
        host.runOnUiThread {
            if (host is MainActivity) {
                host.applySystemBarAppearance(dark, followSystem = followSystem)
            }
            call.resolve()
        }
    }
}
