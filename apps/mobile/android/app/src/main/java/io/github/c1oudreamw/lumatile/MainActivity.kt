package io.github.c1oudreamw.lumatile

import android.content.res.Configuration
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import androidx.appcompat.app.AlertDialog
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.webkit.WebViewCompat
import com.getcapacitor.BridgeActivity
import com.getcapacitor.WebViewListener

class MainActivity : BridgeActivity() {
    @Volatile private var safeAreaTopCssPx = 0
    @Volatile private var safeAreaBottomCssPx = 0
    @Volatile private var hasWindowInsets = false
    private var explicitDarkAppearance: Boolean? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        registerPlugin(GradeExportPlugin::class.java)
        registerPlugin(AppUpdatePlugin::class.java)
        registerPlugin(SchedulePlugin::class.java)
        registerPlugin(CreditReportPlugin::class.java)
        registerPlugin(SystemUiPlugin::class.java)
        registerPlugin(DiagnosticsPlugin::class.java)
        val trace = DiagnosticEvent.trace()
        AppDiagnostics.record(this, trace, "app", "startup", "started", runtime = "native")
        super.onCreate(savedInstanceState)
        if (!ensureSupportedWebView()) {
            AppDiagnostics.record(this, trace, "app", "startup", "failed", "unsupported_version", runtime = "native")
            return
        }
        enableEdgeToEdge()
        installSystemBarInsets()
        lockWebViewTextZoom()
        AppDiagnostics.record(this, trace, "app", "startup", "succeeded", runtime = "native")
    }

    override fun onResume() {
        super.onResume()
        // 从桌面组件进入应用、再返回时重新加载集合视图，顺便修正系统延迟闹钟留下的旧快照。
        ScheduleWidgetProvider.requestUpdate(this)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (explicitDarkAppearance == null) {
            applySystemBarAppearance(isNightUiMode(newConfig.uiMode), followSystem = true)
        }
        (bridge?.webView?.parent as? View)?.let(ViewCompat::requestApplyInsets)
    }

    fun applySystemBarAppearance(dark: Boolean, followSystem: Boolean = false) {
        explicitDarkAppearance = if (followSystem) null else dark
        val appearance = resolveSystemBarAppearance(dark)
        val controller = WindowCompat.getInsetsController(window, window.decorView)
        controller.isAppearanceLightStatusBars = appearance.lightStatusBars
        controller.isAppearanceLightNavigationBars = appearance.lightNavigationBars
        window.decorView.setBackgroundColor(appearance.surfaceColorArgb)
        bridge?.webView?.setBackgroundColor(appearance.surfaceColorArgb)
    }

    fun currentSafeAreaInsetsCssPx(): Pair<Int, Int> {
        if (hasWindowInsets) return safeAreaTopCssPx to safeAreaBottomCssPx
        val rootInsets = ViewCompat.getRootWindowInsets(window.decorView) ?: return 0 to 0
        val bars = rootInsets.getInsets(
            WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
        )
        val keyboardVisible = rootInsets.isVisible(WindowInsetsCompat.Type.ime())
        val density = resources.displayMetrics.density
        return pxToCssPx(bars.top, density) to pxToCssPx(if (keyboardVisible) 0 else bars.bottom, density)
    }

    private fun ensureSupportedWebView(): Boolean {
        val provider = WebViewCompat.getCurrentWebViewPackage(this)
        val versionName = provider?.versionName
        val major = webViewMajor(versionName)
        Log.i("LumaTileWebView", "provider=${provider?.packageName}, version=$versionName")
        if (major != null && major >= BuildConfig.MIN_WEBVIEW_MAJOR) return true
        bridge?.webView?.stopLoading()
        AlertDialog.Builder(this)
            .setTitle("系统 WebView 版本过低")
            .setMessage("一格有光需要 WebView ${BuildConfig.MIN_WEBVIEW_MAJOR} 或更高版本。请在应用商店更新 Android System WebView 或 Chrome 后重新打开。")
            .setCancelable(false)
            .setPositiveButton("退出应用") { _, _ -> finishAndRemoveTask() }
            .show()
        return false
    }

    /**
     * 确定性接管系统栏 insets（capacitor.config.ts 中 SystemBars.insetsHandling=disable）。
     * 通过 Listener 缓存 + WebView 首帧/加载完成补注 + JS 主动查询三重保障，消除冷启动注入竞态；
     * 横向挖孔继续由容器 padding 兜底，键盘弹出时只保留 IME 底部避让。
     */
    private fun installSystemBarInsets() {
        val parent = bridge?.webView?.parent as? ViewGroup ?: return
        bridge?.addWebViewListener(object : WebViewListener() {
            override fun onPageCommitVisible(view: WebView, url: String) {
                if (hasWindowInsets) {
                    injectSafeAreaInsets(view, safeAreaTopCssPx, safeAreaBottomCssPx)
                }
            }

            override fun onPageLoaded(webView: WebView) {
                if (hasWindowInsets) {
                    injectSafeAreaInsets(webView, safeAreaTopCssPx, safeAreaBottomCssPx)
                }
            }
        })
        ViewCompat.setOnApplyWindowInsetsListener(parent) { view, insets ->
            val bars = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
            val keyboardVisible = insets.isVisible(WindowInsetsCompat.Type.ime())
            view.setPadding(bars.left, 0, bars.right, if (keyboardVisible) ime.bottom else 0)
            val density = resources.displayMetrics.density
            val topCssPx = pxToCssPx(bars.top, density)
            val bottomCssPx = pxToCssPx(if (keyboardVisible) 0 else bars.bottom, density)
            safeAreaTopCssPx = topCssPx
            safeAreaBottomCssPx = bottomCssPx
            hasWindowInsets = true
            bridge?.webView?.let { webView ->
                injectSafeAreaInsets(webView, topCssPx, bottomCssPx)
            }
            WindowInsetsCompat.Builder(insets)
                .setInsets(
                    WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout(),
                    Insets.of(0, 0, 0, 0),
                )
                .build()
        }
        ViewCompat.requestApplyInsets(parent)
    }

    @Suppress("DEPRECATION")
    private fun enableEdgeToEdge() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        window.statusBarColor = Color.TRANSPARENT
        window.navigationBarColor = Color.TRANSPARENT
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            window.isStatusBarContrastEnforced = false
            window.isNavigationBarContrastEnforced = false
        }
        applySystemBarAppearance(isNightUiMode(resources.configuration.uiMode), followSystem = true)
    }

    private fun injectSafeAreaInsets(webView: WebView, topCssPx: Int, bottomCssPx: Int) {
        webView.evaluateJavascript(buildSafeAreaInjectionScript(topCssPx, bottomCssPx), null)
    }

    /** 系统字体缩放会按比例放大 WebView 文字，把固定行高的课表格和顶栏布局撑变形。 */
    private fun lockWebViewTextZoom() {
        bridge?.webView?.settings?.textZoom = 100
    }
}
