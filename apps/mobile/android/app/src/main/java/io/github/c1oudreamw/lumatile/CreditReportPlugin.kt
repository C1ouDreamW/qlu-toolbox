package io.github.c1oudreamw.lumatile

import android.app.Activity
import android.content.Intent
import androidx.activity.result.ActivityResult
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.ActivityCallback
import com.getcapacitor.annotation.CapacitorPlugin
import java.io.File
import java.util.UUID
import java.util.concurrent.Executors
import org.json.JSONObject

@CapacitorPlugin(name = "CreditReport")
class CreditReportPlugin : Plugin() {
    private val apiExecutor = Executors.newCachedThreadPool()
    private val snapshotStore by lazy { CreditSnapshotStore.default(context) }
    @Volatile private var pendingTaskId: String? = null
    @Volatile private var pendingKeepLogin = true

    @PluginMethod
    fun getSnapshot(call: PluginCall) {
        apiExecutor.execute {
            try {
                val snapshot = snapshotStore.load()
                val payload = if (snapshot != null) {
                    JSObject(JsonCodec.stringify(snapshot))
                } else {
                    JSONObject.NULL
                }
                activity.runOnUiThread { call.resolve(JSObject().put("capture", payload)) }
            } catch (_: Exception) {
                activity.runOnUiThread { call.resolve(JSObject().put("capture", JSONObject.NULL)) }
            }
        }
    }

    @PluginMethod
    fun clearSnapshot(call: PluginCall) {
        apiExecutor.execute {
            try {
                snapshotStore.clear()
                activity.runOnUiThread { call.resolve() }
            } catch (_: Exception) {
                activity.runOnUiThread { call.reject("无法清除本地学业记录") }
            }
        }
    }

    @PluginMethod
    fun start(call: PluginCall) {
        val keepLogin = call.getBoolean("keepLoginState", true) == true
        val rawChannel = call.getString("channel", "auto") ?: "auto"
        val channel = if (rawChannel == "webview") "webview" else "auto"
        val taskId = UUID.randomUUID().toString()
        val acquired = SchoolTaskCoordinator.tryAcquire(SchoolTaskType.CREDIT, taskId)
        if (acquired == null) {
            call.reject("已有教务任务正在进行，请先完成或取消当前任务")
            return
        }
        val vault = SchoolSessionVault.get(context)
        val vaultEpoch = vault.currentEpoch()
        if (channel == "webview") {
            launchCreditWebView(call, taskId, keepLogin, vaultEpoch, "正在打开教务浏览器…")
            return
        }
        apiExecutor.execute {
            runAutoCreditReport(
                call = call,
                taskId = taskId,
                keepLogin = keepLogin,
                vault = vault,
                vaultEpoch = vaultEpoch,
                cancelHandle = acquired.cancelHandle,
                initialJar = null,
                loginAttempted = false,
                webviewFallbackAttempted = false,
            )
        }
    }

    @PluginMethod
    fun cancel(call: PluginCall) {
        SchoolTaskCoordinator.cancel(type = SchoolTaskType.CREDIT)
        call.resolve()
    }

    private fun runAutoCreditReport(
        call: PluginCall,
        taskId: String,
        keepLogin: Boolean,
        vault: SchoolSessionVault,
        vaultEpoch: Long,
        cancelHandle: CancelHandle,
        initialJar: CookieJar?,
        loginAttempted: Boolean,
        webviewFallbackAttempted: Boolean,
    ) {
        if (cancelHandle.isCancelled()) {
            finishCreditCancelled(call, taskId, keepLogin, vault)
            return
        }
        val jar = initialJar ?: vault.load()
        if (!loginAttempted && !jar.hasUsableCookies()) {
            promptCreditLogin(call, taskId, keepLogin, vault, vaultEpoch, cancelHandle, webviewFallbackAttempted)
            return
        }
        val client = SchoolApiClient(
            vault = vault,
            vaultEpoch = vaultEpoch,
            initialJar = jar,
            keepLogin = keepLogin,
            cancelHandle = cancelHandle,
            diagnostic = AppDiagnostics.schoolApi(context, taskId, "credits"),
        )
        val outcome = client.fetchCreditReport { progress ->
            emitEvent(taskId, "api", progress.stage, progress.message, progress.step, progress.totalSteps)
        }
        when (outcome) {
            is ApiOutcome.Success -> {
                try {
                    val captureJson = saveCapture(taskId, "api", outcome.data)
                    activity.runOnUiThread { call.resolve(JSObject().put("capture", captureJson).put("diagnosticTraceId", taskId)) }
                } catch (_: Exception) {
                    activity.runOnUiThread { call.reject("无法保存或解析学业进度数据，请重试") }
                } finally {
                    if (!keepLogin) clearAllSessionData(vault)
                    SchoolTaskCoordinator.release(taskId)
                }
            }
            is ApiOutcome.NeedsLogin -> {
                if (!loginAttempted) {
                    promptCreditLogin(call, taskId, keepLogin, vault, vaultEpoch, cancelHandle, webviewFallbackAttempted)
                } else if (!webviewFallbackAttempted) {
                    launchCreditWebView(call, taskId, keepLogin, vaultEpoch, "快速接口登录态仍不可用，正在切换浏览器通道…")
                } else {
                    if (!keepLogin) clearAllSessionData(vault)
                    SchoolTaskCoordinator.release(taskId)
                    activity.runOnUiThread { call.reject(outcome.reason) }
                }
            }
            is ApiOutcome.FallbackToWebView -> {
                if (!webviewFallbackAttempted) {
                    launchCreditWebView(call, taskId, keepLogin, vaultEpoch, outcome.reason)
                } else {
                    if (!keepLogin) clearAllSessionData(vault)
                    SchoolTaskCoordinator.release(taskId)
                    activity.runOnUiThread { call.reject(outcome.reason) }
                }
            }
            is ApiOutcome.Cancelled -> finishCreditCancelled(call, taskId, keepLogin, vault)
            is ApiOutcome.Failed -> {
                if (!keepLogin) clearAllSessionData(vault)
                SchoolTaskCoordinator.release(taskId)
                activity.runOnUiThread { call.reject(outcome.message) }
            }
        }
    }

