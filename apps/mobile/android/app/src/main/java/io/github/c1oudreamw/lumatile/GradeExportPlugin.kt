package io.github.c1oudreamw.lumatile

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.result.ActivityResult
import androidx.core.content.FileProvider
import com.getcapacitor.JSArray
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.ActivityCallback
import com.getcapacitor.annotation.CapacitorPlugin
import java.io.IOException
import java.io.File
import java.util.UUID
import java.util.concurrent.Executors
import java.util.regex.Pattern
import org.json.JSONObject

@CapacitorPlugin(name = "GradeExport")
class GradeExportPlugin : Plugin() {
    private lateinit var repository: GradeTaskRepository
    private val workbookExecutor = Executors.newSingleThreadExecutor()
    private val apiExecutor = Executors.newCachedThreadPool()

    override fun load() {
        repository = GradeTaskRepository.get(context)
        cleanupOrphanedTempFiles()
        repository.clearShareDirectory()
        repository.cleanupExpiredArtifacts()
        repository.reconcileInterruptedTasks()
        GradeExportCoordinator.setEventSink { event -> activity.runOnUiThread { notifyListeners("gradeExportEvent", event, true) } }
    }

    private fun cleanupOrphanedTempFiles() {
        context.cacheDir.listFiles()?.forEach { file ->
            if (!file.isFile) return@forEach
            val name = file.name
            if ((name.startsWith("grade-api-") && name.endsWith(".xlsx")) ||
                (name.startsWith("grade-read-") && name.endsWith(".xlsx")) ||
                (name.startsWith("grade-transfer-") && name.endsWith(".part"))
            ) {
                file.delete()
            }
        }
    }

