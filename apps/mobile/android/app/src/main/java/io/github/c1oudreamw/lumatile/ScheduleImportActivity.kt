package io.github.c1oudreamw.lumatile

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.net.http.SslError
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Base64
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
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.security.MessageDigest
import org.json.JSONObject
import org.json.JSONTokener

@SuppressLint("SetTextI18n")
class ScheduleImportActivity : AppCompatActivity() {
    private val creditMode by lazy { intent.getBooleanExtra(EXTRA_CREDIT_REPORT, false) }
    private val toolName get() = if (creditMode) "学分修读情况" else "导入课表"
    private val handler = Handler(Looper.getMainLooper())
    private var keepLoginState = true
    private var vaultEpoch = -1L
    private var taskId: String? = null
    private var cleanedUp = false
    private lateinit var webView: WebView
    private lateinit var statusView: TextView
    private lateinit var progressBar: ProgressBar
    private lateinit var actionButton: Button
    private var pageLoaded = false
    private var transferStarted = false
    private var polling = false
    private val captureTimeout = Runnable { fail("$toolName 超时，请关闭后重新尝试。", "timeout") }
    private val transferTimeout = Runnable { fail("接收数据超时，请检查网络后重新尝试。", "timeout") }
    private var completed = false
    private var diagnosticClosed = false
    private var resultDelivered = false
    private var temporaryFile: File? = null
    private val domCaptureScript by lazy { assets.open("qlu-schedule-dom.js").bufferedReader().use { it.readText() } }
    private val creditCaptureScript by lazy { assets.open("credit-capture.js").bufferedReader().use { it.readText() } }
    private val scheduleExportInterceptorScript by lazy { assets.open("schedule-export-interceptor.js").bufferedReader().use { it.readText() } }

