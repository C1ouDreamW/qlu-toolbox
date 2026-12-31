package io.github.c1oudreamw.lumatile

import android.annotation.SuppressLint
import android.app.Activity
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.net.http.SslError
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 独立受限教务登录 Activity（无 Capacitor 权限、无通用 JS Bridge）。
 * 仅在快速接口缺少有效登录态或 SSO 过期时拉起；
 * 用户手动登录成功后立即通过多路径差分提取双域 Cookie，
 * 存入加密仓库（若开启保留登录态）并通过内存回调交接给原任务后自动 `finish()`。
 */
@SuppressLint("SetTextI18n")
class SchoolLoginActivity : AppCompatActivity() {
    private val handler = Handler(Looper.getMainLooper())
    private val completed = AtomicBoolean(false)
    private lateinit var webView: WebView
    private lateinit var statusView: TextView
    private lateinit var progressBar: ProgressBar
    private lateinit var actionButton: Button
    private var requestId: String? = null
    private var taskId: String? = null
    private var keepLoginState = true
    private var vaultEpoch = -1L
    private var firstPageLoaded = false
    private var verifying = false

    private val accessTimeout = Runnable {
        if (!firstPageLoaded) {
            failAndFinish("无法访问教务系统，请检查 aTrust、校园网或服务器状态。", "timeout")
        }
    }

