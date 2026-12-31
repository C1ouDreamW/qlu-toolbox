package io.github.c1oudreamw.lumatile

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import androidx.activity.result.ActivityResult
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.ActivityCallback
import com.getcapacitor.annotation.CapacitorPlugin
import java.io.File
import java.io.IOException
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import org.json.JSONObject

internal object AppDiagnostics {
    private var instance: DiagnosticsStore? = null

    @Synchronized
    fun store(context: Context): DiagnosticsStore = instance ?: run {
        val base = File(context.noBackupFilesDir, "diagnostics-${BuildConfig.RELEASE_CHANNEL}")
        DiagnosticsStore(File(base, "v1"), File(base, "disabled")).also { instance = it }
    }

    fun record(
        context: Context, trace: String, module: String, stage: String, outcome: String,
        code: String? = null, channel: String? = null, status: Int? = null, retry: Int? = null,
        runtime: String? = null, durationMs: Long? = null,
    ) {
        try {
            store(context).record(DiagnosticEvent.record(trace, module, stage, outcome, code, channel, status, retry, runtime, durationMs))
        } catch (_: IOException) { } catch (_: SecurityException) { }
    }

    fun schoolApi(context: Context, trace: String, module: String): SchoolDiagnostic =
        { stage, outcome, code, status, durationMs ->
            record(context, trace, if (stage == "renewal") "session" else module, stage, outcome, code, "api", status,
                retry = if (outcome == "retry") 1 else null, durationMs = durationMs)
        }

    fun gradeEvent(
        context: Context, trace: String, type: String, code: String?, channel: String?,
        durationMs: Long? = null, failure: String? = null, status: Int? = null,
    ) {
        when (type) {
            "artifact_ready" -> record(context, trace, "grades", "export", "succeeded", channel = channel, durationMs = durationMs)
            "artifact_saved" -> record(context, trace, "grades", "save", "succeeded", channel = channel, durationMs = durationMs)
            "save_cancelled" -> record(context, trace, "grades", "save", "cancelled", channel = channel)
            "cancelled" -> record(context, trace, "grades", "export", "cancelled", channel = channel)
            "interrupted" -> record(context, trace, "grades", "export", "interrupted", channel = channel)
            "error" -> {
                val diagnosticCode = failure ?: when (code) {
                    "SAVE_FAILED" -> "write_failed"
                    "SESSION_EXPIRED" -> "session_expired"
                    "NETWORK_ERROR", "SCHOOL_UNREACHABLE" -> "network_unavailable"
                    "EXPORT_HTTP_ERROR" -> "http_error"
                    "TRANSFER_INTEGRITY_FAILED" -> "integrity_failed"
                    "WORKBOOK_PARSE_FAILED" -> "parse_failed"
                    "SEMESTER_MISMATCH", "INVALID_ARGS" -> "invalid_data"
                    "LAUNCH_FAILED" -> "unexpected"
                    "NAVIGATION_BLOCKED", "TLS_ERROR" -> "permission_denied"
                    else -> "invalid_response"
                }
                val stage = when {
                    code == "SAVE_FAILED" || diagnosticCode == "write_failed" -> "save"
                    code in listOf("TRANSFER_INTEGRITY_FAILED", "WORKBOOK_PARSE_FAILED", "SEMESTER_MISMATCH") -> "parse"
                    else -> "export"
                }
                record(context, trace, "grades", stage, "failed", diagnosticCode, channel, status, durationMs = durationMs)
            }
        }
    }
}

@CapacitorPlugin(name = "Diagnostics")
class DiagnosticsPlugin : Plugin() {
    // 只在主 WebView 注册。管理操作不与接收日志共用一个队列。
    private val executor = ThreadPoolExecutor(
        1, 1, 5L, TimeUnit.SECONDS, ArrayBlockingQueue(16),
    ).apply { allowCoreThreadTimeOut(true) }

    @PluginMethod
    fun record(call: PluginCall) {
        try {
            val json = call.data.toString()
            if (json.length <= DIAGNOSTIC_LINE_BYTES) {
                AppDiagnostics.store(context).record(JsonCodec.parseObject(json))
            }
        } catch (_: IOException) { } catch (_: SecurityException) { }
        call.resolve()
    }

    @PluginMethod
    fun settings(call: PluginCall) = run(call) { store ->
        call.resolve(store.settings().toJs())
    }

    @PluginMethod
    fun setEnabled(call: PluginCall) {
        val enabled = call.data.opt("enabled") as? Boolean ?: run { call.reject("诊断设置无效"); return }
        run(call) { call.resolve(it.settings(enabled).toJs()) }
    }

    @PluginMethod
    fun clear(call: PluginCall) = run(call) { call.resolve(it.clear().toJs()) }

    @PluginMethod
    fun freeze(call: PluginCall) {
        val hours = call.data.opt("rangeHours") as? Int
        if (hours == null || hours !in DiagnosticEvent.ranges) { call.reject("诊断范围无效"); return }
        run(call) { store ->
            val snapshot = store.freeze(hours)
            call.resolve(JSObject().put("id", snapshot.id).put("contents", snapshot.contents))
        }
    }

    @PluginMethod
    fun validateSnapshot(call: PluginCall) = run(call) {
        call.resolve(JSObject().put("valid", it.snapshot(call.getString("id") ?: "") != null))
    }

    @PluginMethod
    fun release(call: PluginCall) = run(call) {
        it.release(call.getString("id") ?: "")
        call.resolve()
    }

    @PluginMethod
    fun save(call: PluginCall) = run(call) {
        if (it.snapshot(call.getString("id") ?: "") == null) {
            call.resolve(JSObject().put("outcome", "expired"))
            return@run
        }
        activity.runOnUiThread {
            try {
                startActivityForResult(call, Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                    addCategory(Intent.CATEGORY_OPENABLE)
                    type = "application/json"
                    putExtra(Intent.EXTRA_TITLE, "lumatile-diagnostics.json")
                }, "documentCreated")
            } catch (_: ActivityNotFoundException) {
                call.reject("系统无法选择保存位置")
            }
        }
    }

    @ActivityCallback
    private fun documentCreated(call: PluginCall?, result: ActivityResult) {
        if (call == null) return
        val destination = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || destination == null) {
            call.resolve(JSObject().put("outcome", "cancelled"))
            return
        }
        run(call) { store ->
            val saved = store.save(call.getString("id") ?: "") { contents ->
                val output = context.contentResolver.openOutputStream(destination, "wt")
                    ?: throw IOException("diagnostics export unavailable")
                output.use { it.write(contents.toByteArray(Charsets.UTF_8)) }
            }
            call.resolve(JSObject().put("outcome", if (saved) "saved" else "expired"))
        }
    }

    private fun run(call: PluginCall, action: (DiagnosticsStore) -> Unit) {
        try {
            executor.execute {
                try {
                    action(AppDiagnostics.store(context))
                } catch (_: IOException) {
                    call.reject("诊断文件操作失败，请检查剩余空间或保存位置")
                } catch (_: SecurityException) {
                    call.reject("没有访问诊断文件或保存位置的权限")
                } catch (_: InterruptedException) {
                    Thread.currentThread().interrupt()
                    call.reject("诊断文件操作已中断")
                }
            }
        } catch (_: RejectedExecutionException) {
            call.reject("诊断操作繁忙，请稍后重试")
        }
    }

    private fun DiagnosticSettings.toJs() = JSObject().put("enabled", enabled).put("bytes", bytes ?: JSONObject.NULL)
}
