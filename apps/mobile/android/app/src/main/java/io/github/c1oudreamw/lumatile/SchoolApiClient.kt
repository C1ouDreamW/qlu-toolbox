package io.github.c1oudreamw.lumatile

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.time.Instant
import java.time.LocalDate
import java.util.Locale

internal data class ApiOrigins(
    val academic: String = "https://${SchoolSessionVault.ACADEMIC_DOMAIN}",
    val sso: String = "https://${SchoolSessionVault.SSO_DOMAIN}",
    val allowHttpLoopback: Boolean = false,
) {
    fun isAllowedUrl(uri: URI): Boolean {
        if (!allowHttpLoopback) {
            return GradeExportSecurity.isAllowedUrl(uri.toString())
        }
        if (uri.rawUserInfo != null) return false
        val scheme = uri.scheme?.lowercase(Locale.ROOT) ?: return false
        if (scheme != "http" && scheme != "https") return false
        val host = uri.host?.lowercase(Locale.ROOT) ?: return false
        if (host != "127.0.0.1" && host != "localhost") return false
        val origin = originOf(uri)
        return origin == academic || origin == sso
    }

    fun isSsoUrl(uri: URI): Boolean = originOf(uri) == sso

    fun isAcademicUrl(uri: URI): Boolean = originOf(uri) == academic

    fun testDomainOverride(uri: URI): String? {
        if (!allowHttpLoopback) return null
        return when (originOf(uri)) {
            academic -> SchoolSessionVault.ACADEMIC_DOMAIN
            sso -> SchoolSessionVault.SSO_DOMAIN
            else -> null
        }
    }

    private fun originOf(uri: URI): String {
        val scheme = uri.scheme?.lowercase(Locale.ROOT).orEmpty()
        val host = uri.host?.lowercase(Locale.ROOT).orEmpty()
        val port = uri.port
        return if (port >= 0) "$scheme://$host:$port" else "$scheme://$host"
    }
}

internal data class ProgressUpdate(
    val stage: String,
    val message: String,
    val step: Int,
    val totalSteps: Int,
)

internal sealed class ApiOutcome<out T> {
    data class Success<T>(val data: T) : ApiOutcome<T>()
    data class NeedsLogin(val reason: String) : ApiOutcome<Nothing>()
    data class FallbackToWebView(val reason: String) : ApiOutcome<Nothing>()
    data object Cancelled : ApiOutcome<Nothing>()
    data class Failed(val message: String, val code: String = "API_FAILED") : ApiOutcome<Nothing>()
}

internal data class GradeExportFile(
    val tempFile: File,
    val displayName: String,
    val sha256: String,
)

/**
 * Android 原生教务纯 HTTP 接口客户端，复用桌面端 `school_api.rs` 已验证协议与避坑细节：
 * - 零新增第三方网络库，基于 `HttpsURLConnection` / `HttpURLConnection`
 * - `instanceFollowRedirects = false`，每跳强制校验白名单域名
 * - `HTTP 901` / 跳 SSO 或登录路径 / 200 登录 HTML 识别为会话失效，单次 SSO 静默续签
 * - `HTTP 904` 或协议异常回退受限浏览器通道
 * - 剥离 UTF-8 BOM、表单空格编码为 `+`
 * - 学业进度 v2 快照经白名单裁剪去除原始 HTML 与个人身份字段，课表 `xsxx` 仅保留学年/学期元信息
 */