    @Suppress("DEPRECATION")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val darkMode = isNightUiMode(resources.configuration.uiMode)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        window.statusBarColor = Color.TRANSPARENT
        window.navigationBarColor = Color.TRANSPARENT
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            window.isStatusBarContrastEnforced = false
            window.isNavigationBarContrastEnforced = false
        }
        WindowCompat.getInsetsController(window, window.decorView).apply {
            isAppearanceLightStatusBars = !darkMode
            isAppearanceLightNavigationBars = !darkMode
        }

        requestId = intent.getStringExtra(EXTRA_REQUEST_ID)
        taskId = intent.getStringExtra(EXTRA_TASK_ID)
        keepLoginState = intent.getBooleanExtra(EXTRA_KEEP_LOGIN, true)
        vaultEpoch = intent.getLongExtra(EXTRA_VAULT_EPOCH, -1L)
        if (savedInstanceState != null || requestId.isNullOrBlank()) {
            completeOnce(LoginOutcome(succeeded = false), interrupted = savedInstanceState != null)
            setResult(Activity.RESULT_CANCELED)
            finish()
            return
        }
        taskId?.let { AppDiagnostics.record(this, it, "session", "authentication", "started", channel = "webview") }

        buildUi(intent.getStringExtra(EXTRA_TITLE) ?: "学校教务系统 · 安全登录")
        SchoolTaskCoordinator.current()?.takeIf { taskId != null && it.taskId == taskId }?.cancelHandle?.onCancel {
            runOnUiThread {
                if (!isFinishing && !isDestroyed) {
                    completeOnce(LoginOutcome(succeeded = false))
                    setResult(Activity.RESULT_CANCELED)
                    finish()
                }
            }
        }
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (::webView.isInitialized && webView.canGoBack() && !completed.get()) {
                    webView.goBack()
                } else {
                    cancelAndFinish()
                }
            }
        })

        configureWebView()
        if (keepLoginState) {
            val vault = SchoolSessionVault.get(this)
            runCatching { vault.injectIntoCookieManager(CookieManager.getInstance()) }
        }
        statusView.text = "正在连接教务系统…"
        handler.postDelayed(accessTimeout, ACCESS_TIMEOUT_MS)
        webView.loadUrl(BASE_URL)
    }

    private fun buildUi(title: String) {
        val darkMode = isNightUiMode(resources.configuration.uiMode)
        val bgColor = if (darkMode) Color.rgb(15, 20, 32) else Color.rgb(243, 246, 251)
        val toolbarBg = if (darkMode) Color.rgb(24, 31, 45) else Color.WHITE
        val dividerColor = if (darkMode) Color.rgb(41, 51, 71) else Color.rgb(230, 235, 242)
        val titleColor = if (darkMode) Color.rgb(237, 242, 251) else Color.rgb(23, 32, 51)
        val actionTextColor = if (darkMode) Color.rgb(125, 165, 255) else Color.rgb(53, 106, 230)
        val statusBg = if (darkMode) Color.rgb(20, 27, 40) else Color.rgb(248, 250, 252)
        val statusTextColor = if (darkMode) Color.rgb(174, 185, 201) else Color.rgb(82, 97, 118)
        val primaryColor = if (darkMode) Color.rgb(63, 114, 235) else Color.rgb(53, 106, 230)
        val progressTint = if (darkMode) Color.rgb(125, 165, 255) else Color.rgb(53, 106, 230)
        val padding = dp(14)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(bgColor)
        }
        val toolbar = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(padding, dp(8), dp(8), dp(8))
            setBackgroundColor(toolbarBg)
        }
        toolbar.addView(
            TextView(this).apply {
                text = title
                setTextColor(titleColor)
                textSize = 16f
                setTypeface(null, android.graphics.Typeface.BOLD)
            },
            LinearLayout.LayoutParams(0, dp(48), 1f),
        )
        toolbar.addView(
            Button(this).apply {
                text = "取消"
                setTextColor(actionTextColor)
                setBackgroundColor(Color.TRANSPARENT)
                setOnClickListener { cancelAndFinish() }
            },
            LinearLayout.LayoutParams(dp(72), dp(48)),
        )
        root.addView(toolbar, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        root.addView(View(this).apply { setBackgroundColor(dividerColor) }, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, maxOf(1, dp(1))))
        statusView = TextView(this).apply {
            setPadding(padding, dp(10), padding, dp(10))
            setBackgroundColor(statusBg)
            setTextColor(statusTextColor)
            textSize = 13f
        }
        root.addView(statusView, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        progressBar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            isIndeterminate = true
            indeterminateTintList = ColorStateList.valueOf(progressTint)
            progressTintList = ColorStateList.valueOf(progressTint)
        }
        root.addView(progressBar, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(3)))
        webView = WebView(this)
        root.addView(webView, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        actionButton = Button(this).apply {
            text = "我已完成登录，继续"
            isAllCaps = false
            setTextColor(Color.WHITE)
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                cornerRadius = dp(14).toFloat()
                setColor(primaryColor)
            }
            visibility = View.GONE
            setOnClickListener { verifyLogin(manual = true) }
        }
        root.addView(
            actionButton,
            LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(54)).apply {
                setMargins(padding, dp(8), padding, dp(12))
            },
        )
        setContentView(root)
        ViewCompat.setOnApplyWindowInsetsListener(root) { view, insets ->
            val safe = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            view.setPadding(safe.left, 0, safe.right, safe.bottom)
            toolbar.setPadding(padding, dp(8) + safe.top, dp(8), dp(8))
            insets
        }
        ViewCompat.requestApplyInsets(root)
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun configureWebView() {
        webView.settings.apply {
            javaScriptEnabled = true
            textZoom = 100
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            setSupportMultipleWindows(false)
            javaScriptCanOpenWindowsAutomatically = false
        }
        CookieManager.getInstance().apply {
            setAcceptCookie(true)
            setAcceptThirdPartyCookies(webView, false)
        }
        webView.webChromeClient = WebChromeClient()
        webView.webViewClient = RestrictedClient()
    }

    private inner class RestrictedClient : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean =
            handleNavigation(request.url.toString(), request.isForMainFrame)

        @Deprecated("Deprecated in Android")
        override fun shouldOverrideUrlLoading(view: WebView, url: String): Boolean =
            handleNavigation(url, true)

        override fun onPageFinished(view: WebView, url: String) {
            if (completed.get() || !GradeExportSecurity.isAllowedUrl(url)) return
            if (!firstPageLoaded) {
                firstPageLoaded = true
                handler.removeCallbacks(accessTimeout)
            }
            statusView.text = "请在学校页面手动登录，完成后将自动关闭窗口并继续快速接口"
            actionButton.visibility = View.VISIBLE
            verifyLogin(manual = false)
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (!request.isForMainFrame) return
            if (error.errorCode == ERROR_FAILED_SSL_HANDSHAKE) {
                failAndFinish("安全连接失败，已拒绝绕过证书校验。", "permission_denied")
            } else {
                failAndFinish("无法访问教务系统，请检查 aTrust、校园网或服务器状态。",
                    if (error.errorCode == ERROR_TIMEOUT) "timeout" else "network_unavailable")
            }
        }

        override fun onReceivedHttpError(view: WebView, request: WebResourceRequest, response: WebResourceResponse) {
            if (request.isForMainFrame && response.statusCode >= 400) {
                failAndFinish("教务系统返回 HTTP ${response.statusCode}，请稍后重试。", schoolHttpError(response.statusCode), response.statusCode)
            }
        }

        override fun onReceivedSslError(view: WebView, sslHandler: SslErrorHandler, error: SslError) {
            sslHandler.cancel()
            failAndFinish("安全连接失败，已拒绝绕过证书校验。", "permission_denied")
        }

        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            failAndFinish("教务登录页面进程已终止，请重试。", "unexpected", interrupted = true)
            return true
        }
    }

    private fun handleNavigation(url: String, mainFrame: Boolean): Boolean {
        if (!mainFrame || GradeExportSecurity.isAllowedUrl(url)) return false
        failAndFinish("页面尝试跳转到未确认的域名（${GradeExportSecurity.blockedHost(url)}），已阻止以保护登录状态。", "permission_denied")
        return true
    }

    private fun verifyLogin(manual: Boolean) {
        if (completed.get() || verifying) return
        val currentUrl = webView.url
        if (GradeExportSecurity.isLoggedInUrl(currentUrl)) {
            captureCookiesAndFinish()
            return
        }
        verifying = true
        webView.evaluateJavascript(
            "(() => Boolean(document.querySelector('#sessionUser') || document.querySelector('#sessionUserKey') || document.querySelector('a[href*=\\\"logout\\\"]')))()",
        ) { result ->
            verifying = false
            if (completed.get()) return@evaluateJavascript
            if (result == "true" && GradeExportSecurity.isAllowedUrl(webView.url)) {
                captureCookiesAndFinish()
            } else if (manual) {
                Toast.makeText(this, "尚未检测到登录成功，请完成登录后再试", Toast.LENGTH_LONG).show()
            }
        }
    }

    private fun captureCookiesAndFinish() {
        if (completed.get()) return
        val manager = CookieManager.getInstance()
        manager.flush()
        val vault = SchoolSessionVault.get(this)
        val extracted = vault.extractFromCookieManager(manager)
        if (!extracted.hasAcademicCookies()) {
            statusView.text = "尚未检测到有效教务会话，请完成登录后重试"
            Toast.makeText(this, "尚未获取到有效教务 Cookie，请稍后重试", Toast.LENGTH_SHORT).show()
            return
        }
        if (keepLoginState && vaultEpoch >= 0L) {
            vault.mergeAndSaveIfEpoch(extracted.cookies(), vaultEpoch)
        }
        handler.removeCallbacks(accessTimeout)
        completeOnce(LoginOutcome(succeeded = true, jar = extracted))
        setResult(Activity.RESULT_OK)
        finish()
    }

    private fun failAndFinish(message: String, code: String, status: Int? = null, interrupted: Boolean = false) {
        if (!completed.get()) {
            handler.removeCallbacks(accessTimeout)
            completeOnce(LoginOutcome(succeeded = false, errorMessage = message), interrupted, code, status)
            setResult(Activity.RESULT_CANCELED)
            finish()
        }
    }

    private fun cancelAndFinish() {
        handler.removeCallbacks(accessTimeout)
        completeOnce(LoginOutcome(succeeded = false))
        setResult(Activity.RESULT_CANCELED)
        finish()
    }

    private fun completeOnce(outcome: LoginOutcome, interrupted: Boolean = false, code: String? = null, status: Int? = null) {
        if (completed.compareAndSet(false, true)) {
            val stage = when {
                interrupted -> "interrupted"
                outcome.succeeded -> "succeeded"
                outcome.errorMessage != null -> "failed"
                else -> "cancelled"
            }
            taskId?.let { AppDiagnostics.record(this, it, "session", "authentication", stage, code, "webview", status) }
            requestId?.let { SchoolTaskCoordinator.completeLogin(it, outcome) }
        }
    }

    override fun onDestroy() {
        handler.removeCallbacksAndMessages(null)
        if (!completed.get()) {
            completeOnce(LoginOutcome(succeeded = false), interrupted = true)
        }
        if (::webView.isInitialized) {
            webView.stopLoading()
            webView.loadUrl("about:blank")
            webView.clearHistory()
            webView.removeAllViews()
            webView.destroy()
        }
        super.onDestroy()
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    companion object {
        const val EXTRA_REQUEST_ID = "loginRequestId"
        const val EXTRA_TASK_ID = "taskId"
        const val EXTRA_KEEP_LOGIN = "keepLoginState"
        const val EXTRA_VAULT_EPOCH = "vaultEpoch"
        const val EXTRA_TITLE = "title"
        private const val BASE_URL = "https://jw.qlu.edu.cn/"
        private const val ACCESS_TIMEOUT_MS = 60_000L
    }
}
