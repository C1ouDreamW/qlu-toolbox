package io.github.c1oudreamw.lumatile

import android.app.Activity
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
import java.io.ByteArrayInputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.time.Instant
import java.util.UUID
import java.util.concurrent.Executors
import org.apache.poi.hssf.usermodel.HSSFWorkbook
import org.apache.poi.ss.usermodel.DataFormatter
import org.json.JSONObject

@CapacitorPlugin(name = "Schedule")
class SchedulePlugin : Plugin() {
    private val executor = Executors.newSingleThreadExecutor()
    private val apiExecutor = Executors.newCachedThreadPool()
    private lateinit var dao: ScheduleDao
    private lateinit var codec: ScheduleStorageCodec
    @Volatile private var pendingSchoolTaskId: String? = null
    @Volatile private var pendingSchoolKeepLogin = true

    override fun load() {
        dao = ScheduleDatabase.get(context).schedules()
        codec = ScheduleStorageCodec(LocalCrypto.default(context))
    }

    @PluginMethod
    fun list(call: PluginCall) = background(call) {
        val rows = dao.list().map { entity ->
            val plaintext = try {
                val decoded = codec.decode(entity.payload)
                if (decoded.needsMigration) {
                    runCatching { dao.put(entity.copy(payload = codec.encode(decoded.plaintext))) }
                }
                decoded.plaintext
            } catch (_: Exception) {
                ""
            }
            entity.toJson(plaintext)
        }
        JSObject().apply { put("schedules", JSArray(rows)) }
    }

    @PluginMethod
    fun save(call: PluginCall) = background(call) {
        val id = call.getString("id", "")!!.trim()
        val name = call.getString("name", "")!!.trim()
        val payload = call.getString("payload", "")!!
        val makeActive = call.getBoolean("makeActive", false) == true
        if (id.isEmpty() || name.isEmpty()) throw IOException("课表名称不能为空")
        validatePayload(payload)
        val previous = dao.get(id)
        val entity = ScheduleEntity(
            scheduleId = id,
            name = name.take(120),
            payload = codec.encode(payload),
            updatedAt = Instant.now().toString(),
            isActive = previous?.isActive == true,
        )
        dao.save(entity, makeActive)
        ScheduleWidgetProvider.requestUpdate(context)
        dao.get(id)?.toJson(payload) ?: throw IOException("课表保存失败")
    }

    @PluginMethod
    fun activate(call: PluginCall) = background(call) {
        val id = call.getString("id", "")!!.trim()
        if (dao.get(id) == null) throw IOException("课表不存在")
        dao.activate(id)
        ScheduleWidgetProvider.requestUpdate(context)
        JSObject().apply { put("ok", true) }
    }

    @PluginMethod
    fun delete(call: PluginCall) = background(call) {
        val id = call.getString("id", "")!!.trim()
        val wasActive = dao.get(id)?.isActive == true
        dao.delete(id)
        if (wasActive) dao.list().firstOrNull()?.let { dao.activate(it.scheduleId) }
        ScheduleWidgetProvider.requestUpdate(context)
        JSObject().apply { put("ok", true) }
    }

    @PluginMethod
    fun syncRemoteCalendar(call: PluginCall) = background(call) {
        val directory = context.filesDir ?: throw IOException("无法访问本地校历目录")
        val file = File(directory, ScheduleWidgetData.REMOTE_CALENDAR_FILE)
        val payload = call.data.opt("calendar")
        when {
            payload === JSONObject.NULL -> Files.deleteIfExists(file.toPath())
            payload is String -> {
                if (payload.length > ScheduleWidgetData.MAX_REMOTE_CALENDAR_BYTES) throw IOException("官方校历超过 256 KiB")
                val bytes = payload.toByteArray(Charsets.UTF_8)
                if (bytes.size > ScheduleWidgetData.MAX_REMOTE_CALENDAR_BYTES) throw IOException("官方校历超过 256 KiB")
                if (ScheduleWidgetData.parseRemoteCalendar(payload) == null) throw IOException("官方校历格式无效")
                val temporary = File.createTempFile(".remote-academic-calendar-", ".tmp", directory)
                try {
                    FileOutputStream(temporary).use { output ->
                        output.write(bytes)
                        output.flush()
                        output.fd.sync()
                    }
                    Files.move(temporary.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
                } finally {
                    temporary.delete()
                }
            }
            else -> throw IOException("官方校历格式无效")
        }
        ScheduleWidgetProvider.requestUpdate(context)
        JSObject()
    }

    @PluginMethod
    fun pickImport(call: PluginCall) {
        startActivityForResult(call, Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
            putExtra(Intent.EXTRA_MIME_TYPES, arrayOf(
                "application/vnd.ms-excel",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                "application/json",
                "text/json",
            ))
        }, "pickImportResult")
    }