    private val accessTimeout = Runnable {
        if (!pageLoaded) fail(SCHOOL_NETWORK_MESSAGE, "timeout")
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
        buildUi()
        keepLoginState = intent.getBooleanExtra(EXTRA_KEEP_LOGIN, true)
        val extraEpoch = intent.getLongExtra(EXTRA_VAULT_EPOCH, -1L)
        vaultEpoch = if (extraEpoch >= 0L) extraEpoch else SchoolSessionVault.get(this).currentEpoch()
        taskId = intent.getStringExtra(EXTRA_TASK_ID)
        if (savedInstanceState != null && creditMode) {
            fail("统计因页面重建而中断，请关闭后重新开始。", interrupted = true)
            return
        }
        SchoolTaskCoordinator.current()?.takeIf { taskId != null && it.taskId == taskId }?.cancelHandle?.onCancel {
            runOnUiThread {
                if (!isFinishing && !isDestroyed && !completed) cancelAndFinish()
            }
        }
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (!transferStarted && webView.canGoBack()) webView.goBack() else cancelAndFinish()
            }
        })
        configureWebView()
        if (keepLoginState) {
            runCatching { SchoolSessionVault.get(this).injectIntoCookieManager(CookieManager.getInstance()) }
        }
        status("正在连接教务系统…请保持校园网或学校 VPN 已连接")
        handler.postDelayed(accessTimeout, ACCESS_TIMEOUT_MS)
        webView.loadUrl(BASE_URL)
    }

    private fun buildUi() {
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
        val root = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setBackgroundColor(bgColor) }
        val toolbar = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(padding, dp(8), dp(8), dp(8))
            setBackgroundColor(toolbarBg)
        }
        toolbar.addView(TextView(this).apply {
            text = "学校教务系统 · $toolName"; setTextColor(titleColor); textSize = 16f
            setTypeface(null, android.graphics.Typeface.BOLD)
        }, LinearLayout.LayoutParams(0, dp(48), 1f))
        toolbar.addView(Button(this).apply {
            text = "关闭"; setTextColor(actionTextColor); setBackgroundColor(Color.TRANSPARENT)
            setOnClickListener { cancelAndFinish() }
        }, LinearLayout.LayoutParams(dp(72), dp(48)))
        root.addView(toolbar)
        root.addView(View(this).apply { setBackgroundColor(dividerColor) }, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, maxOf(1, dp(1))))
        statusView = TextView(this).apply { setPadding(padding, dp(10), padding, dp(10)); setBackgroundColor(statusBg); setTextColor(statusTextColor); textSize = 13f }
        root.addView(statusView)
        progressBar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            isIndeterminate = true
            indeterminateTintList = ColorStateList.valueOf(progressTint)
            progressTintList = ColorStateList.valueOf(progressTint)
        }
        root.addView(progressBar, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(3)))
        webView = WebView(this)
        root.addView(webView, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        actionButton = Button(this).apply {
            text = "我已完成登录，继续"; isAllCaps = false; setTextColor(Color.WHITE)
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                cornerRadius = dp(14).toFloat()
                setColor(primaryColor)
            }
            visibility = View.GONE
            setOnClickListener { verifyLoginAndContinue(true) }
        }
        root.addView(actionButton, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(54)).apply { setMargins(padding, dp(8), padding, dp(12)) })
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
        CookieManager.getInstance().apply { setAcceptCookie(true); setAcceptThirdPartyCookies(webView, false) }
        webView.webChromeClient = WebChromeClient()
        webView.webViewClient = RestrictedClient()
    }

    private inner class RestrictedClient : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = handleNavigation(request.url.toString(), request.isForMainFrame)
        @Deprecated("Deprecated in Android") override fun shouldOverrideUrlLoading(view: WebView, url: String) = handleNavigation(url, true)

        override fun onPageFinished(view: WebView, url: String) {
            if (!GradeExportSecurity.isAllowedUrl(url) || completed) return
            if (!pageLoaded) { pageLoaded = true; handler.removeCallbacks(accessTimeout) }
            if (creditMode && isAcademicProgressPage(url)) {
                actionButton.visibility = View.GONE
                status("正在读取学业情况与培养方案…")
                waitForAcademicProgressTree(0)
            } else if (!creditMode && ScheduleImportSecurity.isSchedulePage(url)) {
                actionButton.text = "导入当前课表"
                actionButton.isEnabled = true
                actionButton.visibility = View.VISIBLE
                actionButton.setOnClickListener { captureDomSchedule() }
                progressBar.visibility = View.GONE
                status("请选择学年、学期并查询，然后点击下方“导入当前课表”；若读取失败，也可点击页面中的“输出EXCEL”回退")
                installExportInterceptor()
            } else {
                status("请在学校页面手动登录，完成后 App 会自动进入${if (creditMode) "学分统计" else "个人课表"}")
                actionButton.visibility = View.VISIBLE
                verifyLoginAndContinue(false)
            }
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (request.isForMainFrame) {
                val tlsFailed = error.errorCode == ERROR_FAILED_SSL_HANDSHAKE
                fail(if (tlsFailed) "安全连接失败，已拒绝绕过证书校验。" else SCHOOL_NETWORK_MESSAGE,
                    when {
                        tlsFailed -> "permission_denied"
                        error.errorCode == ERROR_TIMEOUT -> "timeout"
                        else -> "network_unavailable"
                    })
            }
        }
        override fun onReceivedHttpError(view: WebView, request: WebResourceRequest, response: WebResourceResponse) {
            if (request.isForMainFrame && response.statusCode >= 400) {
                fail("教务系统返回 HTTP ${response.statusCode}，请稍后重试。", schoolHttpError(response.statusCode), response.statusCode)
            }
        }
        override fun onReceivedSslError(view: WebView, sslHandler: SslErrorHandler, error: SslError) {
            sslHandler.cancel(); fail("安全连接失败，已拒绝绕过证书校验。", "permission_denied")
        }
        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            taskId?.let { AppDiagnostics.record(this@ScheduleImportActivity, it, "runtime", "render", "exception", "unexpected", "webview", runtime = "native") }
            fail("教务页面进程已终止，请重新导入。", interrupted = true); return true
        }
    }

    private fun handleNavigation(url: String, mainFrame: Boolean): Boolean {
        if (creditMode && polling && mainFrame) {
            fail("统计过程中页面发生跳转，请关闭后重新登录统计。"); return true
        }
        if (!mainFrame || GradeExportSecurity.isAllowedUrl(url)) return false
        fail("页面尝试跳转到未确认的域名（${GradeExportSecurity.blockedHost(url)}），已阻止。", "permission_denied")
        return true
    }

    private fun verifyLoginAndContinue(manual: Boolean) {
        if (completed || (creditMode && polling) || (if (creditMode) isAcademicProgressPage(webView.url) else ScheduleImportSecurity.isSchedulePage(webView.url))) return
        if (GradeExportSecurity.isLoggedInUrl(webView.url)) { openSchedulePage(); return }
        webView.evaluateJavascript("(() => Boolean(document.querySelector('#sessionUser') || document.querySelector('#sessionUserKey') || document.querySelector('a[href*=\\\"logout\\\"]')))()") { result ->
            if (result == "true" && GradeExportSecurity.isAllowedUrl(webView.url)) openSchedulePage()
            else if (manual) Toast.makeText(this, "尚未检测到登录成功，请完成登录后再试", Toast.LENGTH_LONG).show()
        }
    }

    private fun openSchedulePage() {
        taskId?.let { AppDiagnostics.record(this, it, "session", "authentication", "succeeded", channel = "webview") }
        syncCookiesToVault()
        actionButton.visibility = View.GONE
        status("登录已验证，正在打开${if (creditMode) "学业情况查询" else "个人课表"}…")
        webView.loadUrl(if (creditMode) ACADEMIC_PROGRESS_URL else ScheduleImportSecurity.SCHEDULE_URL)
    }

    private fun isAcademicProgressPage(url: String?) = GradeExportSecurity.isAllowedUrl(url) &&
        url?.substringBefore('?') == ACADEMIC_PROGRESS_URL.substringBefore('?')

    private fun waitForAcademicProgressTree(attempt: Int) {
        if (completed || polling) return
        if (!isAcademicProgressPage(webView.url)) { fail("学业情况页面已离开，请重新统计。"); return }
        webView.evaluateJavascript("Boolean(document.querySelectorAll('li[fxfyqjd_id], li[xfyqjd_id], div.title[xfyqjd_id]').length > 0)") { ready ->
            if (completed) return@evaluateJavascript
            if (ready == "true") installExportInterceptor()
            else if (attempt >= 60) fail("学业情况页面培养方案树未加载，请检查网络后重试。", "timeout")
            else handler.postDelayed({ waitForAcademicProgressTree(attempt + 1) }, 500L)
        }
    }

    private fun installExportInterceptor() {
        if (completed || (creditMode && polling)) return
        val script = if (creditMode) creditCaptureScript else scheduleExportInterceptorScript
        webView.evaluateJavascript(script) { installed ->
            if (installed != "true") fail("无法启动$toolName，教务页面可能已更新。")
            else if (!polling) {
                polling = true
                handler.postDelayed(captureTimeout, 15 * 60_000L)
                pollExport()
            }
        }
    }

    private fun pollExport() {
        if (completed) return
        webView.evaluateJavascript("JSON.stringify(window.__LUMATILE_SCHEDULE_IMPORT__ && {message:window.__LUMATILE_SCHEDULE_IMPORT__.message,started:window.__LUMATILE_SCHEDULE_IMPORT__.started,result:window.__LUMATILE_SCHEDULE_IMPORT__.result})") { raw ->
            if (completed) return@evaluateJavascript
            try {
                val encoded = JSONTokener(raw).nextValue() as? String
                val state = encoded?.let(::JSONObject)
                if (creditMode && state?.optString("message")?.isNotBlank() == true) status(state.optString("message"))
                if (state?.optBoolean("started") == true && !transferStarted) {
                    transferStarted = true
                    actionButton.visibility = View.GONE
                    handler.postDelayed(transferTimeout, 60_000L)
                    progressBar.visibility = View.VISIBLE
                    status("正在接收并校验${if (creditMode) "学分统计数据" else "教务课表"}…")
                }
                val result = state?.optString("result")
                if (result.isNullOrEmpty() || result == "null") handler.postDelayed(::pollExport, POLL_MS)
                else receiveExport(JSONObject(result))
            } catch (_: Exception) { handler.postDelayed(::pollExport, POLL_MS) }
        }
    }

    private fun captureDomSchedule() {
        if (completed || transferStarted || !ScheduleImportSecurity.isSchedulePage(webView.url)) return
        actionButton.isEnabled = false
        progressBar.visibility = View.VISIBLE
        status("正在读取并校验当前网页课表…")
        val script = "window.__LUMATILE_QLU_DOM_NATIVE__=true;window.__LUMATILE_QLU_DOM_FORCE__=true;\n$domCaptureScript"
        webView.evaluateJavascript(script) { raw ->
            if (completed) return@evaluateJavascript
            actionButton.isEnabled = true
            try {
                val encoded = JSONTokener(raw).nextValue() as? String
                val state = encoded?.let(::JSONObject) ?: throw IOException("网页没有返回课表数据")
                val dom = state.optJSONObject("result")
                    ?: throw IOException(state.optString("error", "当前页面没有找到可导入的课程"))
                val bytes = dom.toString().toByteArray(Charsets.UTF_8)
                if (bytes.isEmpty() || bytes.size > MAX_DOM_BYTES) throw IOException("网页课表数据为空或超过安全限制")
                val file = File(cacheDir, "school-schedule-${System.currentTimeMillis()}.qlu-dom.json")
                file.writeBytes(bytes)
                temporaryFile = file
                completed = true
                resultDelivered = true
                syncCookiesToVault()
                cleanupLoginIfNeeded()
                setResult(Activity.RESULT_OK, Intent()
                    .putExtra(EXTRA_FILE_PATH, file.absolutePath)
                    .putExtra(EXTRA_FILE_NAME, "教务网页课表")
                    .putExtra(EXTRA_SOURCE_KIND, SOURCE_QLU_DOM))
                finish()
            } catch (error: Exception) {
                progressBar.visibility = View.GONE
                status("网页课表读取失败：${error.message}。请点击页面中的“输出EXCEL”继续导入。")
            }
        }
    }

    private fun receiveExport(result: JSONObject) {
        if (!result.optBoolean("ok")) { fail(result.optString("message", "教务系统导出失败")); return }
        val total = result.optLong("total")
        val length = result.optInt("base64Length")
        if (total <= 0 || total > MAX_FILE_SIZE || length <= 0 || length.toLong() != ((total + 2) / 3) * 4) { fail("导出文件为空或超过 20 MiB 安全限制。"); return }
        temporaryFile = File(cacheDir, "school-schedule-${System.currentTimeMillis()}.part").apply { delete() }
        readChunk(0, length, total, 0, result.optString("sha256"))
    }

    private fun readChunk(offset: Int, base64Length: Int, expectedBytes: Long, writtenBytes: Long, expectedSha256: String) {
        if (completed) return
        if (offset >= base64Length) { finishTransfer(expectedBytes, writtenBytes, expectedSha256); return }
        val end = minOf(offset + CHUNK_SIZE, base64Length)
        webView.evaluateJavascript("window.__LUMATILE_SCHEDULE_IMPORT__.base64.slice($offset,$end)") { raw ->
            try {
                val bytes = Base64.decode(JSONTokener(raw).nextValue() as String, Base64.DEFAULT)
                FileOutputStream(temporaryFile, true).use { it.write(bytes) }
                readChunk(end, base64Length, expectedBytes, writtenBytes + bytes.size, expectedSha256)
            } catch (_: IOException) { fail("数据传输失败，请重新尝试。", "write_failed") }
            catch (_: Exception) { fail("数据传输失败，请重新尝试。", "invalid_response") }
        }
    }

    private fun finishTransfer(expectedBytes: Long, writtenBytes: Long, expectedSha256: String) {
        val file = temporaryFile ?: return fail("临时文件不存在，请重新尝试。", "read_failed")
        Thread {
            var failure = "integrity_failed"
            try {
                if (writtenBytes != expectedBytes || file.length() != expectedBytes) throw IOException("文件长度不一致")
                failure = "read_failed"
                val digest = MessageDigest.getInstance("SHA-256").digest(file.readBytes()).joinToString("") { "%02x".format(it) }
                failure = "integrity_failed"
                if (!digest.equals(expectedSha256, true)) throw IOException("文件摘要不一致")
                failure = "read_failed"
                if (creditMode) {
                    val bytes = file.readBytes()
                    failure = "parse_failed"
                    val data = JsonCodec.parseObject(bytes)
                    failure = "invalid_data"
                    if (JsonCodec.asLongOrNull(data["schemaVersion"]) != 2L ||
                        JsonCodec.asList(data["nodes"]).isNullOrEmpty()
                    ) {
                        throw IOException("学业进度数据格式无效")
                    }
                } else {
                    val header = ByteArray(4)
                    file.inputStream().use { java.io.DataInputStream(it).readFully(header) }
                    failure = "invalid_response"
                    if (!header.contentEquals(XLS_MAGIC) && !header.contentEquals(XLSX_MAGIC)) {
                        throw IOException("响应不是 Excel 文件")
                    }
                }
                runOnUiThread {
                    if (isDestroyed || isFinishing || completed) { file.delete(); return@runOnUiThread }
                    completed = true
                    resultDelivered = true
                    syncCookiesToVault()
                    cleanupLoginIfNeeded()
                    setResult(Activity.RESULT_OK, Intent().putExtra(EXTRA_FILE_PATH, file.absolutePath).putExtra(EXTRA_FILE_NAME, if (creditMode) "学分修读情况.json" else "教务课表.xls"))
                    finish()
                }
            } catch (error: Exception) { runOnUiThread { fail("数据校验失败：${error.message}", failure) } }
        }.start()
    }

    private fun syncCookiesToVault() {
        if (!keepLoginState || vaultEpoch < 0L) return
        runCatching {
            val manager = CookieManager.getInstance()
            manager.flush()
            val vault = SchoolSessionVault.get(this)
            val extracted = vault.extractFromCookieManager(manager)
            if (extracted.hasAcademicCookies()) {
                vault.mergeAndSaveIfEpoch(extracted.cookies(), vaultEpoch)
            }
        }
    }

    private fun cleanupLoginIfNeeded() {
        if (cleanedUp) return
        cleanedUp = true
        if (keepLoginState) {
            CookieManager.getInstance().flush()
            return
        }
        SchoolSessionVault.get(this).clear()
        if (::webView.isInitialized) {
            webView.clearCache(true)
            webView.clearHistory()
        }
        SchoolSessionVault.clearWebViewSession()
    }

    private fun status(message: String) { statusView.text = message }
    private fun fail(message: String, code: String = "invalid_response", status: Int? = null, interrupted: Boolean = false) {
        if (completed) return
        completed = true
        if (interrupted) {
            diagnostic("interrupted")
        } else {
            diagnostic("failed", code, status)
        }
        handler.removeCallbacksAndMessages(null)
        cleanupLoginIfNeeded()
        progressBar.visibility = View.GONE
        statusView.text = message
        actionButton.text = "关闭并返回"
        actionButton.visibility = View.VISIBLE
        actionButton.setOnClickListener { cancelAndFinish() }
    }
    private fun cancelAndFinish() {
        if (!completed) {
            diagnostic("cancelled")
        }
        cleanupLoginIfNeeded()
        setResult(Activity.RESULT_CANCELED)
        finish()
    }

    override fun onDestroy() {
        handler.removeCallbacksAndMessages(null)
        if (!completed) diagnostic("interrupted")
        if (!resultDelivered) {
            temporaryFile?.delete()
            cleanupLoginIfNeeded()
        }
        taskId?.let(SchoolTaskCoordinator::release)
        if (::webView.isInitialized) { webView.stopLoading(); webView.loadUrl("about:blank"); webView.removeAllViews(); webView.destroy() }
        super.onDestroy()
    }

    private fun diagnostic(outcome: String, code: String? = null, status: Int? = null) {
        if (diagnosticClosed) return
        diagnosticClosed = true
        val module = if (creditMode) "credits" else "schedule"
        taskId?.let { AppDiagnostics.record(this, it, module, "collect", outcome, code, "webview", status) }
    }

    private fun dp(value: Int) = (value * resources.displayMetrics.density).toInt()

    companion object {
        const val EXTRA_FILE_PATH = "filePath"
        const val EXTRA_FILE_NAME = "fileName"
        const val EXTRA_SOURCE_KIND = "sourceKind"
        const val EXTRA_CREDIT_REPORT = "creditReport"
        const val EXTRA_KEEP_LOGIN = "keepLoginState"
        const val EXTRA_VAULT_EPOCH = "vaultEpoch"
        const val EXTRA_TASK_ID = "taskId"
        const val SOURCE_QLU_DOM = "qlu-dom"
        private const val ACADEMIC_PROGRESS_URL =
            "https://jw.qlu.edu.cn/jwglxt/xsxy/xsxyqk_cxXsxyqkIndex.html?gnmkdm=N105515&layout=default"
        private const val BASE_URL = "https://jw.qlu.edu.cn/"
        private const val MAX_FILE_SIZE = 20L * 1024 * 1024
        private const val MAX_DOM_BYTES = 2 * 1024 * 1024
        private const val CHUNK_SIZE = 128 * 1024
        private const val ACCESS_TIMEOUT_MS = 60_000L
        private const val POLL_MS = 250L
        private const val SCHOOL_NETWORK_MESSAGE = "无法连接教务系统，请连接校园网或使用学校 VPN 后重试。"
        private val XLS_MAGIC = byteArrayOf(0xD0.toByte(), 0xCF.toByte(), 0x11, 0xE0.toByte())
        private val XLSX_MAGIC = byteArrayOf('P'.code.toByte(), 'K'.code.toByte(), 3, 4)
    }
}