    private fun promptCreditLogin(
        call: PluginCall,
        taskId: String,
        keepLogin: Boolean,
        vault: SchoolSessionVault,
        vaultEpoch: Long,
        cancelHandle: CancelHandle,
        webviewFallbackAttempted: Boolean,
    ) {
        emitEvent(taskId, "api", "waiting_login", "请在教务窗口完成登录，成功后将自动继续快速接口…", 1, 4)
        val requestId = UUID.randomUUID().toString()
        SchoolTaskCoordinator.registerLoginCallback(requestId) { loginOutcome ->
            if (cancelHandle.isCancelled() || (!loginOutcome.succeeded && loginOutcome.errorMessage == null)) {
                finishCreditCancelled(call, taskId, keepLogin, vault)
                return@registerLoginCallback
            }
            if (!loginOutcome.succeeded) {
                if (!keepLogin) clearAllSessionData(vault)
                SchoolTaskCoordinator.release(taskId)
                activity.runOnUiThread { call.reject(loginOutcome.errorMessage ?: "教务登录失败") }
                return@registerLoginCallback
            }
            apiExecutor.execute {
                runAutoCreditReport(
                    call = call,
                    taskId = taskId,
                    keepLogin = keepLogin,
                    vault = vault,
                    vaultEpoch = vaultEpoch,
                    cancelHandle = cancelHandle,
                    initialJar = loginOutcome.jar,
                    loginAttempted = true,
                    webviewFallbackAttempted = webviewFallbackAttempted,
                )
            }
        }
        activity.runOnUiThread {
            if (cancelHandle.isCancelled()) {
                SchoolTaskCoordinator.cancelLogin(requestId)
                return@runOnUiThread
            }
            try {
                activity.startActivity(Intent(context, SchoolLoginActivity::class.java).apply {
                    putExtra(SchoolLoginActivity.EXTRA_REQUEST_ID, requestId)
                    putExtra(SchoolLoginActivity.EXTRA_TASK_ID, taskId)
                    putExtra(SchoolLoginActivity.EXTRA_KEEP_LOGIN, keepLogin)
                    putExtra(SchoolLoginActivity.EXTRA_VAULT_EPOCH, vaultEpoch)
                    putExtra(SchoolLoginActivity.EXTRA_TITLE, "学校教务系统 · 学分统计登录")
                })
            } catch (_: Exception) {
                AppDiagnostics.record(context, taskId, "session", "authentication", "failed", "unexpected", "webview")
                SchoolTaskCoordinator.completeLogin(requestId, LoginOutcome(false, errorMessage = "无法打开教务登录页面"))
            }
        }
    }

    private fun launchCreditWebView(
        call: PluginCall,
        taskId: String,
        keepLogin: Boolean,
        vaultEpoch: Long,
        message: String,
    ) {
        pendingTaskId = taskId
        pendingKeepLogin = keepLogin
        AppDiagnostics.record(context, taskId, "credits", "navigate", "started", channel = "webview")
        emitEvent(taskId, "webview", "browser", message, 0, 0)
        activity.runOnUiThread {
            try {
                startActivityForResult(
                    call,
                    Intent(context, ScheduleImportActivity::class.java)
                        .putExtra(ScheduleImportActivity.EXTRA_CREDIT_REPORT, true)
                        .putExtra(ScheduleImportActivity.EXTRA_TASK_ID, taskId)
                        .putExtra(ScheduleImportActivity.EXTRA_KEEP_LOGIN, keepLogin)
                        .putExtra(ScheduleImportActivity.EXTRA_VAULT_EPOCH, vaultEpoch),
                    "creditResult",
                )
            } catch (error: Exception) {
                AppDiagnostics.record(context, taskId, "credits", "navigate", "failed", "unexpected", "webview")
                pendingTaskId = null
                if (!keepLogin) clearAllSessionData(SchoolSessionVault.get(context))
                SchoolTaskCoordinator.release(taskId)
                call.reject("无法打开教务页面", error)
            }
        }
    }