internal class SchoolApiClient(
    private val origins: ApiOrigins = ApiOrigins(),
    private val vault: SchoolSessionVault? = null,
    private val vaultEpoch: Long = 0L,
    initialJar: CookieJar? = null,
    private val keepLogin: Boolean = true,
    private val cancelHandle: CancelHandle = CancelHandle(),
    private val nowProvider: () -> Long = { Instant.now().epochSecond },
    private val millisProvider: () -> Long = { System.currentTimeMillis() },
    private val diagnostic: SchoolDiagnostic = { _, _, _, _, _ -> },
) {
    private val jar: CookieJar = initialJar?.copy() ?: vault?.load(nowProvider()) ?: CookieJar()
    private var renewAttempted = false

    fun currentJar(): CookieJar = jar.copy()

    fun fetchSchedule(
        academicYear: String? = null,
        semester: String? = null,
        onProgress: (ProgressUpdate) -> Unit = {},
    ): ApiOutcome<Map<String, Any?>> = execute {
        val totalSteps = 3
        onProgress(ProgressUpdate("environment", "正在检查本地教务会话…", 1, totalSteps))
        var (xnm, xqm) = resolveScheduleTermCodes(academicYear, semester)
        if (xnm == null || xqm == null) {
            val probeUrl = url(SCHEDULE_PROBE_PATH)
            try {
                val resp = requestWithRenew("POST", probeUrl, "", true, MAX_JSON_BYTES, onProgress, 1, totalSteps)
                val probe = JsonCodec.parseObject(resp.body)
                val probeXnm = JsonCodec.asTrimmedString(probe["xnm"])
                val probeXqm = JsonCodec.asTrimmedString(probe["xqm"])
                if (xnm == null && probeXnm.length == 4 && probeXnm.all { it.isDigit() }) xnm = probeXnm
                if (xqm == null && (probeXqm == "3" || probeXqm == "12")) xqm = probeXqm
            } catch (error: RequestError.Cancelled) {
                throw error
            } catch (error: RequestError.DisallowedRedirect) {
                throw error
            } catch (error: RequestError.SessionExpired) {
                throw error
            } catch (error: RequestError.RateLimited) {
                throw error
            } catch (_: Exception) {
                // 探针失败时回退按当前日期推算学年学期。
            }
        }
        val today = LocalDate.now()
        val resolvedXnm = xnm ?: if (today.monthValue >= 8) today.year.toString() else (today.year - 1).toString()
        val resolvedXqm = xqm ?: if (today.monthValue >= 8) "3" else "12"
        val termNum = if (resolvedXqm == "12") 2 else 1
        val nextYear = (resolvedXnm.toIntOrNull() ?: today.year) + 1
        val yearLabel = "$resolvedXnm-$nextYear"

        onProgress(ProgressUpdate("query", "正在拉取 $yearLabel 学年第 $termNum 学期课表…", 2, totalSteps))
        val form = encodeForm(
            listOf(
                "xnm" to resolvedXnm,
                "xqm" to resolvedXqm,
                "kzlx" to "ck",
                "xsdm" to "",
                "kclbdm" to "",
                "kclxdm" to "",
            ),
        )
        val resp = requestWithRenew("POST", url(SCHEDULE_API_PATH), form, true, MAX_JSON_BYTES, onProgress, 2, totalSteps)

        onProgress(ProgressUpdate("validate", "正在校验课表数据…", 3, totalSteps))
        val raw = try {
            JsonCodec.parseObject(resp.body)
        } catch (_: IOException) {
            throw RequestError.Protocol("课表接口返回非 JSON 数据", "parse_failed")
        }
        val kbList = JsonCodec.asList(raw["kbList"])
            ?: throw RequestError.Protocol("课表接口响应缺少 kbList")
        val sjkList = JsonCodec.asList(raw["sjkList"]) ?: emptyList()
        if (kbList.isEmpty() && sjkList.isEmpty()) {
            return@execute ApiOutcome.Failed("所选学期暂无课程安排", "EMPTY_SCHEDULE")
        }

        // 仅保留学年与学期元数据，绝不向前端/本地透传 xsxx 中的学号、姓名等个人信息。
        val xsxxClean = LinkedHashMap<String, Any?>()
        JsonCodec.asMap(raw["xsxx"])?.let { xsxx ->
            for (key in listOf("XNM", "XQM", "XNMC", "XQMMC")) {
                if (xsxx.containsKey(key)) xsxxClean[key] = xsxx[key]
            }
        }
        val apiPayload = linkedMapOf<String, Any?>(
            "academicYear" to yearLabel,
            "semester" to termNum.toString(),
            "xsxx" to xsxxClean,
            "zs" to raw["zs"],
            "kbList" to kbList,
            "sjkList" to sjkList,
        )
        ApiOutcome.Success(
            linkedMapOf<String, Any?>(
                "kind" to "qlu-api",
                "fileName" to "教务接口课表_${yearLabel}_第${termNum}学期",
                "api" to apiPayload,
            ),
        )
    }

    fun fetchGradeExport(
        academicYear: String,
        semester: String,
        tempDir: File,
        onProgress: (ProgressUpdate) -> Unit = {},
    ): ApiOutcome<GradeExportFile> = execute {
        val totalSteps = 3
        val xnm = academicYear.trim().substringBefore('-').take(4)
        if (xnm.length != 4 || !xnm.all { it.isDigit() }) {
            return@execute ApiOutcome.Failed("学年参数无效", "INVALID_ARGS")
        }
        val termNum = if (semester == "3" || semester == "1") 1 else 2
        val attempts = listOf(semester, if (termNum == 1) "1" else "2")
        val targetUrl = url(GRADE_EXPORT_PATH)

        for ((idx, xqm) in attempts.withIndex()) {
            onProgress(
                ProgressUpdate(
                    "querying",
                    if (idx == 0) "正在直接导出 $xnm-${xnm.toInt() + 1} 第 $termNum 学期分项成绩…" else "正在使用兼容学期代码重试导出…",
                    1,
                    totalSteps,
                ),
            )
            val fields = ArrayList<Pair<String, String>>()
            fields.add("gnmkdmKey" to "N305005")
            fields.add("xnm" to xnm)
            fields.add("xqm" to xqm)
            fields.add("dcclbh" to "JW_N305005_GLY")
            for (col in EXPORT_COLUMNS) {
                fields.add("exportModel.selectCol" to col)
            }
            fields.add("exportModel.exportWjgs" to "xls")
            fields.add("fileName" to "成绩单")
            val form = encodeForm(fields)

            val resp = requestWithRenew("POST", targetUrl, form, true, MAX_WORKBOOK_BYTES, onProgress, 2, totalSteps)
            onProgress(ProgressUpdate("validating", "正在校验导出的 Excel 文件…", 2, totalSteps))
            if (!startsWith(resp.body, XLSX_MAGIC)) {
                throw RequestError.Protocol("导出接口未返回受支持的 XLSX 文件")
            }
            if (!tempDir.exists() && !tempDir.mkdirs()) {
                throw RequestError.Transport("无法创建临时缓存目录", "write_failed")
            }
            val tempFile = try {
                File.createTempFile("grade-api-", ".xlsx", tempDir)
            } catch (_: IOException) {
                return@execute ApiOutcome.Failed("保存临时成绩文件失败", "SAVE_FAILED")
            }
            var keepTemp = false
            try {
                try {
                    tempFile.writeBytes(resp.body)
                } catch (_: IOException) {
                    return@execute ApiOutcome.Failed("保存临时成绩文件失败", "SAVE_FAILED")
                }
                val started = System.nanoTime()
                val validation = try {
                    WorkbookValidator.validate(tempFile)
                } catch (error: IOException) {
                    diagnostic("parse", "failed", "parse_failed", null, diagnosticDuration(started))
                    throw RequestError.Protocol(error.message ?: "Excel 文件校验失败", "parse_failed")
                }
                val desiredSemester = termNum.toString()
                if (desiredSemester !in validation.semesters) {
                    diagnostic("parse", if (idx == 0) "retry" else "failed", "invalid_data", null, diagnosticDuration(started))
                    if (idx == 0) continue
                    throw RequestError.Protocol("导出的成绩文件学期与所选学期不一致", "invalid_data")
                }
                diagnostic("parse", "succeeded", null, null, diagnosticDuration(started))
                val displayName = "齐鲁工业大学分项成绩_$xnm-${xnm.toInt() + 1}_第${desiredSemester}学期.xlsx"
                keepTemp = true
                onProgress(ProgressUpdate("artifact_ready", "成绩文件已导出，正在准备保存…", 3, totalSteps))
                return@execute ApiOutcome.Success(GradeExportFile(tempFile, displayName, validation.sha256))
            } finally {
                if (!keepTemp) tempFile.delete()
            }
        }
        throw RequestError.Protocol("未能完成分项成绩导出")
    }

    fun fetchCreditReport(
        onProgress: (ProgressUpdate) -> Unit = {},
    ): ApiOutcome<Map<String, Any?>> = execute {
        val totalSteps = 4
        val warnings = ArrayList<String>()

        // ① 拉取学业情况查询主页 HTML
        onProgress(ProgressUpdate("index", "正在获取学业情况查询页面…", 1, totalSteps))
        val indexResp = requestWithRenew(
            "GET",
            url(ACADEMIC_PROGRESS_INDEX_PATH),
            null,
            false,
            MAX_JSON_BYTES,
            onProgress,
            1,
            totalSteps,
        )

        // ② 内存解析培养方案树（原始 HTML 与隐藏学号仅停留内存，绝不落盘或透传）
        onProgress(ProgressUpdate("tree", "正在解析培养方案树…", 2, totalSteps))
        val parsed = parseAcademicProgressIndexHtml(String(indexResp.body, Charsets.UTF_8))
        if (parsed.nodes.isEmpty()) {
            throw RequestError.Protocol("未解析到培养方案节点")
        }

        val hasChild = HashSet<String>()
        for (node in parsed.nodes) {
            node.parentId?.let(hasChild::add)
        }
        val leafNodes = parsed.nodes.filter { node ->
            node.isLeaf || (node.id !in hasChild && node.courseAttr.isNotEmpty())
        }

        // ③ 逐叶子节点拉取课程明细及计划外/创新创业区块
        val nodeCourses = LinkedHashMap<String, List<Map<String, Any?>>>()
        var leafSucceeded = 0
        var leafFailed = 0
        var firstLeafFailure: RequestError? = null
        val kcxxUrl = url(ACADEMIC_PROGRESS_KCXX_PATH)
        val fkcxxUrl = url(ACADEMIC_PROGRESS_FKCXX_PATH)

        for ((pos, node) in leafNodes.withIndex()) {
            onProgress(
                ProgressUpdate(
                    "courses",
                    "正在读取培养方案课程（${pos + 1}/${leafNodes.size}）：${node.label}",
                    3,
                    totalSteps,
                ),
            )
            val targetUrl = if (node.courseAttr == "1") kcxxUrl else fkcxxUrl
            val body = encodeForm(
                listOf(
                    "fromXh_id" to "",
                    "xfyqjd_id" to node.id,
                    "xh_id" to parsed.hidden.xhId,
                ),
            )
            try {
                val list = fetchAcademicJsonArray(targetUrl, body, onProgress, 3, totalSteps)
                nodeCourses[node.id] = list.mapNotNull(::mapRawAcademicCourse)
                leafSucceeded++
            } catch (error: RequestError.Cancelled) {
                throw error
            } catch (error: RequestError.SessionExpired) {
                throw error
            } catch (error: RequestError.RateLimited) {
                throw error
            } catch (error: RequestError.DisallowedRedirect) {
                throw error
            } catch (error: Exception) {
                if (leafFailed == 0) firstLeafFailure = error as? RequestError
                leafFailed++
            }
        }

        if (leafNodes.isNotEmpty() && leafSucceeded == 0) {
            throw RequestError.Protocol("所有培养方案课程节点均读取失败",
                firstLeafFailure?.diagnosticCode ?: "invalid_response", firstLeafFailure?.status)
        }
        if (leafFailed > 0) {
            warnings.add("部分培养方案节点的课程明细读取失败（共 $leafFailed 个），结果可能不完整。")
        }

        val extraPairs = parsed.hidden.extraPairs()
        var outsideCourses: List<Map<String, Any?>> = emptyList()
        if (parsed.hasOutside) {
            onProgress(ProgressUpdate("courses", "正在读取计划外课程…", 3, totalSteps))
            val body = encodeForm(
                listOf(
                    "fromXh_id" to "",
                    "xfyqjd_id" to "qtkcxfyq",
                    "xh_id" to parsed.hidden.xhId,
                ) + extraPairs,
            )
            try {
                outsideCourses = fetchAcademicJsonArray(kcxxUrl, body, onProgress, 3, totalSteps)
                    .mapNotNull(::mapRawAcademicCourse)
            } catch (error: RequestError.Cancelled) {
                throw error
            } catch (error: RequestError.SessionExpired) {
                throw error
            } catch (error: RequestError.RateLimited) {
                throw error
            } catch (error: RequestError.DisallowedRedirect) {
                throw error
            } catch (_: Exception) {
                warnings.add("计划外「其他课程」读取失败，结果可能不完整。")
            }
        }

        var innovationItems: List<Map<String, Any?>> = emptyList()
        if (parsed.hasInnovation) {
            onProgress(ProgressUpdate("courses", "正在读取创新创业情况…", 3, totalSteps))
            val body = encodeForm(
                listOf(
                    "fromXh_id" to "",
                    "xfyqjd_id" to "cxcyqkxfyq",
                    "xh_id" to parsed.hidden.xhId,
                ) + extraPairs,
            )
            try {
                innovationItems = fetchAcademicJsonArray(kcxxUrl, body, onProgress, 3, totalSteps)
                    .mapNotNull(::mapRawInnovationItem)
            } catch (error: RequestError.Cancelled) {
                throw error
            } catch (error: RequestError.SessionExpired) {
                throw error
            } catch (error: RequestError.RateLimited) {
                throw error
            } catch (error: RequestError.DisallowedRedirect) {
                throw error
            } catch (_: Exception) {
                warnings.add("「创新创业情况」读取失败，结果可能不完整。")
            }
        }

        if (cancelHandle.isCancelled()) {
            throw RequestError.Cancelled
        }

        // ④ 脱敏校验并输出 v2 结构（由上层 CreditSnapshotStore 加密落盘）
        onProgress(ProgressUpdate("save", "正在校验并加密保存学业进度快照…", 4, totalSteps))
        val nodesJson = parsed.nodes.map { node ->
            linkedMapOf<String, Any?>(
                "id" to node.id,
                "parentId" to node.parentId,
                "label" to node.label,
                "relationCode" to node.relationCode,
                "courseAttr" to node.courseAttr,
                "isLeaf" to node.isLeaf,
                "requiredCredits" to node.requiredCredits,
                "earnedCredits" to node.earnedCredits,
                "passedFlag" to node.passedFlag,
                "courseGroups" to node.courseGroups,
                "courses" to (nodeCourses[node.id] ?: emptyList<Map<String, Any?>>()),
            )
        }
        val rawCapture = linkedMapOf<String, Any?>(
            "schemaVersion" to 2,
            "generatedAt" to parsed.generatedAt,
            "capturedAt" to Instant.ofEpochMilli(millisProvider()).toString(),
            "nodes" to nodesJson,
            "outsideCourses" to outsideCourses,
            "innovationItems" to innovationItems,
            "warnings" to warnings.distinct(),
        )
        if (parsed.summaryCounts.isNotEmpty()) {
            rawCapture["summaryCounts"] = parsed.summaryCounts
        }
        val sanitized = try {
            CreditSnapshotStore.sanitizeCapture(rawCapture)
        } catch (error: IOException) {
            throw RequestError.Protocol(error.message ?: "学业进度数据校验失败", "invalid_data")
        }
        ApiOutcome.Success(sanitized)
    }

    private fun fetchAcademicJsonArray(
        targetUrl: URI,
        formBody: String,
        onProgress: (ProgressUpdate) -> Unit,
        step: Int,
        totalSteps: Int,
    ): List<Any?> {
        val resp = requestWithRenew("POST", targetUrl, formBody, true, MAX_JSON_BYTES, onProgress, step, totalSteps)
        return try {
            JsonCodec.parseArray(resp.body)
        } catch (_: IOException) {
            throw RequestError.Protocol("教务课程列表响应格式异常", "parse_failed")
        }
    }

    private fun <T> execute(block: () -> ApiOutcome<T>): ApiOutcome<T> {
        diagnostic("query", "started", null, null, null)
        val started = System.nanoTime()
        fun finish(outcome: String, code: String? = null, status: Int? = null) =
            diagnostic("query", outcome, code, status, diagnosticDuration(started))
        return try {
            val outcome = block()
            persistJar()
            when (outcome) {
                is ApiOutcome.Success -> {
                    val warnings = (outcome.data as? Map<*, *>)?.get("warnings")
                    if (creditCollectionOutcome(warnings) == "partial") finish("partial", "invalid_response")
                    else finish("succeeded")
                }
                is ApiOutcome.Failed -> finish("failed", when (outcome.code) {
                    "EMPTY_SCHEDULE" -> "empty_result"
                    "INVALID_ARGS" -> "invalid_data"
                    "SAVE_FAILED" -> "write_failed"
                    else -> "unexpected"
                })
                is ApiOutcome.Cancelled -> finish("cancelled")
                is ApiOutcome.NeedsLogin -> finish("fallback", "session_expired")
                is ApiOutcome.FallbackToWebView -> finish("fallback", "invalid_response")
            }
            outcome
        } catch (_: RequestError.Cancelled) {
            finish("cancelled")
            ApiOutcome.Cancelled
        } catch (error: RequestError.SessionExpired) {
            finish("fallback", error.diagnosticCode, error.status)
            ApiOutcome.NeedsLogin("本地登录态已失效，请在教务窗口登录后自动继续快速接口")
        } catch (_: RequestError.RateLimited) {
            finish("fallback", "rate_limited", 904)
            ApiOutcome.FallbackToWebView("教务系统触发限流（HTTP 904），正在切换浏览器通道")
        } catch (_: RequestError.DisallowedRedirect) {
            finish("failed", "permission_denied")
            ApiOutcome.Failed("检测到未授权的重定向，已拒绝发送登录凭据", "NAVIGATION_BLOCKED")
        } catch (error: RequestError.Transport) {
            finish("failed", error.diagnosticCode)
            ApiOutcome.Failed(error.message ?: "访问教务接口失败或超时，请检查校园网或 VPN", "NETWORK_ERROR")
        } catch (error: RequestError.Protocol) {
            finish("fallback", error.diagnosticCode, error.status)
            ApiOutcome.FallbackToWebView("${error.message ?: "教务接口响应异常"}，正在切换浏览器通道")
        }
    }

    private fun persistJar() {
        val targetVault = vault ?: return
        if (keepLogin) {
            runCatching { targetVault.saveIfEpoch(jar, vaultEpoch, nowProvider()) }
        }
    }

    private fun requestWithRenew(
        method: String,
        targetUrl: URI,
        formBody: String?,
        ajax: Boolean,
        maxBytes: Int,
        onProgress: (ProgressUpdate) -> Unit,
        step: Int,
        totalSteps: Int,
    ): ApiResponse {
        while (true) {
            val resp = sendOnce(method, targetUrl, formBody, ajax, maxBytes)
            try {
                classifyResponse(resp)
                return resp
            } catch (error: RequestError.SessionExpired) {
                if (!renewAttempted) {
                    renewAttempted = true
                    onProgress(
                        ProgressUpdate("login", "教务会话已过期，正在通过统一身份认证静默续签…", step, totalSteps),
                    )
                    diagnostic("renewal", "retry", "session_expired", resp.status, null)
                    val started = System.nanoTime()
                    try {
                        silentSsoRenew()
                        diagnostic("renewal", "succeeded", null, null, diagnosticDuration(started))
                    } catch (failure: RequestError) {
                        diagnostic("renewal", if (failure == RequestError.Cancelled) "cancelled" else "failed",
                            failure.diagnosticCode, failure.status, diagnosticDuration(started))
                        throw failure
                    }
                } else {
                    throw error
                }
            }
        }
    }

    private fun classifyResponse(resp: ApiResponse) {
        if (resp.status == 901) throw RequestError.SessionExpired(resp.status)
        if (resp.status == 904) throw RequestError.RateLimited
        if (resp.status in REDIRECT_STATUSES) {
            val location = resp.firstHeader("location")
            if (!location.isNullOrEmpty()) {
                val target = resolveRedirect(resp.uri, location) ?: throw RequestError.DisallowedRedirect
                if (!origins.isAllowedUrl(target)) throw RequestError.DisallowedRedirect
                val path = target.rawPath.orEmpty()
                if (origins.isSsoUrl(target) || path.contains("login_slogin.html") || path.contains("/login")) {
                    throw RequestError.SessionExpired(resp.status)
                }
            }
            throw RequestError.Protocol("教务接口返回了意外的重定向")
        }
        if (resp.status == 200 && looksLikeLoginHtml(resp.body, resp.firstHeader("content-type"))) {
            throw RequestError.SessionExpired(resp.status)
        }
        if (resp.status !in 200..299) {
            throw RequestError.Protocol("教务接口返回 HTTP ${resp.status}", schoolHttpError(resp.status), resp.status)
        }
    }

    private fun silentSsoRenew() {
        var current = parseUri("${origins.academic}/") ?: throw RequestError.Protocol("教务入口地址无效")
        var returnedToAcademic = false

        for (hop in 0 until MAX_REDIRECT_HOPS) {
            val resp = sendOnce("GET", current, null, false, MAX_JSON_BYTES)
            if (resp.status == 904) throw RequestError.RateLimited
            if (resp.status in REDIRECT_STATUSES) {
                val location = resp.firstHeader("location")
                    ?: throw RequestError.Protocol("续签重定向缺少目标地址")
                val next = resolveRedirect(resp.uri, location) ?: throw RequestError.DisallowedRedirect
                if (!origins.isAllowedUrl(next)) throw RequestError.DisallowedRedirect
                current = next
                continue
            }
            if (origins.isSsoUrl(resp.uri)) throw RequestError.SessionExpired(resp.status)
            if (
                origins.isAcademicUrl(resp.uri) &&
                resp.status == 200 &&
                !looksLikeLoginHtml(resp.body, resp.firstHeader("content-type"))
            ) {
                returnedToAcademic = true
                break
            }
            throw RequestError.SessionExpired(resp.status)
        }

        if (!returnedToAcademic) throw RequestError.SessionExpired()

        val postResp = sendOnce("POST", url(SESSION_CHECK_POST_PATH), "", true, MAX_JSON_BYTES)
        if (postResp.status == 904) throw RequestError.RateLimited
        if (postResp.status != 200 || looksLikeLoginHtml(postResp.body, postResp.firstHeader("content-type"))) {
            val getResp = sendOnce("GET", url(SESSION_CHECK_GET_PATH), null, false, MAX_JSON_BYTES)
            if (getResp.status == 904) throw RequestError.RateLimited
            if (getResp.status != 200 || looksLikeLoginHtml(getResp.body, getResp.firstHeader("content-type"))) {
                throw RequestError.SessionExpired(getResp.status)
            }
        }
        persistJar()
    }

    private fun sendOnce(
        method: String,
        targetUrl: URI,
        formBody: String?,
        ajax: Boolean,
        maxBytes: Int,
    ): ApiResponse {
        if (cancelHandle.isCancelled()) throw RequestError.Cancelled
        if (!origins.isAllowedUrl(targetUrl)) throw RequestError.DisallowedRedirect
        val connection = try {
            targetUrl.toURL().openConnection() as HttpURLConnection
        } catch (_: IOException) {
            throw RequestError.Transport("无法建立教务连接")
        }
        cancelHandle.attachConnection(connection)
        try {
            connection.requestMethod = method
            connection.connectTimeout = REQUEST_TIMEOUT_MS
            connection.readTimeout = REQUEST_TIMEOUT_MS
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.doInput = true
            connection.setRequestProperty("User-Agent", USER_AGENT)
            if (ajax) {
                connection.setRequestProperty("X-Requested-With", "XMLHttpRequest")
            }
            val nowSec = nowProvider()
            val cookieHeader = jar.cookieHeaderForUrl(
                uri = targetUrl,
                nowSec = nowSec,
                allowInsecureTest = origins.allowHttpLoopback,
                domainOverride = origins.testDomainOverride(targetUrl),
            )
            if (!cookieHeader.isNullOrEmpty()) {
                connection.setRequestProperty("Cookie", cookieHeader)
            }
            if (formBody != null) {
                val bodyBytes = formBody.toByteArray(Charsets.UTF_8)
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "application/x-www-form-urlencoded;charset=UTF-8")
                connection.setFixedLengthStreamingMode(bodyBytes.size)
                connection.outputStream.use { it.write(bodyBytes) }
            }
            if (cancelHandle.isCancelled()) throw RequestError.Cancelled
            val status = connection.responseCode
            val headers = LinkedHashMap<String, List<String>>()
            for ((key, values) in connection.headerFields) {
                if (key != null && values != null) {
                    headers[key.lowercase(Locale.ROOT)] = values
                }
            }
            val setCookies = headers["set-cookie"]
            if (!setCookies.isNullOrEmpty()) {
                jar.applySetCookieHeaders(targetUrl, setCookies, nowSec, origins.testDomainOverride(targetUrl))
            }
            val contentLength = connection.contentLengthLong
            if (contentLength > maxBytes.toLong()) {
                throw RequestError.Protocol("教务响应超过安全大小限制")
            }
            val stream = if (status in 200..299) {
                runCatching { connection.inputStream }.getOrNull()
            } else {
                connection.errorStream
            }
            val body = if (stream != null) readLimited(stream, maxBytes) else ByteArray(0)
            return ApiResponse(status, targetUrl, headers, body)
        } catch (error: RequestError) {
            throw error
        } catch (error: IOException) {
            if (cancelHandle.isCancelled()) throw RequestError.Cancelled
            val code = if (error is java.net.SocketTimeoutException) "timeout" else "network_unavailable"
            throw RequestError.Transport("访问教务接口失败或超时，请检查校园网或 VPN", code)
        } finally {
            cancelHandle.detachConnection(connection)
            runCatching { connection.disconnect() }
        }
    }

    private fun readLimited(input: java.io.InputStream, maxBytes: Int): ByteArray = input.use { stream ->
        val out = ByteArrayOutputStream()
        val buffer = ByteArray(8 * 1024)
        var total = 0
        while (true) {
            if (cancelHandle.isCancelled()) throw RequestError.Cancelled
            val count = stream.read(buffer)
            if (count == -1) break
            total += count
            if (total > maxBytes) throw RequestError.Protocol("教务响应超过安全大小限制")
            out.write(buffer, 0, count)
        }
        out.toByteArray()
    }

    private fun url(pathAndQuery: String): URI =
        parseUri("${origins.academic}$pathAndQuery") ?: throw RequestError.Protocol("教务接口地址无效")

    private fun resolveRedirect(base: URI, location: String): URI? = try {
        base.resolve(location.trim())
    } catch (_: IllegalArgumentException) {
        null
    }

    private fun parseUri(raw: String): URI? = try {
        URI.create(raw)
    } catch (_: IllegalArgumentException) {
        null
    }

    private data class ApiResponse(
        val status: Int,
        val uri: URI,
        val headers: Map<String, List<String>>,
        val body: ByteArray,
    ) {
        fun firstHeader(name: String): String? = headers[name.lowercase(Locale.ROOT)]?.firstOrNull()
    }

    private sealed class RequestError(
        val diagnosticCode: String?, val status: Int? = null, message: String? = null,
    ) : Exception(message) {
        // 续签未通过仍按原流程引导登录；保留服务端限流或故障的真实来源。
        class SessionExpired(status: Int? = null) : RequestError(
            if (status != null && (status == 429 || status in 500..599)) schoolHttpError(status) else "session_expired",
            status,
        )
        data object RateLimited : RequestError("rate_limited", 904)
        data object DisallowedRedirect : RequestError("permission_denied")
        data object Cancelled : RequestError(null)
        class Transport(message: String, diagnosticCode: String = "network_unavailable") : RequestError(diagnosticCode, message = message)
        class Protocol(message: String, diagnosticCode: String = "invalid_response", status: Int? = null) : RequestError(diagnosticCode, status, message)
    }

    companion object {
        private const val REQUEST_TIMEOUT_MS = 30_000
        private const val MAX_JSON_BYTES = 8 * 1024 * 1024
        private const val MAX_WORKBOOK_BYTES = 20 * 1024 * 1024
        private const val MAX_REDIRECT_HOPS = 10
        private const val USER_AGENT =
            "Mozilla/5.0 (Linux; Android 13) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/120.0.0.0 Mobile Safari/537.36"

        private const val SCHEDULE_API_PATH = "/jwglxt/kbcx/xskbcx_cxXsgrkb.html?gnmkdm=N253508"
        private const val SCHEDULE_PROBE_PATH = "/jwglxt/kbcx/xskbcx_cxXsKb.html?gnmkdm=index"
        private const val GRADE_EXPORT_PATH = "/jwglxt/cjcx/cjcx_dcXsKccjList.html"
        private const val ACADEMIC_PROGRESS_INDEX_PATH =
            "/jwglxt/xsxy/xsxyqk_cxXsxyqkIndex.html?gnmkdm=N105515&layout=default"
        private const val ACADEMIC_PROGRESS_KCXX_PATH =
            "/jwglxt/xsxy/xsxyqk_cxJxzxjhxfyqKcxx.html?gnmkdm=N105515"
        private const val ACADEMIC_PROGRESS_FKCXX_PATH =
            "/jwglxt/xsxy/xsxyqk_cxJxzxjhxfyqFKcxx.html?gnmkdm=N105515"
        private const val SESSION_CHECK_POST_PATH = "/jwglxt/xtgl/index_cxWdyy.html?localeKey=zh_CN&gnmkdm=index"
        private const val SESSION_CHECK_GET_PATH = "/jwglxt/xtgl/index_initMenu.html"

        private val REDIRECT_STATUSES = setOf(301, 302, 303, 307, 308)
        private val XLSX_MAGIC = byteArrayOf('P'.code.toByte(), 'K'.code.toByte(), 3, 4)
        private val EXPORT_COLUMNS = listOf(
            "kcmc@课程名称",
            "xnmmc@学年",
            "xqmmc@学期",
            "kkbmmc@开课学院",
            "kch@课程代码",
            "jxbmc@教学班",
            "xf@学分",
            "xmcj@成绩",
            "xmblmc@成绩分项",
        )

        internal class AcademicHiddenParams(
            val xhId: String,
            val cjlrxn: String,
            val cjlrxq: String,
            val bkcjlrxn: String,
            val bkcjlrxq: String,
            val xscjcxkz: String,
            val cjcxkzzt: String,
            val cjztkz: String,
            val cjzt: String,
        ) {
            fun extraPairs(): List<Pair<String, String>> = listOf(
                "cjlrxn" to cjlrxn,
                "cjlrxq" to cjlrxq,
                "bkcjlrxn" to bkcjlrxn,
                "bkcjlrxq" to bkcjlrxq,
                "xscjcxkz" to xscjcxkz,
                "cjcxkzzt" to cjcxkzzt,
                "cjztkz" to cjztkz,
                "cjzt" to cjzt,
            )
        }

        internal data class ParsedAcademicNode(
            val id: String,
            val parentId: String?,
            val label: String,
            val relationCode: String,
            val courseAttr: String,
            val isLeaf: Boolean,
            val requiredCredits: Double?,
            val earnedCredits: Double?,
            val passedFlag: Boolean?,
            val courseGroups: List<String>,
        )

        internal class ParsedAcademicIndex(
            val generatedAt: String,
            val summaryCounts: Map<String, Long>,
            val nodes: List<ParsedAcademicNode>,
            val hasOutside: Boolean,
            val hasInnovation: Boolean,
            val hidden: AcademicHiddenParams,
        )

        private val OUTSIDE_MARKER_REGEX = Regex(
            """\b(?:id|xfyqjd_id)\s*=\s*\\?['"](?:li|ul|kcxx|tab_)?qtkcxfyq\\?['"]""",
            RegexOption.IGNORE_CASE,
        )
        private val INNOVATION_MARKER_REGEX = Regex(
            """\b(?:id|xfyqjd_id)\s*=\s*\\?['"](?:li|ul|kcxx|tab_)?cxcyqkxfyq\\?['"]""",
            RegexOption.IGNORE_CASE,
        )
        private val INPUT_TAG_REGEX = Regex("<input\\b[^>]*>", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL))
        private val ALERT_BOX_REGEX = Regex(
            """<div\b[^>]*\bid\s*=\s*['"]alertBox['"][^>]*>(.*?)</div>""",
            setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL),
        )
        private val TIME_REGEX = Regex("""统计时间\s*([^<）)\r\n]+?)\s*之前有效""")
        private val PLAN_TOTAL_REGEX = Regex("""(?:计划内)?(?:总课程|课程总数|共|总计)\s*[:：]?\s*(\d+)\s*门?""")
        private val PASSED_REGEX = Regex("""通过\s*[:：]?\s*(\d+)""")
        private val FAILED_REGEX = Regex("""未通过\s*[:：]?\s*(\d+)""")
        private val UNTAKEN_REGEX = Regex("""未修\s*[:：]?\s*(\d+)""")
        private val IN_PROGRESS_REGEX = Regex("""(?:在读|在修)\s*[:：]?\s*(\d+)""")
        private val GROUP_DIV_REGEX = Regex(
            """<div\b[^>]*\bid\s*=\s*\\?['"]kcxx([0-9A-Za-z_]+)\\?['"][^>]*>(.*?)</div>""",
            setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL),
        )
        private val TABLE_BLOCK_REGEX = Regex(
            """<table\b.*?</table>""",
            setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL),
        )
        private val BARE_TR_REGEX = Regex(
            """<tr\b[^>]*>(.*?)</tr>""",
            setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL),
        )
        private val GROUP_TEXT_REGEX = Regex("""课程组\s*[:：]\s*([^;\r\n]+)""")
        private val APPEND_KCXX_REGEX = Regex(
            """appendTo\s*\(\s*\$\s*\(\s*\\?['"]#kcxx([0-9A-Za-z_]+)\\?['"]\s*\)\s*\)""",
            RegexOption.IGNORE_CASE,
        )
        private val PREV_APPEND_BOUNDARY_REGEX = Regex(
            """(?:appendTo|\.(?:append|html))\s*\(""",
            RegexOption.IGNORE_CASE,
        )
        private val JSP_XXDM_BRANCH_REGEX = Regex(
            """\$\(\s*['"]#xxdm['"]\s*\)\s*\.val\(\s*\)\s*===?\s*['"]10005['"]""",
            RegexOption.IGNORE_CASE,
        )
        private val INNOVATION_TBODY_REGEX = Regex(
            """\bid\s*=\s*\\?['"]tbodycxcyqkxfyq\\?['"]""",
            RegexOption.IGNORE_CASE,
        )
        private val TR_GROUP_REGEX = Regex(
            """["']<tr>["']\s*\+\s*name\s*\+\s*["']:([^<"']*)</tr>["']""",
            setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL),
        )
        private val INLINE_GROUP_REGEX = Regex("""课程组\s*[:：]\s*([^<;"'\r\n]+)""")
        private val HEADER_CUT_REGEX = Regex("""(?:修读状态|成绩学年|课程号|课程名称)""")
        private val P_BLOCK_REGEX = Regex("<p\\b[^>]*>(.*?)</p>", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL))
        private val LEAD_JS_CONCAT_REGEX = Regex(
            """^\s*(?:['"]\s*(?:/\*.*?\*/\s*)?\+\s*(?:/\*.*?\*/\s*)?['"])+""",
            setOf(RegexOption.DOT_MATCHES_ALL),
        )
        private val TAIL_SINGLE_QUOTE_CONCAT_REGEX = Regex("""'\s*\+""")
        private val LABEL_CUT_REGEX = Regex("""^(.*?)(?:\s*(?:最低要求|要求学分|要求最低学分|课程总学分|已修学分|获得学分|还差|未修|通过|未通过|[:：])\s*)""")
        private val LI_TOKEN_REGEX = Regex("<li\\b[^>]*>|</li>", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL))
        private val APPEND_TO_REGEX = Regex(
            """appendTo\s*\(\s*\$\s*\(\s*\\?['"]#(?:li|ul)([0-9A-Za-z_]+)\\?['"]\s*\)\s*\)""",
            RegexOption.IGNORE_CASE,
        )
        private val DIV_TAG_REGEX = Regex("<div\\b[^>]*>", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL))
        private val P_TAG_REGEX = Regex("<p\\b[^>]*>", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL))
        private val MORE_TAG_REGEX = Regex("<a\\b[^>]*jdkcsx\\s*=[^>]*>", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL))
        private val GROUP_SPLIT_REGEX = Regex("[,，、]")

        private fun firstNonEmpty(obj: Map<String, Any?>, vararg keys: String): String {
            for (key in keys) {
                val value = JsonCodec.asTrimmedString(obj[key])
                if (value.isNotEmpty()) return value
            }
            return ""
        }

        private fun parseNonNegNumber(raw: String?): Double? {
            val trimmed = raw?.trimStart('\uFEFF')?.trim().orEmpty()
            if (trimmed.isEmpty() || !trimmed.all { it.isDigit() || it == '.' }) return null
            val num = trimmed.toDoubleOrNull() ?: return null
            if (!num.isFinite() || num < 0.0) return null
            return kotlin.math.round(num * 100.0) / 100.0
        }

        private fun mapRawAcademicCourse(entry: Any?): Map<String, Any?>? {
            val obj = JsonCodec.asMap(entry) ?: return null
            val code = JsonCodec.asTrimmedString(obj["KCH"])
            val name = JsonCodec.asTrimmedString(obj["KCMC"])
            if (code.isEmpty() && name.isEmpty()) return null
            val credit = parseNonNegNumber(firstNonEmpty(obj, "XF", "JHXF")) ?: 0.0
            return linkedMapOf<String, Any?>(
                "code" to code,
                "name" to name.ifEmpty { code },
                "credit" to credit,
                "hours" to JsonCodec.asTrimmedString(obj["XSXXXX"]),
                "statusCode" to JsonCodec.asTrimmedString(obj["XDZT"]),
                "score" to JsonCodec.asTrimmedString(obj["CJ"]),
                "maxScore" to JsonCodec.asTrimmedString(obj["MAXCJ"]),
                "makeupScore" to JsonCodec.asTrimmedString(obj["MBKCJ"]),
                "retakeScore" to JsonCodec.asTrimmedString(obj["MCXCJ"]),
                "gradePoint" to JsonCodec.asTrimmedString(obj["JD"]),
                "termYear" to firstNonEmpty(obj, "CJXNMC", "XNMC", "XNM"),
                "termSemester" to firstNonEmpty(obj, "CJXQMC", "XQMMC", "XQM"),
                "nature" to JsonCodec.asTrimmedString(obj["KCXZMC"]),
                "category" to JsonCodec.asTrimmedString(obj["KCLBMC"]),
                "groupName" to JsonCodec.asTrimmedString(obj["KCGSMC"]),
                "inPlan" to JsonCodec.asTrimmedString(obj["SFJHKC"]),
                "suggestedYear" to firstNonEmpty(obj, "JYXDXNMC", "JYXDXNM"),
                "suggestedSemester" to firstNonEmpty(obj, "JYXDXQMC", "JYXDXQM"),
            )
        }

        private fun mapRawInnovationItem(entry: Any?): Map<String, Any?>? {
            val obj = JsonCodec.asMap(entry) ?: return null
            val code = firstNonEmpty(obj, "KCH", "XMBH", "DM")
            val name = firstNonEmpty(obj, "KCMC", "XMMC", "MC")
            if (code.isEmpty() && name.isEmpty()) return null
            val credit = parseNonNegNumber(firstNonEmpty(obj, "XF", "JHXF", "HDXF")) ?: 0.0
            return linkedMapOf<String, Any?>(
                "code" to code,
                "name" to name.ifEmpty { code },
                "credit" to credit,
                "statusCode" to JsonCodec.asTrimmedString(obj["XDZT"]),
                "score" to firstNonEmpty(obj, "CJ", "MAXCJ"),
                "termYear" to firstNonEmpty(obj, "CJXNMC", "XNMC", "XNM"),
                "termSemester" to firstNonEmpty(obj, "CJXQMC", "XQMMC", "XQM"),
                "category" to firstNonEmpty(obj, "KCLBMC", "XMLBMC", "LB"),
                "note" to firstNonEmpty(obj, "BZ", "SM"),
            )
        }

        private fun stripHtmlTags(input: String): String {
            val out = StringBuilder(input.length)
            var inTag = false
            for (ch in input) {
                when {
                    ch == '<' -> inTag = true
                    ch == '>' -> {
                        inTag = false
                        out.append(' ')
                    }
                    !inTag -> out.append(ch)
                }
            }
            return out.toString().replace("&nbsp;", " ").replace('\u00A0', ' ')
        }

        /**
         * 严格按前置边界提取 HTML 属性值（避免 `xfyqjd_id` 误匹配 `fxfyqjd_id`），
         * 兼容单引号、双引号及内联脚本中的 `\'` / `\"` 转义引号。
         */
        internal fun extractHtmlAttr(snippet: String, name: String): String? {
            val len = snippet.length
            val needleLen = name.length
            var pos = 0
            while (pos + needleLen <= len) {
                val boundaryOk = pos == 0 || snippet[pos - 1].let {
                    it == ' ' || it == '\t' || it == '\r' || it == '\n' ||
                        it == '<' || it == '"' || it == '\'' || it == ';'
                }
                if (boundaryOk && snippet.regionMatches(pos, name, 0, needleLen, ignoreCase = true)) {
                    var cursor = pos + needleLen
                    while (cursor < len && snippet[cursor].isWhitespace()) cursor++
                    if (cursor < len && snippet[cursor] == '=') {
                        cursor++
                        while (cursor < len && snippet[cursor].isWhitespace()) cursor++
                        if (cursor >= len) return null
                        var escaped = false
                        if (snippet[cursor] == '\\' && cursor + 1 < len) {
                            escaped = true
                            cursor++
                        }
                        val quote = snippet[cursor]
                        if (quote == '\'' || quote == '"') {
                            cursor++
                            val start = cursor
                            while (cursor < len) {
                                if (escaped && snippet[cursor] == '\\' && cursor + 1 < len && snippet[cursor + 1] == quote) {
                                    return snippet.substring(start, cursor).trimStart('\uFEFF').trim()
                                }
                                if (!escaped && snippet[cursor] == quote) {
                                    return snippet.substring(start, cursor).trimStart('\uFEFF').trim()
                                }
                                cursor++
                            }
                            return null
                        }
                    }
                }
                pos++
            }
            return null
        }

        private fun extractHiddenInput(html: String, name: String): String {
            for (match in INPUT_TAG_REGEX.findAll(html)) {
                val tag = match.value
                if (extractHtmlAttr(tag, "id") == name || extractHtmlAttr(tag, "name") == name) {
                    extractHtmlAttr(tag, "value")?.let { return it }
                }
            }
            return ""
        }

        private fun extractSummaryFromAlertBox(html: String): Pair<String, Map<String, Long>> {
            val counts = LinkedHashMap<String, Long>()
            val match = ALERT_BOX_REGEX.find(html) ?: return "" to counts
            val text = stripHtmlTags(match.groupValues[1])
            val generatedAt = TIME_REGEX.find(text)?.groupValues?.get(1)?.trimStart('\uFEFF')?.trim().orEmpty()
            val splitIdx = text.indexOf("计划外")
            val planText = if (splitIdx >= 0) text.substring(0, splitIdx) else text
            val outsideText = if (splitIdx >= 0) text.substring(splitIdx) else ""
            fun grab(hay: String, regex: Regex): Long? = regex.find(hay)?.groupValues?.get(1)?.toLongOrNull()
            grab(planText, PLAN_TOTAL_REGEX)?.let { counts["planTotal"] = it }
            grab(planText, PASSED_REGEX)?.let { counts["planPassed"] = it }
            grab(planText, FAILED_REGEX)?.let { counts["planFailed"] = it }
            grab(planText, UNTAKEN_REGEX)?.let { counts["planUntaken"] = it }
            grab(planText, IN_PROGRESS_REGEX)?.let { counts["planInProgress"] = it }
            if (outsideText.isNotEmpty()) {
                grab(outsideText, PASSED_REGEX)?.let { counts["outsidePassed"] = it }
                grab(outsideText, FAILED_REGEX)?.let { counts["outsideFailed"] = it }
            }
            return generatedAt to counts
        }

        internal fun extractCourseGroupsMap(html: String): Map<String, List<String>> {
            fun parseParts(rawGroups: String): List<String> {
                val cut = HEADER_CUT_REGEX.find(rawGroups)?.range?.first?.let { rawGroups.substring(0, it) } ?: rawGroups
                val groups = ArrayList<String>()
                for (part in cut.split(GROUP_SPLIT_REGEX)) {
                    val clean = part.trimStart('\uFEFF').trim()
                    if (clean.isNotEmpty() && clean !in groups) groups.add(clean)
                }
                return groups
            }

            val result = LinkedHashMap<String, List<String>>()
            for (match in GROUP_DIV_REGEX.findAll(html)) {
                val id = match.groupValues[1]
                if (id == "qtkcxfyq" || id == "cxcyqkxfyq") continue
                val body = match.groupValues[2]
                val withoutTables = TABLE_BLOCK_REGEX.replace(body, " ")
                val text = stripHtmlTags(withoutTables)
                var rawGroups = GROUP_TEXT_REGEX.find(text)?.groupValues?.get(1)
                if (rawGroups == null) {
                    for (trMatch in BARE_TR_REGEX.findAll(body)) {
                        val inner = trMatch.groupValues[1]
                        val lower = inner.lowercase(Locale.ROOT)
                        if (lower.contains("<th") || lower.contains("<td")) continue
                        val trText = stripHtmlTags(inner)
                        val found = GROUP_TEXT_REGEX.find(trText)?.groupValues?.get(1)
                        if (found != null) {
                            rawGroups = found
                            break
                        }
                    }
                }
                if (rawGroups == null) continue
                val groups = parseParts(rawGroups)
                if (groups.isNotEmpty()) result[id] = groups
            }
            for (match in APPEND_KCXX_REGEX.findAll(html)) {
                val id = match.groupValues[1]
                if (id.isEmpty() || id == "qtkcxfyq" || id == "cxcyqkxfyq" || result.containsKey(id)) continue
                val end = match.range.first
                val rawStart = maxOf(0, end - 2500)
                if (end <= rawStart) continue
                val baseWindow = html.substring(rawStart, end)
                val prevAppend = PREV_APPEND_BOUNDARY_REGEX.findAll(baseWindow).lastOrNull()?.range?.first ?: -1
                val window = if (prevAppend >= 0) baseWindow.substring(prevAppend) else baseWindow
                val hasGroupContext = baseWindow.contains("getJdsxName") || baseWindow.contains("课程组")
                val rawGroups = (
                    if (hasGroupContext) {
                        TR_GROUP_REGEX.findAll(window)
                            .map { it.groupValues[1].trimStart('\uFEFF').trim() }
                            .lastOrNull { it.isNotEmpty() }
                    } else {
                        null
                    }
                    ) ?: INLINE_GROUP_REGEX.findAll(window)
                    .map { it.groupValues[1].trimStart('\uFEFF').trim() }
                    .lastOrNull { it.isNotEmpty() }
                if (rawGroups != null) {
                    val groups = parseParts(rawGroups)
                    if (groups.isNotEmpty()) result[id] = groups
                }
            }
            return result
        }

        private fun cleanNodeLabel(chunk: String, id: String): String {
            var raw = ""
            for (match in P_BLOCK_REGEX.findAll(chunk)) {
                val full = match.value
                val expectedId = "p$id"
                if (extractHtmlAttr(full, "id") == expectedId || raw.isEmpty()) {
                    raw = stripHtmlTags(match.groupValues[1])
                    if (extractHtmlAttr(full, "id") == expectedId) break
                }
            }
            val stripped = LEAD_JS_CONCAT_REGEX.replace(raw, "").trimStart('\'', '"')
            val beforeQuote = stripped.substringBefore('"')
            val beforeConcat = beforeQuote.substringBefore("+$")
            val beforeSqConcat = TAIL_SINGLE_QUOTE_CONCAT_REGEX.find(beforeConcat)?.range?.first
                ?.let { beforeConcat.substring(0, it) }
                ?: beforeConcat
            val trimmed = beforeSqConcat.trimStart('\uFEFF').trim()
            val cut = LABEL_CUT_REGEX.find(trimmed)?.groupValues?.get(1)?.trimStart('\uFEFF')?.trim()
            return cut?.takeIf { it.isNotEmpty() } ?: trimmed.ifEmpty { "未命名模块" }
        }

        internal fun parseAcademicProgressIndexHtml(html: String): ParsedAcademicIndex {
            val (generatedAt, summaryCounts) = extractSummaryFromAlertBox(html)
            val groupsMap = extractCourseGroupsMap(html)
            val hidden = AcademicHiddenParams(
                xhId = extractHiddenInput(html, "xh_id"),
                cjlrxn = extractHiddenInput(html, "cjlrxn"),
                cjlrxq = extractHiddenInput(html, "cjlrxq"),
                bkcjlrxn = extractHiddenInput(html, "bkcjlrxn"),
                bkcjlrxq = extractHiddenInput(html, "bkcjlrxq"),
                xscjcxkz = extractHiddenInput(html, "xscjcxkz"),
                cjcxkzzt = extractHiddenInput(html, "cjcxkzzt"),
                cjztkz = extractHiddenInput(html, "cjztkz"),
                cjzt = extractHiddenInput(html, "cjzt"),
            )
            val xxdm = extractHiddenInput(html, "xxdm").ifEmpty { extractHiddenInput(html, "hidxxdm") }
            val isJspInnovationBranch = html.contains("cxcyqkxfyq") && (
                html.contains("swsjxx") || JSP_XXDM_BRANCH_REGEX.containsMatchIn(html)
                )
            var hasOutside = OUTSIDE_MARKER_REGEX.containsMatchIn(html)
            val hasInnovationMarker = INNOVATION_MARKER_REGEX.containsMatchIn(html)
            val hasInnovationTbody = INNOVATION_TBODY_REGEX.containsMatchIn(html)
            var hasInnovation = when {
                isJspInnovationBranch -> (hasInnovationMarker || hasInnovationTbody) && (xxdm == "10005" || xxdm == "10144" || xxdm == "10346")
                else -> hasInnovationTbody || hasInnovationMarker
            }

            val tokens = LI_TOKEN_REGEX.findAll(html).toList()
            val nodes = ArrayList<ParsedAcademicNode>()
            val seenIds = HashSet<String>()
            val stack = ArrayList<String?>()

            for ((idx, tok) in tokens.withIndex()) {
                val tagStr = tok.value
                if (tagStr.startsWith("</")) {
                    if (stack.isNotEmpty()) stack.removeAt(stack.lastIndex)
                    continue
                }
                val start = tok.range.first
                val end = tokens.getOrNull(idx + 1)?.range?.first ?: minOf(html.length, start + 6000)
                val chunk = if (end > start) html.substring(start, end) else tagStr

                val titleTag = DIV_TAG_REGEX.findAll(chunk)
                    .map { it.value }
                    .firstOrNull {
                        extractHtmlAttr(it, "class")?.contains("title") == true ||
                            extractHtmlAttr(it, "xfyqjd_id") != null
                    }.orEmpty()
                val pTag = P_TAG_REGEX.find(chunk)?.value.orEmpty()
                val moreTag = MORE_TAG_REGEX.find(chunk)?.value.orEmpty()

                val id = extractHtmlAttr(tagStr, "xfyqjd_id")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(titleTag, "xfyqjd_id")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(tagStr, "id")?.removePrefix("li")?.takeIf { it != extractHtmlAttr(tagStr, "id") && it.isNotEmpty() }
                    ?: ""

                if (id.isEmpty()) {
                    stack.add(null)
                    continue
                }
                if (id == "qtkcxfyq") {
                    hasOutside = true
                    stack.add(null)
                    continue
                }
                if (id == "cxcyqkxfyq") {
                    if (!isJspInnovationBranch) hasInnovation = true
                    stack.add(null)
                    continue
                }
                if (!seenIds.add(id)) {
                    stack.add(id)
                    continue
                }

                val explicitParent = extractHtmlAttr(tagStr, "fxfyqjd_id")
                    ?.takeIf { it.isNotEmpty() && it != id && it != "qtkcxfyq" && it != "cxcyqkxfyq" }
                    ?: extractHtmlAttr(titleTag, "fxfyqjd_id")
                        ?.takeIf { it.isNotEmpty() && it != id && it != "qtkcxfyq" && it != "cxcyqkxfyq" }
                val nextTok = tokens.getOrNull(idx + 1)
                val appendParent = if (nextTok != null && nextTok.value.startsWith("</")) {
                    val afterClose = nextTok.range.last + 1
                    val limit = minOf(
                        html.length,
                        tokens.getOrNull(idx + 2)?.range?.first ?: (afterClose + 240),
                        afterClose + 240,
                    )
                    val window = if (limit > afterClose) html.substring(afterClose, limit) else ""
                    APPEND_TO_REGEX.find(window)?.groupValues?.get(1)?.takeIf {
                        it.isNotEmpty() &&
                            it != id &&
                            it != "jxdyq" &&
                            it != "qtkcxfyq" &&
                            it != "cxcyqkxfyq" &&
                            !it.endsWith("start", ignoreCase = true)
                    }
                } else {
                    null
                }
                val stackParent = stack.lastOrNull { it != null }?.takeIf { it != id }
                val parentId = explicitParent ?: appendParent ?: stackParent

                val relationCode = extractHtmlAttr(titleTag, "xfyqzjdgx")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(tagStr, "xfyqzjdgx")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(pTag, "xfyqzjdgx").orEmpty()
                val courseAttr = extractHtmlAttr(titleTag, "jdkcsx")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(tagStr, "jdkcsx")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(moreTag, "jdkcsx").orEmpty()
                val sfmjd = extractHtmlAttr(titleTag, "sfmjd")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(tagStr, "sfmjd")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(pTag, "sfmjd").orEmpty()
                val leafAttr = extractHtmlAttr(titleTag, "leaf")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(tagStr, "leaf").orEmpty()
                val isLeaf = if (sfmjd.isNotEmpty()) sfmjd == "1" else leafAttr == "true"

                val requiredCredits = parseNonNegNumber(extractHtmlAttr(pTag, "yqzdxf"))
                    ?: parseNonNegNumber(extractHtmlAttr(titleTag, "yqzdxf"))
                    ?: parseNonNegNumber(extractHtmlAttr(tagStr, "yqzdxf"))
                val earnedCredits = parseNonNegNumber(extractHtmlAttr(pTag, "yxxf"))
                    ?: parseNonNegNumber(extractHtmlAttr(titleTag, "yxxf"))
                    ?: parseNonNegNumber(extractHtmlAttr(tagStr, "yxxf"))
                    ?: parseNonNegNumber(extractHtmlAttr(tagStr, "kcxf"))
                val sftg = extractHtmlAttr(pTag, "sftg")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(titleTag, "sftg")?.takeIf { it.isNotEmpty() }
                    ?: extractHtmlAttr(tagStr, "sftg").orEmpty()
                val passedFlag = when (sftg) {
                    "1" -> true
                    "0" -> false
                    else -> null
                }

                nodes.add(
                    ParsedAcademicNode(
                        id = id,
                        parentId = parentId,
                        label = cleanNodeLabel(chunk, id),
                        relationCode = relationCode,
                        courseAttr = courseAttr,
                        isLeaf = isLeaf,
                        requiredCredits = requiredCredits,
                        earnedCredits = earnedCredits,
                        passedFlag = passedFlag,
                        courseGroups = groupsMap[id] ?: emptyList(),
                    ),
                )
                stack.add(id)
            }

            val sanitizedNodes = nodes.map { node ->
                if (node.parentId != null && node.parentId !in seenIds) {
                    ParsedAcademicNode(
                        id = node.id,
                        parentId = null,
                        label = node.label,
                        relationCode = node.relationCode,
                        courseAttr = node.courseAttr,
                        isLeaf = node.isLeaf,
                        requiredCredits = node.requiredCredits,
                        earnedCredits = node.earnedCredits,
                        passedFlag = node.passedFlag,
                        courseGroups = node.courseGroups,
                    )
                } else {
                    node
                }
            }

            return ParsedAcademicIndex(
                generatedAt = generatedAt,
                summaryCounts = summaryCounts,
                nodes = sanitizedNodes,
                hasOutside = hasOutside,
                hasInnovation = hasInnovation,
                hidden = hidden,
            )
        }

        internal fun resolveScheduleTermCodes(academicYear: String?, semester: String?): Pair<String?, String?> {
            val xnm = academicYear?.trim()?.substringBefore('-')?.takeIf {
                it.length == 4 && it.all { ch -> ch.isDigit() }
            }
            val xqm = when (semester?.trim()) {
                "3", "1" -> "3"
                "12", "2" -> "12"
                else -> null
            }
            return xnm to xqm
        }

        internal fun encodeFormComponent(input: String): String {
            val bytes = input.toByteArray(Charsets.UTF_8)
            val out = StringBuilder(bytes.size)
            for (rawByte in bytes) {
                val b = rawByte.toInt() and 0xFF
                when {
                    b in 'A'.code..'Z'.code ||
                        b in 'a'.code..'z'.code ||
                        b in '0'.code..'9'.code ||
                        b == '-'.code ||
                        b == '_'.code ||
                        b == '.'.code ||
                        b == '*'.code -> out.append(b.toChar())
                    b == ' '.code -> out.append('+')
                    else -> out.append('%').append(b.toString(16).uppercase(Locale.ROOT).padStart(2, '0'))
                }
            }
            return out.toString()
        }

        internal fun encodeForm(pairs: List<Pair<String, String>>): String =
            pairs.joinToString("&") { (k, v) -> "${encodeFormComponent(k)}=${encodeFormComponent(v)}" }

        internal fun looksLikeLoginHtml(body: ByteArray, contentType: String?): Boolean {
            val ct = contentType.orEmpty().lowercase(Locale.ROOT)
            val sampleEnd = utf8Floor(body, 16_384)
            val text = String(body, 0, sampleEnd, Charsets.UTF_8).lowercase(Locale.ROOT)
            if (ct.contains("json") && !text.trimStart().startsWith('<')) return false
            val looksHtml = ct.contains("html") || text.contains("<html") || text.contains("<!doctype html")
            if (!looksHtml) return false
            val hasFormField = text.contains("id=\"yhm\"") ||
                text.contains("name=\"yhm\"") ||
                text.contains("id=\"mm\"") ||
                text.contains("name=\"mm\"") ||
                text.contains("type=\"password\"") ||
                text.contains("type='password'")
            val hasLoginForm = text.contains("<form") &&
                (text.contains("login_slogin.html") || text.contains("sso.qlu.edu.cn"))
            return hasFormField ||
                hasLoginForm ||
                text.contains("unified authentication") ||
                text.contains("cas/login")
        }

        private fun utf8Floor(bytes: ByteArray, maxLen: Int): Int {
            var end = minOf(bytes.size, maxLen)
            while (end > 0 && (bytes[end - 1].toInt() and 0b1100_0000) == 0b1000_0000) {
                end--
            }
            if (end > 0 && end < bytes.size && (bytes[end - 1].toInt() and 0xFF) >= 0b1100_0000) {
                end--
            }
            return end
        }

        private fun startsWith(bytes: ByteArray, prefix: ByteArray): Boolean =
            bytes.size >= prefix.size && prefix.indices.all { bytes[it] == prefix[it] }
    }
}