    @PluginMethod
    fun start(call: PluginCall) {
        val academicYear = call.getString("academicYear", "") ?: ""
        val semester = call.getString("semester", "") ?: ""
        val keepLogin = call.getBoolean("keepLoginState", true) == true
        val rawChannel = call.getString("channel", "auto") ?: "auto"
        val channel = if (rawChannel == "webview") "webview" else "auto"
        if (!YEAR.matcher(academicYear).matches() || semester !in setOf("3", "12")) {
            call.reject("学年或学期参数无效")
            return
        }
        val taskId = UUID.randomUUID().toString()
        val acquired = SchoolTaskCoordinator.tryAcquire(SchoolTaskType.GRADE, taskId)
        if (acquired == null || repository.getActive() != null || GradeExportCoordinator.hasAttachedActivity()) {
            acquired?.let { SchoolTaskCoordinator.release(it.taskId) }
            call.reject("已有教务任务正在进行，请先完成或取消当前任务")
            return
        }
        val vault = SchoolSessionVault.get(context)
        val vaultEpoch = vault.currentEpoch()
        val created = repository.create(taskId, academicYear, semester)
        if (channel == "webview") {
            emit("status", created, "正在打开教务浏览器…", channel = "webview")
            launchWebViewActivity(taskId, academicYear, semester, keepLogin, vaultEpoch)
            call.resolve(JSObject().apply { put("taskId", taskId) })
            return
        }
        call.resolve(JSObject().apply { put("taskId", taskId) })
        apiExecutor.execute {
            runAutoGradeExport(
                taskId = taskId,
                academicYear = academicYear,
                semester = semester,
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

    private fun runAutoGradeExport(
        taskId: String,
        academicYear: String,
        semester: String,
        keepLogin: Boolean,
        vault: SchoolSessionVault,
        vaultEpoch: Long,
        cancelHandle: CancelHandle,
        initialJar: CookieJar?,
        loginAttempted: Boolean,
        webviewFallbackAttempted: Boolean,
    ) {
        if (cancelHandle.isCancelled()) {
            finishGradeCancelled(taskId, keepLogin, "api")
            return
        }
        val jar = initialJar ?: vault.load()
        if (!loginAttempted && !jar.hasUsableCookies()) {
            promptGradeLogin(taskId, academicYear, semester, keepLogin, vault, vaultEpoch, cancelHandle, webviewFallbackAttempted)
            return
        }
        val client = SchoolApiClient(
            vault = vault,
            vaultEpoch = vaultEpoch,
            initialJar = jar,
            keepLogin = keepLogin,
            cancelHandle = cancelHandle,
            diagnostic = AppDiagnostics.schoolApi(context, taskId, "grades"),
        )
        val outcome = client.fetchGradeExport(academicYear, semester, context.cacheDir) { progress ->
            val updated = repository.stage(taskId, progress.stage, progress.message)
            updated?.let {
                emit("status", it, progress.message, channel = "api", step = progress.step, totalSteps = progress.totalSteps)
            }
        }
        when (outcome) {
            is ApiOutcome.Success -> {
                val exported = outcome.data
                val started = System.nanoTime()
                try {
                    val ready = repository.artifactReady(taskId, exported.tempFile, exported.displayName, exported.sha256)
                    if (ready != null) {
                        emit("artifact_ready", ready, ready.message, channel = "api", step = 3, totalSteps = 3, durationMs = diagnosticDuration(started))
                    } else {
                        val failed = repository.fail(taskId, "SAVE_FAILED", "保存临时成绩文件失败")
                        failed?.let { emit("error", it, it.message, code = "SAVE_FAILED", channel = "api", durationMs = diagnosticDuration(started)) }
                    }
                } catch (_: Exception) {
                    val failed = repository.fail(taskId, "SAVE_FAILED", "加密保存临时成绩文件失败，请重试")
                    failed?.let { emit("error", it, it.message, code = "SAVE_FAILED", channel = "api", durationMs = diagnosticDuration(started)) }
                } finally {
                    exported.tempFile.delete()
                    if (!keepLogin) clearAllSessionData(vault)
                    SchoolTaskCoordinator.release(taskId)
                }
            }
            is ApiOutcome.NeedsLogin -> {
                if (!loginAttempted) {
                    promptGradeLogin(taskId, academicYear, semester, keepLogin, vault, vaultEpoch, cancelHandle, webviewFallbackAttempted)
                } else if (!webviewFallbackAttempted) {
                    val updated = repository.stage(taskId, "opening_login", "快速接口登录态仍不可用，正在切换浏览器通道…")
                    updated?.let { emit("status", it, it.message, channel = "webview") }
                    launchWebViewActivity(taskId, academicYear, semester, keepLogin, vaultEpoch)
                } else {
                    val failed = repository.fail(taskId, "SESSION_EXPIRED", outcome.reason)
                    failed?.let { emit("error", it, it.message, code = "SESSION_EXPIRED", channel = "api") }
                    if (!keepLogin) clearAllSessionData(vault)
                    SchoolTaskCoordinator.release(taskId)
                }
            }
            is ApiOutcome.FallbackToWebView -> {
                if (!webviewFallbackAttempted) {
                    val updated = repository.stage(taskId, "opening_login", outcome.reason)
                    updated?.let { emit("status", it, it.message, channel = "webview") }
                    launchWebViewActivity(taskId, academicYear, semester, keepLogin, vaultEpoch)
                } else {
                    val failed = repository.fail(taskId, "QUERY_FAILED", outcome.reason)
                    failed?.let { emit("error", it, it.message, code = "QUERY_FAILED", channel = "api") }
                    if (!keepLogin) clearAllSessionData(vault)
                    SchoolTaskCoordinator.release(taskId)
                }
            }
            is ApiOutcome.Cancelled -> finishGradeCancelled(taskId, keepLogin, "api")
            is ApiOutcome.Failed -> {
                val failed = repository.fail(taskId, outcome.code, outcome.message)
                failed?.let { emit("error", it, it.message, code = outcome.code, channel = "api", diagnosed = true) }
                if (!keepLogin) clearAllSessionData(vault)
                SchoolTaskCoordinator.release(taskId)
            }
        }
    }

    private fun promptGradeLogin(
        taskId: String,
        academicYear: String,
        semester: String,
        keepLogin: Boolean,
        vault: SchoolSessionVault,
        vaultEpoch: Long,
        cancelHandle: CancelHandle,
        webviewFallbackAttempted: Boolean,
    ) {
        val updated = repository.stage(taskId, "waiting_login", "请在教务窗口完成登录，成功后将自动继续快速接口…")
        updated?.let { emit("status", it, it.message, channel = "api", step = 1, totalSteps = 3) }
        val requestId = UUID.randomUUID().toString()
        SchoolTaskCoordinator.registerLoginCallback(requestId) { loginOutcome ->
            if (cancelHandle.isCancelled() || (!loginOutcome.succeeded && loginOutcome.errorMessage == null)) {
                finishGradeCancelled(taskId, keepLogin, "api")
                return@registerLoginCallback
            }
            if (!loginOutcome.succeeded) {
                val message = loginOutcome.errorMessage ?: "教务登录失败"
                val failed = repository.fail(taskId, "LOGIN_FAILED", message)
                failed?.let { emit("error", it, it.message, code = "LOGIN_FAILED", channel = "api", diagnosed = true) }
                if (!keepLogin) clearAllSessionData(vault)
                SchoolTaskCoordinator.release(taskId)
                return@registerLoginCallback
            }
            apiExecutor.execute {
                runAutoGradeExport(
                    taskId = taskId,
                    academicYear = academicYear,
                    semester = semester,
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
                })
            } catch (_: Exception) {
                AppDiagnostics.record(context, taskId, "session", "authentication", "failed", "unexpected", "webview")
                SchoolTaskCoordinator.completeLogin(requestId, LoginOutcome(false, errorMessage = "无法打开教务登录页面"))
            }
        }
    }

    private fun launchWebViewActivity(
        taskId: String,
        academicYear: String,
        semester: String,
        keepLogin: Boolean,
        vaultEpoch: Long,
    ) {
        GradeExportCoordinator.expectLaunch(taskId)
        activity.runOnUiThread {
            try {
                activity.startActivity(Intent(context, GradeExportActivity::class.java).apply {
                    putExtra(GradeExportActivity.EXTRA_TASK_ID, taskId)
                    putExtra(GradeExportActivity.EXTRA_ACADEMIC_YEAR, academicYear)
                    putExtra(GradeExportActivity.EXTRA_SEMESTER, semester)
                    putExtra(GradeExportActivity.EXTRA_KEEP_LOGIN, keepLogin)
                    putExtra(GradeExportActivity.EXTRA_VAULT_EPOCH, vaultEpoch)
                })
            } catch (_: Exception) {
                val failed = repository.fail(taskId, "LAUNCH_FAILED", "无法打开教务浏览器页面")
                failed?.let { emit("error", it, it.message, code = "LAUNCH_FAILED", channel = "webview") }
                SchoolTaskCoordinator.release(taskId)
            }
        }
    }

    private fun finishGradeCancelled(taskId: String, keepLogin: Boolean, channel: String) {
        val updated = repository.cancel(taskId, "操作已取消")
        updated?.let { emit("cancelled", it, "操作已取消", channel = channel) }
        if (!keepLogin) clearAllSessionData(SchoolSessionVault.get(context))
        SchoolTaskCoordinator.release(taskId)
    }

    private fun clearAllSessionData(vault: SchoolSessionVault) {
        vault.clear()
        activity.runOnUiThread { SchoolSessionVault.clearWebViewSession() }
    }

    @PluginMethod
    fun cancel(call: PluginCall) {
        val taskId = call.getString("taskId", "") ?: ""
        val coordinatorCancelled = SchoolTaskCoordinator.cancel(taskId = taskId, type = SchoolTaskType.GRADE)
        val activityCancelled = GradeExportCoordinator.cancel(taskId)
        if (coordinatorCancelled || activityCancelled) {
            call.resolve()
            return
        }
        val task = repository.get(taskId)
        if (task?.outcome == "running") {
            val updated = repository.cancel(taskId, "操作已取消")
            updated?.let { emit("cancelled", it, "操作已取消") }
            SchoolTaskCoordinator.release(taskId)
            call.resolve()
        } else call.reject("查分页面已关闭或任务不存在")
    }

    @PluginMethod
    fun getActiveTask(call: PluginCall) {
        resolveTask(call, repository.getActive())
    }

    @PluginMethod
    fun getTask(call: PluginCall) {
        resolveTask(call, repository.get(call.getString("taskId", "") ?: ""))
    }

    @PluginMethod
    fun listTasks(call: PluginCall) {
        val tasks = repository.list(call.getInt("limit", 100) ?: 100).map(GradeTaskEntity::toJsObject)
        call.resolve(JSObject().apply { put("tasks", JSArray(tasks)) })
    }

    @PluginMethod
    fun saveArtifact(call: PluginCall) {
        val task = repository.getByArtifact(call.getString("artifactId", "") ?: "")
        if (task == null) { call.reject("ARTIFACT_UNAVAILABLE"); return }
        startSave(call, task)
    }

    @PluginMethod
    fun retrySave(call: PluginCall) {
        val task = repository.get(call.getString("taskId", "") ?: "")
        if (task == null) { call.reject("任务不存在"); return }
        startSave(call, task)
    }

    private fun startSave(call: PluginCall, task: GradeTaskEntity) {
        if (!repository.hasArtifact(task)) {
            AppDiagnostics.record(context, task.taskId, "grades", "save", "failed", "read_failed")
            repository.markUnavailable(task.taskId)
            call.reject("ARTIFACT_UNAVAILABLE")
            return
        }
        call.data.put("taskId", task.taskId)
        startActivityForResult(call, Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = GradeTaskRepository.XLSX_MIME
            putExtra(Intent.EXTRA_TITLE, task.displayName)
        }, "saveArtifactResult")
    }

    @ActivityCallback
    private fun saveArtifactResult(call: PluginCall?, result: ActivityResult) {
        if (call == null) return
        val taskId = call.getString("taskId", "") ?: ""
        val task = repository.get(taskId)
        val destination = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || destination == null) {
            task?.let { emit("save_cancelled", it, "已取消保存，导出文件仍可再次保存") }
            call.resolve(JSObject().apply { put("savedArtifact", JSONObject.NULL) })
            return
        }
        if (task == null || !repository.hasArtifact(task)) {
            AppDiagnostics.record(context, taskId, "grades", "save", "failed", "read_failed")
            call.reject("ARTIFACT_UNAVAILABLE")
            return
        }
        workbookExecutor.execute {
            val started = System.nanoTime()
            try {
                val copied = context.contentResolver.openOutputStream(destination, "w")?.use { output ->
                    repository.copyDecryptedArtifactTo(task, output)
                } ?: throw IOException("系统未提供可写输出流")
                if (!copied) {
                    AppDiagnostics.record(context, taskId, "grades", "save", "failed", "read_failed", durationMs = diagnosticDuration(started))
                    repository.markUnavailable(taskId)
                    activity.runOnUiThread { call.reject("ARTIFACT_UNAVAILABLE") }
                    return@execute
                }
                try {
                    context.contentResolver.takePersistableUriPermission(destination, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
                } catch (_: SecurityException) { }
                val saved = repository.markSaved(taskId, destination.toString()) ?: task
                emit("artifact_saved", saved, "成绩文件已保存", durationMs = diagnosticDuration(started))
                activity.runOnUiThread {
                    call.resolve(JSObject().apply { put("savedArtifact", saved.toJsObject().getJSONObject("savedArtifact")) })
                }
            } catch (_: IOException) {
                AppDiagnostics.record(context, taskId, "grades", "save", "failed", "write_failed", durationMs = diagnosticDuration(started))
                activity.runOnUiThread { call.reject("保存文件失败，请检查目标位置后重试") }
            }
        }
    }

    @PluginMethod
    fun shareArtifact(call: PluginCall) {
        val task = repository.getByArtifact(call.getString("artifactId", "") ?: "")
        if (task == null) { call.reject("ARTIFACT_UNAVAILABLE"); return }
        workbookExecutor.execute {
            val uri = try {
                readableUri(task)
            } catch (_: IOException) {
                null
            }
            activity.runOnUiThread {
                if (uri == null) {
                    AppDiagnostics.record(context, task.taskId, "grades", "share", "failed", "read_failed")
                    repository.markUnavailable(task.taskId)
                    call.reject("ARTIFACT_UNAVAILABLE")
                    return@runOnUiThread
                }
                try {
                    activity.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).apply {
                        type = GradeTaskRepository.XLSX_MIME
                        putExtra(Intent.EXTRA_STREAM, uri)
                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    }, "分享成绩文件"))
                    AppDiagnostics.record(context, task.taskId, "grades", "share", "started")
                    call.resolve()
                } catch (_: ActivityNotFoundException) {
                    AppDiagnostics.record(context, task.taskId, "grades", "share", "failed", "unexpected")
                    call.reject("未找到可接收 XLSX 的应用")
                }
            }
        }
    }

    @PluginMethod
    fun openSavedArtifact(call: PluginCall) {
        val task = repository.get(call.getString("taskId", "") ?: "")
        val uri = task?.savedUri?.let(Uri::parse)
        if (task == null || uri == null) { call.reject("ARTIFACT_UNAVAILABLE"); return }
        try {
            activity.startActivity(Intent.createChooser(Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, GradeTaskRepository.XLSX_MIME)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }, "打开成绩文件"))
            call.resolve()
        } catch (_: ActivityNotFoundException) { call.reject("未找到可打开 XLSX 的应用") }
    }

    @PluginMethod
    fun releaseArtifact(call: PluginCall) {
        repository.releaseArtifact(call.getString("artifactId", "") ?: "")
        call.resolve()
    }

    @PluginMethod
    fun readArtifactWorkbook(call: PluginCall) {
        val task = repository.getByArtifact(call.getString("artifactId", "") ?: "")
        if (task == null || !repository.hasArtifact(task)) {
            task?.let { repository.markUnavailable(it.taskId) }
            call.reject("ARTIFACT_UNAVAILABLE")
            return
        }
        workbookExecutor.execute {
            try {
                val rows = repository.withDecryptedArtifactFile(task, context.cacheDir) { tempFile ->
                    WorkbookValidator.readRows(tempFile)
                }
                val workbook = workbookObject(task.displayName ?: "成绩.xlsx", rows)
                activity.runOnUiThread { call.resolve(JSObject().apply { put("workbook", workbook) }) }
            } catch (error: IOException) {
                activity.runOnUiThread {
                    if (error.message == "ARTIFACT_UNAVAILABLE") {
                        repository.markUnavailable(task.taskId)
                        call.reject("ARTIFACT_UNAVAILABLE")
                    } else {
                        call.reject("无法读取成绩文件：${error.message ?: "文件格式无效"}")
                    }
                }
            }
        }
    }

    @PluginMethod
    fun pickGradeWorkbook(call: PluginCall) {
        startActivityForResult(call, Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = XLSX_MIME
            putExtra(Intent.EXTRA_MIME_TYPES, arrayOf(XLSX_MIME, "application/octet-stream"))
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }, "pickGradeWorkbookResult")
    }

    @ActivityCallback
    private fun pickGradeWorkbookResult(call: PluginCall?, result: ActivityResult) {
        if (call == null) return
        val uri = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || uri == null) {
            call.resolve(JSObject().apply { put("workbook", JSONObject.NULL) })
            return
        }
        workbookExecutor.execute {
            val temporary = File.createTempFile("gpa-import-", ".xlsx", context.cacheDir)
            try {
                copyPickedWorkbook(uri, temporary)
                val workbook = workbookObject(displayName(uri), WorkbookValidator.readRows(temporary))
                call.resolve(JSObject().apply { put("workbook", workbook) })
            } catch (error: IOException) {
                call.reject("无法读取成绩文件：${error.message ?: "文件格式无效"}")
            } finally {
                temporary.delete()
            }
        }
    }

    @PluginMethod
    fun clearLoginState(call: PluginCall) {
        SchoolSessionVault.get(context).clear()
        repository.clearShareDirectory()
        activity.runOnUiThread {
            SchoolSessionVault.clearWebViewSession(bridge.webView) {
                call.resolve()
            }
        }
    }

    private fun resolveTask(call: PluginCall, task: GradeTaskEntity?) {
        call.resolve(JSObject().apply { put("task", task?.toJsObject() ?: JSONObject.NULL) })
    }

    private fun workbookObject(fileName: String, rows: List<List<String>>): JSObject = JSObject().apply {
        put("fileName", fileName)
        put("rows", JSArray(rows.map { JSArray(it) }))
    }

    private fun copyPickedWorkbook(uri: Uri, destination: File) {
        val declaredLength = context.contentResolver.openAssetFileDescriptor(uri, "r")?.use { it.length } ?: -1L
        if (declaredLength > WorkbookValidator.MAX_ARCHIVE_BYTES) throw IOException("Excel 文件超过 20 MiB")
        val input = context.contentResolver.openInputStream(uri) ?: throw IOException("系统未提供可读文件流")
        input.use { source ->
            destination.outputStream().use { output ->
                val buffer = ByteArray(32 * 1024)
                var total = 0L
                while (true) {
                    val count = source.read(buffer)
                    if (count == -1) break
                    total += count
                    if (total > WorkbookValidator.MAX_ARCHIVE_BYTES) throw IOException("Excel 文件超过 20 MiB")
                    output.write(buffer, 0, count)
                }
            }
        }
    }

    private fun displayName(uri: Uri): String {
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) return cursor.getString(0)?.takeIf(String::isNotBlank) ?: "成绩.xlsx"
        }
        return uri.lastPathSegment?.substringAfterLast('/')?.takeIf(String::isNotBlank) ?: "成绩.xlsx"
    }

    private fun readableUri(task: GradeTaskEntity): Uri? {
        val shareFile = repository.prepareShareFile(task)
        if (shareFile != null) return FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", shareFile)
        return task.savedUri?.let(Uri::parse)
    }

    private fun emit(
        type: String,
        task: GradeTaskEntity,
        message: String,
        code: String? = null,
        channel: String? = null,
        step: Int? = null,
        totalSteps: Int? = null,
        durationMs: Long? = null,
        diagnosed: Boolean = false,
    ) {
        if (!diagnosed) AppDiagnostics.gradeEvent(context, task.taskId, type, code, channel, durationMs)
        GradeExportCoordinator.emit(JSObject().apply {
            put("type", type); put("seq", task.seq); put("taskId", task.taskId); put("stage", task.stage); put("message", message)
            if (code != null) put("code", code)
            if (channel != null) put("channel", channel)
            if (step != null) put("step", step)
            if (totalSteps != null) put("totalSteps", totalSteps)
            if (type == "artifact_ready") task.toJsObject().optJSONObject("artifact")?.let { put("artifact", it) }
            if (type == "artifact_saved") task.toJsObject().optJSONObject("savedArtifact")?.let { put("savedArtifact", it) }
        })
    }

    companion object {
        private const val XLSX_MIME = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        private val YEAR = Pattern.compile("20\\d{2}")
    }
}