    private fun finishCreditCancelled(call: PluginCall, taskId: String, keepLogin: Boolean, vault: SchoolSessionVault) {
        AppDiagnostics.record(context, taskId, "credits", "collect", "cancelled")
        if (!keepLogin) clearAllSessionData(vault)
        SchoolTaskCoordinator.release(taskId)
        activity.runOnUiThread { call.resolve(JSObject().put("capture", JSONObject.NULL)) }
    }

    private fun clearAllSessionData(vault: SchoolSessionVault) {
        vault.clear()
        activity.runOnUiThread { SchoolSessionVault.clearWebViewSession() }
    }

    private fun emitEvent(
        taskId: String,
        channel: String,
        stage: String,
        message: String,
        step: Int,
        totalSteps: Int,
    ) {
        val event = JSObject().apply {
            put("taskId", taskId)
            put("channel", channel)
            put("stage", stage)
            put("message", message)
            put("step", step)
            put("totalSteps", totalSteps)
        }
        activity.runOnUiThread { notifyListeners("creditReportEvent", event, true) }
    }

    @ActivityCallback
    private fun creditResult(call: PluginCall?, result: ActivityResult) {
        val taskId = pendingTaskId
        val keepLogin = pendingKeepLogin
        pendingTaskId = null
        if (!keepLogin) clearAllSessionData(SchoolSessionVault.get(context))
        taskId?.let(SchoolTaskCoordinator::release)
        val path = result.data?.getStringExtra(ScheduleImportActivity.EXTRA_FILE_PATH)
        if (result.resultCode != Activity.RESULT_OK || path.isNullOrBlank()) {
            if (result.resultCode == Activity.RESULT_OK && taskId != null) {
                AppDiagnostics.record(context, taskId, "credits", "collect", "failed", "invalid_response", "webview")
            }
            call?.resolve(JSObject().put("capture", JSONObject.NULL))
            return
        }
        val file = File(path)
        if (file.canonicalFile.parentFile != context.cacheDir.canonicalFile || !file.name.startsWith("school-schedule-")) {
            taskId?.let { AppDiagnostics.record(context, it, "credits", "collect", "failed", "permission_denied", "webview") }
            call?.reject("学分数据路径无效")
            return
        }
        apiExecutor.execute {
            var failure: String? = "invalid_data"
            try {
                if (file.length() !in 1..20L * 1024 * 1024) throw IllegalArgumentException("学业进度数据大小无效")
                failure = "read_failed"
                val bytes = file.readBytes()
                failure = "parse_failed"
                val parsed = JsonCodec.parseObject(bytes)
                failure = null
                val data = saveCapture(taskId, "webview", parsed)
                activity.runOnUiThread { call?.resolve(JSObject().put("capture", data).put("diagnosticTraceId", taskId)) }
            } catch (error: Exception) {
                if (taskId != null && failure != null) {
                    AppDiagnostics.record(context, taskId, "credits", "collect", "failed", failure, "webview")
                }
                activity.runOnUiThread { call?.reject(error.message ?: "读取学业进度数据失败") }
            } finally {
                file.delete()
            }
        }
    }

    private fun saveCapture(taskId: String?, channel: String, capture: Map<String, Any?>): JSObject {
        var saveStarted: Long? = null
        val saved = try {
            snapshotStore.save(capture) { clean ->
                val outcome = creditCollectionOutcome(clean["warnings"])
                taskId?.let { AppDiagnostics.record(context, it, "credits", "collect", outcome,
                    if (outcome == "partial") "invalid_response" else null, channel) }
                saveStarted = System.nanoTime()
            }
        } catch (error: Exception) {
            if (taskId != null) {
                val started = saveStarted
                if (started == null) AppDiagnostics.record(context, taskId, "credits", "collect", "failed", "invalid_data", channel)
                else AppDiagnostics.record(context, taskId, "credits", "save", "failed", "write_failed", channel, durationMs = diagnosticDuration(started))
            }
            throw error
        }
        taskId?.let { AppDiagnostics.record(context, it, "credits", "save", "succeeded", channel = channel,
            durationMs = saveStarted?.let { start -> diagnosticDuration(start) }) }
        return JSObject(JsonCodec.stringify(saved))
    }
}
