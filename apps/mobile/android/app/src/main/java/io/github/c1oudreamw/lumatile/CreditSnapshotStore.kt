package io.github.c1oudreamw.lumatile

import android.content.Context
import java.io.File
import java.io.IOException
import kotlin.math.roundToLong

/**
 * 学业进度 v2（N105515）本地加密快照存储。
 * 复用 `LocalCrypto`（AES-256-GCM + AAD 绑定 `applicationId:academic-progress-v2`），
 * 落盘前执行二次结构校验与白名单裁剪，损坏密文自动备份为 `.broken` 并安全回退为空。
 */
internal class CreditSnapshotStore(
    private val file: File,
    private val crypto: LocalCrypto,
) {
    fun save(raw: Map<String, Any?>): Map<String, Any?> {
        val clean = sanitizeCapture(raw)
        val plaintext = JsonCodec.stringify(clean).toByteArray(Charsets.UTF_8)
        val encrypted = crypto.encrypt(PURPOSE, plaintext)
        LocalCrypto.atomicWrite(file, encrypted)
        return clean
    }

    fun load(): Map<String, Any?>? {
        if (!file.exists()) return null
        return try {
            val bytes = file.readBytes()
            if (!LocalCrypto.isEncrypted(bytes)) {
                throw IOException("学业快照未加密或格式无效")
            }
            val plaintext = crypto.decrypt(PURPOSE, bytes)
            val parsed = JsonCodec.parseObject(plaintext)
            sanitizeCapture(parsed)
        } catch (_: Exception) {
            LocalCrypto.backupBroken(file)
            null
        }
    }

    fun clear() {
        if (file.exists()) {
            file.delete()
        }
    }

    companion object {
        const val FILE_NAME = "academic-progress-v2.vault"
        const val PURPOSE = "academic-progress-v2"

        private val SUMMARY_COUNT_KEYS = listOf(
            "planTotal",
            "planPassed",
            "planFailed",
            "planUntaken",
            "planInProgress",
            "outsidePassed",
            "outsideFailed",
        )
        private val COURSE_TEXT_FIELDS = listOf(
            "hours",
            "statusCode",
            "score",
            "maxScore",
            "makeupScore",
            "retakeScore",
            "gradePoint",
            "termYear",
            "termSemester",
            "nature",
            "category",
            "groupName",
            "inPlan",
            "suggestedYear",
            "suggestedSemester",
        )
        private val INNOVATION_TEXT_FIELDS = listOf(
            "statusCode",
            "score",
            "termYear",
            "termSemester",
            "category",
            "note",
        )

        @Volatile
        private var instance: CreditSnapshotStore? = null

        fun default(context: Context): CreditSnapshotStore = instance ?: synchronized(this) {
            instance ?: CreditSnapshotStore(
                File(context.applicationContext.filesDir, FILE_NAME),
                LocalCrypto.default(context.applicationContext),
            ).also { instance = it }
        }

        private fun roundCredit(value: Double): Double = (value * 100.0).roundToLong() / 100.0

        private fun parseNonNegCredit(raw: Any?): Double {
            val parsed = parseOptCredit(raw)
            return parsed ?: 0.0
        }

        private fun parseOptCredit(raw: Any?): Double? = when (raw) {
            null -> null
            is Number -> raw.toDouble().takeIf { it.isFinite() && it >= 0.0 }?.let(::roundCredit)
            is String -> {
                val trimmed = raw.trimStart('\uFEFF').trim()
                if (trimmed.isNotEmpty() && trimmed.all { it.isDigit() || it == '.' }) {
                    trimmed.toDoubleOrNull()?.takeIf { it.isFinite() && it >= 0.0 }?.let(::roundCredit)
                } else {
                    null
                }
            }
            else -> null
        }

        private fun parseOptNonNegLong(raw: Any?): Long? = when (raw) {
            is Number -> {
                val v = raw.toDouble()
                if (v.isFinite() && v >= 0.0) v.toLong() else null
            }
            is String -> raw.trim().toLongOrNull()?.takeIf { it >= 0L }
            else -> null
        }

        private fun sanitizeCourse(raw: Any?): Map<String, Any?>? {
            val obj = JsonCodec.asMap(raw) ?: return null
            val code = JsonCodec.asTrimmedString(obj["code"])
            val name = JsonCodec.asTrimmedString(obj["name"])
            if (code.isEmpty() && name.isEmpty()) return null
            val clean = LinkedHashMap<String, Any?>()
            clean["code"] = code
            clean["name"] = if (name.isEmpty()) code else name
            clean["credit"] = parseNonNegCredit(obj["credit"])
            for (field in COURSE_TEXT_FIELDS) {
                clean[field] = JsonCodec.asTrimmedString(obj[field])
            }
            return clean
        }

        private fun sanitizeInnovation(raw: Any?): Map<String, Any?>? {
            val obj = JsonCodec.asMap(raw) ?: return null
            val code = JsonCodec.asTrimmedString(obj["code"])
            val name = JsonCodec.asTrimmedString(obj["name"])
            if (code.isEmpty() && name.isEmpty()) return null
            val clean = LinkedHashMap<String, Any?>()
            clean["code"] = code
            clean["name"] = if (name.isEmpty()) code else name
            clean["credit"] = parseNonNegCredit(obj["credit"])
            for (field in INNOVATION_TEXT_FIELDS) {
                clean[field] = JsonCodec.asTrimmedString(obj[field])
            }
            return clean
        }

        /**
         * 二次结构校验与白名单脱敏：确保仅保留 v2 契约白名单字段，剥离原始 HTML 与个人身份信息。
         */
        fun sanitizeCapture(raw: Map<String, Any?>): Map<String, Any?> {
            val version = JsonCodec.asLongOrNull(raw["schemaVersion"])
            if (version != 2L) {
                throw IOException("不支持的学业进度数据版本")
            }
            val rawNodes = JsonCodec.asList(raw["nodes"])
                ?: throw IOException("培养方案树缺失")
            if (rawNodes.isEmpty()) {
                throw IOException("培养方案树为空")
            }

            val seenIds = HashSet<String>()
            val nodes = ArrayList<Map<String, Any?>>(rawNodes.size)
            for (entry in rawNodes) {
                val node = JsonCodec.asMap(entry) ?: continue
                val id = JsonCodec.asTrimmedString(node["id"])
                if (id.isEmpty() || id == "qtkcxfyq" || id == "cxcyqkxfyq" || !seenIds.add(id)) {
                    continue
                }
                val parentRaw = JsonCodec.asTrimmedString(node["parentId"])
                val parentId = if (
                    parentRaw.isEmpty() ||
                    parentRaw == id ||
                    parentRaw == "qtkcxfyq" ||
                    parentRaw == "cxcyqkxfyq"
                ) null else parentRaw
                val label = JsonCodec.asTrimmedString(node["label"]).ifEmpty { "未命名模块" }
                val groups = ArrayList<String>()
                JsonCodec.asList(node["courseGroups"])?.forEach { item ->
                    val text = JsonCodec.asTrimmedString(item)
                    if (text.isNotEmpty() && text !in groups) groups.add(text)
                }
                val courses = JsonCodec.asList(node["courses"])?.mapNotNull(::sanitizeCourse) ?: emptyList()
                val cleanNode = LinkedHashMap<String, Any?>()
                cleanNode["id"] = id
                cleanNode["parentId"] = parentId
                cleanNode["label"] = label
                cleanNode["relationCode"] = JsonCodec.asTrimmedString(node["relationCode"])
                cleanNode["courseAttr"] = JsonCodec.asTrimmedString(node["courseAttr"])
                cleanNode["isLeaf"] = node["isLeaf"] == true
                cleanNode["requiredCredits"] = parseOptCredit(node["requiredCredits"])
                cleanNode["earnedCredits"] = parseOptCredit(node["earnedCredits"])
                cleanNode["passedFlag"] = node["passedFlag"] as? Boolean
                cleanNode["courseGroups"] = groups
                cleanNode["courses"] = courses
                nodes.add(cleanNode)
            }
            if (nodes.isEmpty()) {
                throw IOException("未解析到有效的培养方案节点")
            }

            val outsideCourses = JsonCodec.asList(raw["outsideCourses"])?.mapNotNull(::sanitizeCourse) ?: emptyList()
            val innovationItems = JsonCodec.asList(raw["innovationItems"])?.mapNotNull(::sanitizeInnovation) ?: emptyList()
            val warnings = ArrayList<String>()
            JsonCodec.asList(raw["warnings"])?.forEach { item ->
                val text = JsonCodec.asTrimmedString(item)
                if (text.isNotEmpty() && text !in warnings) warnings.add(text)
            }

            val clean = LinkedHashMap<String, Any?>()
            clean["schemaVersion"] = 2
            clean["generatedAt"] = JsonCodec.asTrimmedString(raw["generatedAt"])
            clean["capturedAt"] = JsonCodec.asTrimmedString(raw["capturedAt"])
            JsonCodec.asMap(raw["summaryCounts"])?.let { summary ->
                val cleanSummary = LinkedHashMap<String, Long>()
                for (key in SUMMARY_COUNT_KEYS) {
                    parseOptNonNegLong(summary[key])?.let { cleanSummary[key] = it }
                }
                if (cleanSummary.isNotEmpty()) {
                    clean["summaryCounts"] = cleanSummary
                }
            }
            clean["nodes"] = nodes
            clean["outsideCourses"] = outsideCourses
            clean["innovationItems"] = innovationItems
            clean["warnings"] = warnings
            return clean
        }
    }
}
