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
 * - 剥离 UTF-8 BOM、表单空格编码为 `+`（`queryModel.sortName= ` → `+`）
 * - 学分 `items` 裁剪个人身份字段，课表 `xsxx` 仅保留学年/学期元信息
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
            throw RequestError.Protocol("课表接口返回非 JSON 数据")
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
                throw RequestError.Transport("无法创建临时缓存目录")
            }
            val tempFile = File.createTempFile("grade-api-", ".xlsx", tempDir)
            var keepTemp = false
            try {
                tempFile.writeBytes(resp.body)
                val validation = try {
                    WorkbookValidator.validate(tempFile)
                } catch (error: IOException) {
                    throw RequestError.Protocol(error.message ?: "Excel 文件校验失败")
                }
                val desiredSemester = termNum.toString()
                if (desiredSemester !in validation.semesters) {
                    if (idx == 0) continue
                    throw RequestError.Protocol("导出的成绩文件学期与所选学期不一致")
                }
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
        val totalSteps = 5
        val warnings = ArrayList<String>()

        // ① 全量成绩
        onProgress(ProgressUpdate("grades", "正在拉取全部学期成绩…", 1, totalSteps))
        val gradesUrl = url(CREDIT_GRADES_PATH)
        val gradesBaseForm = encodeForm(
            listOf(
                "xnm" to "",
                "xqm" to "",
                "sfzgcj" to "",
                "kcbj" to "",
                "pkey" to "",
                "_search" to "false",
                "nd" to millisProvider().toString(),
                // application/x-www-form-urlencoded 中 '+' 表示空格，传 " " 生成 sortName=+ 而非 %2B。
                "queryModel.sortName" to " ",
                "queryModel.sortOrder" to "asc",
                "time" to "0",
            ),
        )
        val rawGrades = queryPaginated(gradesUrl, gradesBaseForm, onProgress, 1, totalSteps)

        var jgId = ""
        var njdmId = ""
        var zyhId = ""
        var latestXnm = ""
        val items = ArrayList<Map<String, Any?>>()
        val seen = HashSet<String>()

        for (item in rawGrades) {
            if (jgId.isEmpty()) jgId = JsonCodec.asTrimmedString(item["jg_id"])
            if (njdmId.isEmpty()) njdmId = JsonCodec.asTrimmedString(item["njdm_id"])
            if (zyhId.isEmpty()) zyhId = JsonCodec.asTrimmedString(item["zyh_id"])
            val xnmVal = JsonCodec.asTrimmedString(item["xnm"])
            if (xnmVal.length == 4 && xnmVal.all { it.isDigit() } && xnmVal > latestXnm) {
                latestXnm = xnmVal
            }
            if (JsonCodec.asTrimmedString(item["cjsfzf"]) == "是") continue
            val courseKey = JsonCodec.asTrimmedString(item["kch"] ?: item["kcmc"])
            val key = JsonCodec.stringify(
                listOf(courseKey, JsonCodec.asTrimmedString(item["xnm"]), JsonCodec.asTrimmedString(item["xqm"])),
            )
            if (seen.add(key)) {
                items.add(item)
            }
        }

        // ② 本人培养方案列表
        onProgress(ProgressUpdate("plan", "正在读取培养方案…", 2, totalSteps))
        var planHtml = ""
        val courseMap = LinkedHashMap<String, List<Map<String, String>>>()
        val planId = resolveStudentPlanId(jgId, njdmId, zyhId, onProgress, 2, totalSteps)

        // ③ 修读要求树 HTML + ④ 节点课程映射
        if (planId != null) {
            onProgress(ProgressUpdate("plan", "正在解析修读要求与官方课程映射…", 3, totalSteps))
            val reqUrl = url("$PLAN_REQ_PATH?jxzxjhxx_id=${encodeFormComponent(planId)}&gnmkdm=N153540&layout=default")
            try {
                val resp = requestWithRenew("GET", reqUrl, null, true, MAX_JSON_BYTES, onProgress, 3, totalSteps)
                planHtml = String(resp.body, Charsets.UTF_8).trimStart('\uFEFF').trim()
                val nodes = extractRequirementNodes(planHtml)
                onProgress(ProgressUpdate("plan", "正在读取官方课程映射（${nodes.size} 个模块）…", 4, totalSteps))
                val mapUrl = url(PLAN_NODE_COURSES_PATH)
                for ((nodeId, jdkcsx) in nodes) {
                    val body = encodeForm(listOf("xfyqjd_id" to nodeId, "jdkcsx" to jdkcsx))
                    try {
                        val courseResp = requestWithRenew("POST", mapUrl, body, true, MAX_JSON_BYTES, onProgress, 4, totalSteps)
                        val list = JsonCodec.parseArray(courseResp.body)
                        val mapped = list.mapNotNull { entry ->
                            val obj = JsonCodec.asMap(entry) ?: return@mapNotNull null
                            linkedMapOf(
                                "code" to JsonCodec.asTrimmedString(obj["KCH"]),
                                "name" to JsonCodec.asTrimmedString(obj["KCMC"]),
                            )
                        }
                        courseMap[nodeId] = mapped
                    } catch (error: RequestError.Cancelled) {
                        throw error
                    } catch (error: RequestError.SessionExpired) {
                        throw error
                    } catch (error: RequestError.RateLimited) {
                        throw error
                    } catch (error: RequestError.DisallowedRedirect) {
                        throw error
                    } catch (_: Exception) {
                        warnings.add("部分官方课程映射未读取到，对应课程使用关键词归类，请核对结果。")
                    }
                }
            } catch (error: RequestError.Cancelled) {
                throw error
            } catch (error: RequestError.SessionExpired) {
                throw error
            } catch (error: RequestError.RateLimited) {
                throw error
            } catch (error: RequestError.DisallowedRedirect) {
                throw error
            } catch (_: Exception) {
                warnings.add("培养方案读取失败，使用内置 24/25 级要求与已保存的调整值。")
            }
        } else {
            warnings.add("未定位到本人唯一培养方案，使用内置 24/25 级要求与已保存的调整值。")
        }

        // ⑤ 最新学年在修课程（xqm 留空一次拉全年）
        if (latestXnm.isNotEmpty()) {
            onProgress(ProgressUpdate("grades", "正在读取 $latestXnm 学年在修课程…", 5, totalSteps))
            val enrolledUrl = url(ENROLLED_COURSES_PATH)
            val enrolledForm = encodeForm(
                listOf(
                    "xnm" to latestXnm,
                    "xqm" to "",
                    "kkxy_id" to "",
                    "kclbdm" to "",
                    "kcxzmc" to "",
                    "kch" to "",
                    "kklxdm" to "",
                    "kkzt" to "1",
                    "jxbmc" to "",
                    "jsxx" to "",
                    "kcgsdm" to "",
                    "xdbj" to "",
                    "fxbj" to "",
                    "cxbj" to "",
                    "zxbj" to "",
                    "sfzbh_kcflsj" to "",
                    "cxlx" to "",
                    "zyfx_id" to "",
                    "xklc" to "",
                    "xkly" to "",
                    "_search" to "false",
                    "nd" to millisProvider().toString(),
                    "queryModel.sortName" to "xkbjmc,xnmc,xqmc,kkxymc,kch,jxbmc,xh ",
                    "queryModel.sortOrder" to "asc",
                    "time" to "0",
                ),
            )
            try {
                val enrolled = queryPaginated(enrolledUrl, enrolledForm, onProgress, 5, totalSteps)
                for (item in enrolled) {
                    val xnmRaw = JsonCodec.asTrimmedString(item["xnm"]).ifEmpty { latestXnm }
                    val key = JsonCodec.stringify(
                        listOf(
                            JsonCodec.asTrimmedString(item["kch"]),
                            xnmRaw,
                            JsonCodec.asTrimmedString(item["xqm"]),
                        ),
                    )
                    if (seen.add(key)) {
                        val row = LinkedHashMap<String, Any?>()
                        for (field in listOf("kch", "kcmc", "xf", "kclbmc", "kcxzmc", "xqm")) {
                            if (item.containsKey(field)) row[field] = item[field]
                        }
                        row["cj"] = ""
                        row["xnm"] = item["xnm"] ?: latestXnm
                        items.add(row)
                    }
                }
            } catch (error: RequestError.Cancelled) {
                throw error
            } catch (error: RequestError.SessionExpired) {
                throw error
            } catch (error: RequestError.RateLimited) {
                throw error
            } catch (error: RequestError.DisallowedRedirect) {
                throw error
            } catch (_: Exception) {
                warnings.add("部分在修课程读取失败，在修学分与选课建议可能不完整，请核对学校选课名单。")
            }
        }

        if (items.isEmpty()) {
            throw RequestError.Protocol("没有读取到任何成绩记录")
        }
        if (cancelHandle.isCancelled()) {
            throw RequestError.Cancelled
        }
        val sanitized = sanitizeCreditItems(items)
        ApiOutcome.Success(
            linkedMapOf<String, Any?>(
                "html" to planHtml,
                "course_map" to courseMap,
                "items" to sanitized,
                "warnings" to warnings.distinct(),
            ),
        )
    }

    private fun <T> execute(block: () -> ApiOutcome<T>): ApiOutcome<T> {
        return try {
            val outcome = block()
            persistJar()
            outcome
        } catch (_: RequestError.Cancelled) {
            ApiOutcome.Cancelled
        } catch (_: RequestError.SessionExpired) {
            ApiOutcome.NeedsLogin("本地登录态已失效，请在教务窗口登录后自动继续快速接口")
        } catch (_: RequestError.RateLimited) {
            ApiOutcome.FallbackToWebView("教务系统触发限流（HTTP 904），正在切换浏览器通道")
        } catch (_: RequestError.DisallowedRedirect) {
            ApiOutcome.Failed("检测到未授权的重定向，已拒绝发送登录凭据", "NAVIGATION_BLOCKED")
        } catch (error: RequestError.Transport) {
            ApiOutcome.Failed(error.message ?: "访问教务接口失败或超时，请检查校园网或 VPN", "NETWORK_ERROR")
        } catch (error: RequestError.Protocol) {
            ApiOutcome.FallbackToWebView("${error.message ?: "教务接口响应异常"}，正在切换浏览器通道")
        }
    }

    private fun persistJar() {
        val targetVault = vault ?: return
        if (keepLogin) {
            runCatching { targetVault.saveIfEpoch(jar, vaultEpoch, nowProvider()) }
        }
    }

    private fun resolveStudentPlanId(
        jgId: String,
        njdmId: String,
        zyhId: String,
        onProgress: (ProgressUpdate) -> Unit,
        step: Int,
        totalSteps: Int,
    ): String? {
        if (jgId.isEmpty() || njdmId.isEmpty() || zyhId.isEmpty()) {
            val pageUrl = url(PLAN_PAGE_PATH)
            try {
                requestWithRenew("GET", pageUrl, null, false, MAX_JSON_BYTES, onProgress, step, totalSteps)
            } catch (error: RequestError.Cancelled) {
                throw error
            } catch (error: RequestError.DisallowedRedirect) {
                throw error
            } catch (error: RequestError.SessionExpired) {
                throw error
            } catch (error: RequestError.RateLimited) {
                throw error
            } catch (_: Exception) {
                // 新生无三元组时仅做探测，失败则回退默认规则。
            }
            return null
        }
        val form = encodeForm(
            listOf(
                "jg_id" to jgId,
                "njdm_id" to njdmId,
                "zyh_id" to zyhId,
                "dlbs" to "",
                "currentPage_cx" to "1",
                "_search" to "false",
                "nd" to millisProvider().toString(),
                "queryModel.showCount" to "15",
                "queryModel.currentPage" to "1",
                "queryModel.sortName" to "",
                "queryModel.sortOrder" to "asc",
                "time" to "0",
            ),
        )
        val resp = requestWithRenew("POST", url(PLAN_QUERY_PATH), form, true, MAX_JSON_BYTES, onProgress, step, totalSteps)
        val data = try {
            JsonCodec.parseObject(resp.body)
        } catch (_: IOException) {
            return null
        }
        val list = JsonCodec.asList(data["items"]) ?: return null
        if (list.isEmpty()) return null
        val matching = list.mapNotNull(JsonCodec::asMap).filter { item ->
            val itemJg = JsonCodec.asTrimmedString(item["jg_id"])
            val itemNj = JsonCodec.asTrimmedString(item["njdm_id"])
            val itemZy = JsonCodec.asTrimmedString(item["zyh_id"])
            (itemJg.isEmpty() || itemJg == jgId) &&
                (itemNj.isEmpty() || itemNj == njdmId) &&
                (itemZy.isEmpty() || itemZy == zyhId)
        }
        if (matching.size != 1) return null
        return JsonCodec.asTrimmedString(matching[0]["jxzxjhxx_id"]).takeIf { it.isNotEmpty() }
    }

    private fun queryPaginated(
        targetUrl: URI,
        baseForm: String,
        onProgress: (ProgressUpdate) -> Unit,
        step: Int,
        totalSteps: Int,
    ): List<Map<String, Any?>> {
        val items = ArrayList<Map<String, Any?>>()
        for (page in 1..20) {
            val body = "$baseForm&queryModel.showCount=1000&queryModel.currentPage=$page"
            val resp = requestWithRenew("POST", targetUrl, body, true, MAX_JSON_BYTES, onProgress, step, totalSteps)
            val data = try {
                JsonCodec.parseObject(resp.body)
            } catch (_: IOException) {
                throw RequestError.Protocol("教务查询返回非 JSON 数据")
            }
            val totalResult = JsonCodec.asTrimmedString(data["totalResult"]).toLongOrNull()
            val totalPage = JsonCodec.asTrimmedString(data["totalPage"]).toLongOrNull()
            val rawItems = data["items"]
            if (page == 1 && rawItems == null && totalResult == 0L && totalPage == 0L) {
                return items
            }
            val pageItems = JsonCodec.asList(rawItems)
                ?: throw RequestError.Protocol("教务分页响应缺少 items 列表")
            for (entry in pageItems) {
                JsonCodec.asMap(entry)?.let(items::add)
            }
            val maxPage = totalPage ?: 0L
            if (pageItems.size < 1000 && maxPage <= page) return items
            if (maxPage > 0L && page >= maxPage) return items
        }
        throw RequestError.Protocol("教务记录分页过多，未生成不完整统计")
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
                    silentSsoRenew()
                } else {
                    throw error
                }
            }
        }
    }

    private fun classifyResponse(resp: ApiResponse) {
        if (resp.status == 901) throw RequestError.SessionExpired
        if (resp.status == 904) throw RequestError.RateLimited
        if (resp.status in REDIRECT_STATUSES) {
            val location = resp.firstHeader("location")
            if (!location.isNullOrEmpty()) {
                val target = resolveRedirect(resp.uri, location) ?: throw RequestError.DisallowedRedirect
                if (!origins.isAllowedUrl(target)) throw RequestError.DisallowedRedirect
                val path = target.rawPath.orEmpty()
                if (origins.isSsoUrl(target) || path.contains("login_slogin.html") || path.contains("/login")) {
                    throw RequestError.SessionExpired
                }
            }
            throw RequestError.Protocol("教务接口返回了意外的重定向")
        }
        if (resp.status == 200 && looksLikeLoginHtml(resp.body, resp.firstHeader("content-type"))) {
            throw RequestError.SessionExpired
        }
        if (resp.status !in 200..299) {
            throw RequestError.Protocol("教务接口返回 HTTP ${resp.status}")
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
            if (origins.isSsoUrl(resp.uri)) throw RequestError.SessionExpired
            if (
                origins.isAcademicUrl(resp.uri) &&
                resp.status == 200 &&
                !looksLikeLoginHtml(resp.body, resp.firstHeader("content-type"))
            ) {
                returnedToAcademic = true
                break
            }
            throw RequestError.SessionExpired
        }

        if (!returnedToAcademic) throw RequestError.SessionExpired

        val postResp = sendOnce("POST", url(SESSION_CHECK_POST_PATH), "", true, MAX_JSON_BYTES)
        if (postResp.status == 904) throw RequestError.RateLimited
        val valid = if (postResp.status == 200 && !looksLikeLoginHtml(postResp.body, postResp.firstHeader("content-type"))) {
            true
        } else {
            val getResp = sendOnce("GET", url(SESSION_CHECK_GET_PATH), null, false, MAX_JSON_BYTES)
            if (getResp.status == 904) throw RequestError.RateLimited
            getResp.status == 200 && !looksLikeLoginHtml(getResp.body, getResp.firstHeader("content-type"))
        }
        if (!valid) throw RequestError.SessionExpired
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
        } catch (_: IOException) {
            if (cancelHandle.isCancelled()) throw RequestError.Cancelled
            throw RequestError.Transport("访问教务接口失败或超时，请检查校园网或 VPN")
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

    private sealed class RequestError(message: String? = null) : Exception(message) {
        data object SessionExpired : RequestError()
        data object RateLimited : RequestError()
        data object DisallowedRedirect : RequestError()
        data object Cancelled : RequestError()
        class Transport(message: String) : RequestError(message)
        class Protocol(message: String) : RequestError(message)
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
        private const val CREDIT_GRADES_PATH = "/jwglxt/cjcx/cjcx_cxXsgrcj.html?doType=query&gnmkdm=N305005"
        private const val PLAN_QUERY_PATH = "/jwglxt/jxzxjhgl/jxzxjhck_cxJxzxjhckIndex.html?doType=query&gnmkdm=N153540"
        private const val PLAN_PAGE_PATH = "/jwglxt/jxzxjhgl/jxzxjhck_cxJxzxjhckIndex.html?gnmkdm=N153540&layout=default"
        private const val PLAN_REQ_PATH = "/jwglxt/jxzxjhgl/jxzxjhck_cxJxzxjhxdyqIndex.html"
        private const val PLAN_NODE_COURSES_PATH = "/jwglxt/jxzxjhgl/jxzxjhxfyq_cxJxzxjhxfyqKcxx.html?gnmkdm=N153540"
        private const val ENROLLED_COURSES_PATH = "/jwglxt/xkcx/xkmdcx_cxXkmdcxIndex.html?doType=query&gnmkdm=N255010"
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
        internal val ALLOWED_GRADE_FIELDS = listOf(
            "kch",
            "kcbh",
            "kcmc",
            "xf",
            "cj",
            "zcjmc",
            "xmcj",
            "cjsfzf",
            "kclbmc",
            "kcflmc",
            "kcbdlbmc",
            "kcxzmc",
            "kclb",
            "kcfl",
            "kcxz",
            "kclbdm",
            "xnm",
            "xnmmc",
            "xqm",
            "xqmmc",
        )

        private val LI_REGEX = Regex("li id='li([0-9A-Fa-f]{32})'")
        private val TITLE_REGEX = Regex("id='p[0-9A-Fa-f]{32}'\\s+yqzdxf='[\\d.]+'\\s*>([^<]*)")
        private val JDKCSX_REGEX = Regex("class='more' jdkcsx='([^']*)'")

        /**
         * 裁剪学分成绩快照，仅保留学分统计必需的 20 个字段，移除学号、姓名、班级、院系 ID 等个人身份字段。
         * 纯接口与 WebView 两条通道共用。
         */
        fun sanitizeCreditItems(rawItems: List<Map<String, Any?>>): List<Map<String, Any?>> =
            rawItems.map { item ->
                val clean = LinkedHashMap<String, Any?>()
                for (field in ALLOWED_GRADE_FIELDS) {
                    if (item.containsKey(field)) {
                        clean[field] = item[field]
                    }
                }
                clean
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

        internal fun extractRequirementNodes(html: String): List<Pair<String, String>> {
            val matches = LI_REGEX.findAll(html).toList()
            val seen = HashSet<String>()
            val nodes = ArrayList<Pair<String, String>>()
            for ((index, match) in matches.withIndex()) {
                val nodeId = match.groupValues[1]
                if (nodeId.isEmpty() || !seen.add(nodeId)) continue
                val start = match.range.first
                val end = matches.getOrNull(index + 1)?.range?.first ?: minOf(html.length, start + 6000)
                if (end <= start) continue
                val chunk = html.substring(start, end)
                val title = TITLE_REGEX.find(chunk)?.groupValues?.get(1).orEmpty()
                if (
                    !(title.contains("思想政治理论") ||
                        title.contains("安全教育") ||
                        title.contains("艺术体育") ||
                        title.contains("四史") ||
                        title.contains("文化"))
                ) {
                    continue
                }
                val jdkcsx = JDKCSX_REGEX.find(chunk)?.groupValues?.get(1) ?: "1"
                nodes.add(nodeId to jdkcsx)
            }
            return nodes
        }

        private fun startsWith(bytes: ByteArray, prefix: ByteArray): Boolean =
            bytes.size >= prefix.size && prefix.indices.all { bytes[it] == prefix[it] }
    }
}