    @PluginMethod
    fun importFromSchool(call: PluginCall) {
        val academicYear = call.getString("academicYear")
        val semester = call.getString("semester")
        val keepLogin = call.getBoolean("keepLoginState", true) == true
        val rawChannel = call.getString("channel", "auto") ?: "auto"
        val channel = if (rawChannel == "webview") "webview" else "auto"
        val taskId = UUID.randomUUID().toString()
        val acquired = SchoolTaskCoordinator.tryAcquire(SchoolTaskType.SCHEDULE, taskId)
        if (acquired == null) {
            call.reject("已有教务任务正在进行，请先完成或取消当前任务")
            return
        }
        val vault = SchoolSessionVault.get(context)
        val vaultEpoch = vault.currentEpoch()
        if (channel == "webview") {
            launchScheduleWebView(call, taskId, keepLogin, vaultEpoch, "正在打开教务浏览器…")
            return
        }
        apiExecutor.execute {
            runAutoScheduleImport(
                call = call,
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

    @PluginMethod
    fun cancelSchoolImport(call: PluginCall) {
        SchoolTaskCoordinator.cancel(type = SchoolTaskType.SCHEDULE)
        call.resolve()
    }

    private fun runAutoScheduleImport(
        call: PluginCall,
        taskId: String,
        academicYear: String?,
        semester: String?,
        keepLogin: Boolean,
        vault: SchoolSessionVault,
        vaultEpoch: Long,
        cancelHandle: CancelHandle,
        initialJar: CookieJar?,
        loginAttempted: Boolean,
        webviewFallbackAttempted: Boolean,
    ) {
        if (cancelHandle.isCancelled()) {
            finishScheduleCancelled(call, taskId, keepLogin, vault)
            return
        }
        val jar = initialJar ?: vault.load()
        if (!loginAttempted && !jar.hasUsableCookies()) {
            promptScheduleLogin(call, taskId, academicYear, semester, keepLogin, vault, vaultEpoch, cancelHandle, webviewFallbackAttempted)
            return
        }
        val client = SchoolApiClient(
            vault = vault,
            vaultEpoch = vaultEpoch,
            initialJar = jar,
            keepLogin = keepLogin,
            cancelHandle = cancelHandle,
            diagnostic = AppDiagnostics.schoolApi(context, taskId, "schedule"),
        )
        val outcome = client.fetchSchedule(academicYear, semester) { progress ->
            emitImportEvent(taskId, "api", progress.stage, progress.message, progress.step, progress.totalSteps)
        }
        when (outcome) {
            is ApiOutcome.Success -> {
                try {
                    val sourceJson = JSObject(JsonCodec.stringify(outcome.data)).put("diagnosticTraceId", taskId)
                    AppDiagnostics.record(context, taskId, "schedule", "collect", "succeeded", channel = "api")
                    activity.runOnUiThread { call.resolve(JSObject().apply { put("source", sourceJson) }) }
                } catch (_: Exception) {
                    AppDiagnostics.record(context, taskId, "schedule", "collect", "failed", "invalid_response", "api")
                    activity.runOnUiThread { call.reject("无法解析教务接口返回的课表数据") }
                } finally {
                    if (!keepLogin) clearAllSessionData(vault)
                    SchoolTaskCoordinator.release(taskId)
                }
            }
            is ApiOutcome.NeedsLogin -> {
                if (!loginAttempted) {
                    promptScheduleLogin(call, taskId, academicYear, semester, keepLogin, vault, vaultEpoch, cancelHandle, webviewFallbackAttempted)
                } else if (!webviewFallbackAttempted) {
                    launchScheduleWebView(call, taskId, keepLogin, vaultEpoch, "快速接口登录态仍不可用，正在切换浏览器通道…")
                } else {
                    if (!keepLogin) clearAllSessionData(vault)
                    SchoolTaskCoordinator.release(taskId)
                    activity.runOnUiThread { call.reject(outcome.reason) }
                }
            }
            is ApiOutcome.FallbackToWebView -> {
                if (!webviewFallbackAttempted) {
                    launchScheduleWebView(call, taskId, keepLogin, vaultEpoch, outcome.reason)
                } else {
                    if (!keepLogin) clearAllSessionData(vault)
                    SchoolTaskCoordinator.release(taskId)
                    activity.runOnUiThread { call.reject(outcome.reason) }
                }
            }
            is ApiOutcome.Cancelled -> finishScheduleCancelled(call, taskId, keepLogin, vault)
            is ApiOutcome.Failed -> {
                if (!keepLogin) clearAllSessionData(vault)
                SchoolTaskCoordinator.release(taskId)
                activity.runOnUiThread { call.reject(outcome.message) }
            }
        }
    }

    private fun promptScheduleLogin(
        call: PluginCall,
        taskId: String,
        academicYear: String?,
        semester: String?,
        keepLogin: Boolean,
        vault: SchoolSessionVault,
        vaultEpoch: Long,
        cancelHandle: CancelHandle,
        webviewFallbackAttempted: Boolean,
    ) {
        emitImportEvent(taskId, "api", "waiting_login", "请在教务窗口完成登录，成功后将自动继续快速接口…", 1, 3)
        val requestId = UUID.randomUUID().toString()
        SchoolTaskCoordinator.registerLoginCallback(requestId) { loginOutcome ->
            if (cancelHandle.isCancelled() || (!loginOutcome.succeeded && loginOutcome.errorMessage == null)) {
                finishScheduleCancelled(call, taskId, keepLogin, vault)
                return@registerLoginCallback
            }
            if (!loginOutcome.succeeded) {
                if (!keepLogin) clearAllSessionData(vault)
                SchoolTaskCoordinator.release(taskId)
                activity.runOnUiThread { call.reject(loginOutcome.errorMessage ?: "教务登录失败") }
                return@registerLoginCallback
            }
            apiExecutor.execute {
                runAutoScheduleImport(
                    call = call,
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
                    putExtra(SchoolLoginActivity.EXTRA_TITLE, "学校教务系统 · 课表登录")
                })
            } catch (_: Exception) {
                AppDiagnostics.record(context, taskId, "session", "authentication", "failed", "unexpected", "webview")
                SchoolTaskCoordinator.completeLogin(requestId, LoginOutcome(false, errorMessage = "无法打开教务登录页面"))
            }
        }
    }

    private fun launchScheduleWebView(
        call: PluginCall,
        taskId: String,
        keepLogin: Boolean,
        vaultEpoch: Long,
        message: String,
    ) {
        pendingSchoolTaskId = taskId
        pendingSchoolKeepLogin = keepLogin
        AppDiagnostics.record(context, taskId, "schedule", "navigate", "started", channel = "webview")
        emitImportEvent(taskId, "webview", "browser", message, 0, 0)
        activity.runOnUiThread {
            try {
                startActivityForResult(
                    call,
                    Intent(context, ScheduleImportActivity::class.java).apply {
                        putExtra(ScheduleImportActivity.EXTRA_TASK_ID, taskId)
                        putExtra(ScheduleImportActivity.EXTRA_KEEP_LOGIN, keepLogin)
                        putExtra(ScheduleImportActivity.EXTRA_VAULT_EPOCH, vaultEpoch)
                    },
                    "schoolImportResult",
                )
            } catch (error: Exception) {
                AppDiagnostics.record(context, taskId, "schedule", "navigate", "failed", "unexpected", "webview")
                pendingSchoolTaskId = null
                if (!keepLogin) clearAllSessionData(SchoolSessionVault.get(context))
                SchoolTaskCoordinator.release(taskId)
                call.reject("无法打开教务页面", error)
            }
        }
    }

    private fun finishScheduleCancelled(call: PluginCall, taskId: String, keepLogin: Boolean, vault: SchoolSessionVault) {
        AppDiagnostics.record(context, taskId, "schedule", "collect", "cancelled")
        if (!keepLogin) clearAllSessionData(vault)
        SchoolTaskCoordinator.release(taskId)
        activity.runOnUiThread { call.resolve(JSObject().apply { put("source", JSONObject.NULL) }) }
    }

    private fun clearAllSessionData(vault: SchoolSessionVault) {
        vault.clear()
        activity.runOnUiThread { SchoolSessionVault.clearWebViewSession() }
    }

    private fun emitImportEvent(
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
        activity.runOnUiThread { notifyListeners("scheduleImportEvent", event, true) }
    }

    @ActivityCallback
    private fun schoolImportResult(call: PluginCall?, result: ActivityResult) {
        val taskId = pendingSchoolTaskId
        val keepLogin = pendingSchoolKeepLogin
        pendingSchoolTaskId = null
        if (!keepLogin) clearAllSessionData(SchoolSessionVault.get(context))
        taskId?.let(SchoolTaskCoordinator::release)
        if (call == null) {
            if (result.resultCode == Activity.RESULT_OK && taskId != null) {
                AppDiagnostics.record(context, taskId, "schedule", "collect", "interrupted", channel = "webview")
            }
            return
        }
        val path = result.data?.getStringExtra(ScheduleImportActivity.EXTRA_FILE_PATH)
        if (result.resultCode != Activity.RESULT_OK || path.isNullOrBlank()) {
            if (result.resultCode == Activity.RESULT_OK && taskId != null) {
                AppDiagnostics.record(context, taskId, "schedule", "collect", "failed", "invalid_response", "webview")
            }
            call.resolve(JSObject().apply { put("source", JSONObject.NULL) })
            return
        }
        val file = File(path)
        if (file.canonicalFile.parentFile != context.cacheDir.canonicalFile || !file.name.startsWith("school-schedule-")) {
            taskId?.let { AppDiagnostics.record(context, it, "schedule", "collect", "failed", "permission_denied", "webview") }
            call.reject("课表数据路径无效")
            return
        }
        executor.execute {
            var failure = "invalid_data"
            try {
                val source = if (result.data?.getStringExtra(ScheduleImportActivity.EXTRA_SOURCE_KIND) == ScheduleImportActivity.SOURCE_QLU_DOM) {
                    if (file.length() <= 0 || file.length() > MAX_BACKUP_BYTES) throw IOException("网页课表数据为空或超过安全限制")
                    failure = "read_failed"
                    val text = file.readText(Charsets.UTF_8)
                    failure = "parse_failed"
                    val dom = JSONObject(text)
                    failure = "invalid_data"
                    val records = dom.optJSONArray("records") ?: throw IOException("网页课表缺少课程记录")
                    if (records.length() < 1 || records.length() > MAX_ROWS || dom.optInt("candidateCount") != records.length()) {
                        if (records.length() == 0) failure = "empty_result"
                        throw IOException("网页课表课程记录数量无效")
                    }
                    JSObject().apply {
                        put("kind", ScheduleImportActivity.SOURCE_QLU_DOM)
                        put("fileName", "教务网页课表")
                        put("dom", dom)
                    }
                } else {
                    failure = "read_failed"
                    val bytes = file.readBytes()
                    failure = "parse_failed"
                    val rows = when {
                        bytes.startsWith(XLS_MAGIC) -> readXlsRows(bytes)
                        bytes.startsWith(XLSX_MAGIC) -> WorkbookValidator.readRows(file)
                        else -> throw IOException("教务系统返回的不是受支持的 Excel 文件")
                    }
                    JSObject().apply {
                        put("kind", "workbook")
                        put("fileName", result.data?.getStringExtra(ScheduleImportActivity.EXTRA_FILE_NAME) ?: "教务课表.xls")
                        put("rows", JSArray(rows.map(::JSArray)))
                    }
                }
                if (taskId != null) {
                    source.put("diagnosticTraceId", taskId)
                    AppDiagnostics.record(context, taskId, "schedule", "collect", "succeeded", channel = "webview")
                }
                activity.runOnUiThread { call.resolve(JSObject().apply { put("source", source) }) }
            } catch (error: Exception) {
                taskId?.let { AppDiagnostics.record(context, it, "schedule", "collect", "failed", failure, "webview") }
                activity.runOnUiThread { call.reject(error.message ?: "无法读取教务课表") }
            } finally { file.delete() }
        }
    }

    @ActivityCallback
    private fun pickImportResult(call: PluginCall?, result: ActivityResult) {
        if (call == null) return
        val uri = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || uri == null) {
            call.resolve(JSObject().apply { put("source", JSONObject.NULL) })
            return
        }
        executor.execute {
            try {
                val name = displayName(uri)
                val bytes = readLimited(uri)
                val source = when {
                    bytes.firstNonWhitespace() == '{'.code.toByte() -> JSObject().apply {
                        put("kind", "backup")
                        put("fileName", name)
                        put("payload", bytes.toString(Charsets.UTF_8))
                    }
                    bytes.startsWith(XLS_MAGIC) -> JSObject().apply {
                        put("kind", "workbook")
                        put("fileName", name)
                        put("rows", JSArray(readXlsRows(bytes).map(::JSArray)))
                    }
                    bytes.startsWith(XLSX_MAGIC) -> JSObject().apply {
                        val file = File.createTempFile("schedule-", ".xlsx", context.cacheDir)
                        try {
                            file.writeBytes(bytes)
                            put("kind", "workbook")
                            put("fileName", name)
                            put("rows", JSArray(WorkbookValidator.readRows(file).map(::JSArray)))
                        } finally { file.delete() }
                    }
                    else -> throw IOException("请选择教务导出的 XLS、XLSX 或课表备份文件")
                }
                activity.runOnUiThread { call.resolve(JSObject().apply { put("source", source) }) }
            } catch (error: Exception) {
                activity.runOnUiThread { call.reject(error.message ?: "无法读取课表文件") }
            }
        }
    }

    @PluginMethod
    fun share(call: PluginCall) {
        val payload = call.getString("payload", "")!!
        validatePayload(payload)
        val requested = call.getString("fileName", "课表.lumatile-schedule.json")!!
        val safeName = requested.replace(Regex("[^\\p{L}\\p{N}._-]"), "_").take(120)
            .ifEmpty { "课表.lumatile-schedule.json" }
        val directory = File(context.cacheDir, "schedule-shares").apply { mkdirs() }
        directory.listFiles()?.forEach { if (it.name != safeName) it.delete() }
        val file = File(directory, safeName).apply { writeText(payload, Charsets.UTF_8) }
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
        activity.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).apply {
            type = "application/json"
            putExtra(Intent.EXTRA_STREAM, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }, "分享课表"))
        call.resolve()
    }

    private fun background(call: PluginCall, block: () -> JSObject) {
        executor.execute {
            try {
                val result = block()
                activity.runOnUiThread { call.resolve(result) }
            } catch (error: Exception) {
                activity.runOnUiThread { call.reject(error.message ?: "课表操作失败") }
            }
        }
    }

    private fun validatePayload(payload: String) {
        if (payload.toByteArray().size > MAX_BACKUP_BYTES) throw IOException("课表数据超过 2 MiB")
        val json = try { JSONObject(payload) } catch (_: Exception) { throw IOException("课表数据格式无效") }
        if (json.optInt("schemaVersion") != 1 || !json.has("courses")) throw IOException("课表数据版本不受支持")
    }

    private fun readLimited(uri: Uri): ByteArray = context.contentResolver.openInputStream(uri)?.use { input ->
        val output = java.io.ByteArrayOutputStream()
        val buffer = ByteArray(16 * 1024)
        var total = 0
        while (true) {
            val count = input.read(buffer)
            if (count == -1) break
            total += count
            if (total > MAX_WORKBOOK_BYTES) throw IOException("课表文件超过 20 MiB")
            output.write(buffer, 0, count)
        }
        output.toByteArray()
    } ?: throw IOException("系统无法读取所选文件")

    private fun readXlsRows(bytes: ByteArray): List<List<String>> {
        HSSFWorkbook(ByteArrayInputStream(bytes)).use { workbook ->
            if (workbook.numberOfSheets == 0) throw IOException("工作簿没有工作表")
            val sheet = workbook.getSheetAt(0)
            if (sheet.lastRowNum > MAX_ROWS) throw IOException("课表行数超过安全限制")
            val formatter = DataFormatter()
            var characters = 0
            return (sheet.firstRowNum..sheet.lastRowNum).mapNotNull { rowNumber ->
                val row = sheet.getRow(rowNumber) ?: return@mapNotNull null
                val last = row.lastCellNum.toInt().coerceAtLeast(0)
                if (last > MAX_COLUMNS) throw IOException("课表列数超过安全限制")
                val values = (0 until last).map { formatter.formatCellValue(row.getCell(it)).trim() }
                characters += values.sumOf(String::length)
                if (characters > MAX_TEXT_CHARS) throw IOException("课表文本超过安全限制")
                values.takeIf { cells -> cells.any(String::isNotEmpty) }
            }
        }
    }

    private fun displayName(uri: Uri): String {
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) return cursor.getString(0) ?: "课表"
        }
        return uri.lastPathSegment ?: "课表"
    }

    private fun ScheduleEntity.toJson(plaintextPayload: String) = JSObject().apply {
        put("id", scheduleId)
        put("name", name)
        put("payload", plaintextPayload)
        put("updatedAt", updatedAt)
        put("isActive", isActive)
    }

    private fun ByteArray.startsWith(prefix: ByteArray) = size >= prefix.size && prefix.indices.all { this[it] == prefix[it] }
    private fun ByteArray.firstNonWhitespace() = firstOrNull { !it.toInt().toChar().isWhitespace() }

    companion object {
        private const val MAX_WORKBOOK_BYTES = 20 * 1024 * 1024
        private const val MAX_BACKUP_BYTES = 2 * 1024 * 1024
        private const val MAX_ROWS = 20_000
        private const val MAX_COLUMNS = 256
        private const val MAX_TEXT_CHARS = 8 * 1024 * 1024
        private val XLS_MAGIC = byteArrayOf(0xD0.toByte(), 0xCF.toByte(), 0x11, 0xE0.toByte())
        private val XLSX_MAGIC = byteArrayOf('P'.code.toByte(), 'K'.code.toByte(), 3, 4)
    }
}
