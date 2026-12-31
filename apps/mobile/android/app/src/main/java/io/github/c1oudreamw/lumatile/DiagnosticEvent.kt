package io.github.c1oudreamw.lumatile

import java.io.IOException
import java.time.Instant
import java.time.format.DateTimeFormatterBuilder
import java.time.format.DateTimeParseException
import java.util.UUID

internal data class DiagnosticLine(val time: Instant, val trace: String, val important: Boolean, val json: String)
internal typealias SchoolDiagnostic = (String, String, String?, Int?, Long?) -> Unit

internal fun diagnosticDuration(startNanos: Long, nowNanos: Long = System.nanoTime()): Long =
    ((nowNanos - startNanos) / 1_000_000).coerceIn(0L, 86_400_000L)

internal fun schoolHttpError(status: Int): String = when (status) {
    901 -> "session_expired"
    429, 904 -> "rate_limited"
    else -> "http_error"
}

internal fun creditCollectionOutcome(warnings: Any?): String =
    if (JsonCodec.asList(warnings).isNullOrEmpty()) "succeeded" else "partial"

/** 导出结果只记一次。页面销毁不一定产生中断事件，后续另存操作仍可重试。 */
internal class GradeExportDiagnosticState {
    private var exportReported = false

    fun shouldRecord(type: String, stage: String): Boolean {
        val terminal = when (type) {
            "artifact_ready", "interrupted", "cancelled" -> true
            "error" -> stage == "failed"
            else -> false
        }
        if (!terminal) return true
        if (exportReported) return false
        exportReported = true
        return true
    }
}

internal object DiagnosticEvent {
    val ranges = setOf(1, 24, 72, 168)
    private val uuidPattern = Regex("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}")
    private val timestampPattern = Regex("[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\\.[0-9]{1,9})?Z")
    private val timestampFormat = DateTimeFormatterBuilder().appendInstant(3).toFormatter()
    private val levels = setOf("debug", "info", "warn", "error")
    private val modules = setOf("app", "session", "schedule", "grades", "credits", "gpa", "update", "config", "widget", "runtime")
    private val outcomes = setOf("started", "succeeded", "failed", "cancelled", "interrupted", "retry", "fallback", "partial", "exception")
    private val stages = setOf(
        "startup", "authentication", "renewal", "query", "navigate", "collect", "parse", "preview",
        "save", "export", "share", "calculate", "check", "download", "apply", "refresh", "render",
    )
    private val errors = setOf(
        "network_unavailable", "timeout", "http_error", "session_expired", "rate_limited", "permission_denied",
        "invalid_response", "empty_result", "parse_failed", "storage_full", "read_failed", "write_failed",
        "invalid_data", "unsupported_version", "integrity_failed", "unexpected",
    )
    private val channels = setOf("api", "webview")
    private val platforms = setOf("windows", "macos", "android")
    private val releaseChannels = setOf("debug", "alpha", "stable")
    private val runtimes = setOf("vue", "promise", "worker", "native")
    private val keys = setOf(
        "traceId", "level", "module", "event", "stage", "errorCode", "channel",
        "httpStatus", "durationMs", "retryCount", "environment",
    )
    private val environmentKeys = setOf("platform", "channel", "runtime")

    fun trace(): String = UUID.randomUUID().toString()

    fun record(
        trace: String, module: String, stage: String, outcome: String, code: String? = null,
        channel: String? = null, status: Int? = null, retry: Int? = null, runtime: String? = null,
        durationMs: Long? = null,
    ): Map<String, Any?> = buildMap {
        put("traceId", trace)
        put("module", module)
        put("stage", stage)
        put("event", outcome)
        put("level", when (outcome) {
            "failed", "exception" -> "error"
            "interrupted", "retry", "fallback", "partial" -> "warn"
            else -> "info"
        })
        if (code != null) put("errorCode", code)
        if (channel != null) put("channel", channel)
        if (status != null && (status in 100..599 || status == 901 || status == 904)) put("httpStatus", status)
        if (durationMs != null) put("durationMs", durationMs)
        if (retry != null) put("retryCount", retry)
        if (runtime != null) put("environment", mapOf("runtime" to runtime))
    }

    fun read(json: String): DiagnosticLine? {
        if (json.length > DIAGNOSTIC_LINE_BYTES) return null
        val map = try { JsonCodec.parseObject(json) } catch (_: IOException) { return null }
        val timestamp = map["timestamp"] as? String ?: return null
        if (!timestampPattern.matches(timestamp) || timestamp.startsWith("0000") ||
            timestamp.substring(11, 13) == "24" || timestamp.substring(17, 19) == "60") return null
        val time = try { Instant.parse(timestamp) } catch (_: DateTimeParseException) { return null }
        return encode(map - "timestamp", time, timestamp)
    }

    fun encode(fields: Map<String, Any?>, time: Instant): DiagnosticLine? =
        encode(fields, time, timestampFormat.format(time))

    private fun encode(fields: Map<String, Any?>, time: Instant, timestamp: String): DiagnosticLine? {
        val trace = fields["traceId"] as? String ?: return null
        val level = fields["level"]
        if (trace.length != 36 || !uuidPattern.matches(trace) || level !in levels ||
            fields["module"] !in modules || fields["event"] !in outcomes || fields.keys.any { it !in keys }) return null
        if (!allowed(fields["stage"], stages) || !allowed(fields["errorCode"], errors) ||
            !allowed(fields["channel"], channels) || !integer(fields["durationMs"], 0..86_400_000) ||
            !integer(fields["retryCount"], 0..20)) return null
        val status = fields["httpStatus"]
        if (!integer(status, 100..599) && !integer(status, 901..901) && !integer(status, 904..904)) return null
        fields["environment"]?.let {
            val env = JsonCodec.asMap(it) ?: return null
            if (env.keys.any { key -> key !in environmentKeys } || !allowed(env["platform"], platforms) ||
                !allowed(env["channel"], releaseChannels) || !allowed(env["runtime"], runtimes)) return null
        }
        val json = JsonCodec.stringify(fields + ("timestamp" to timestamp))
        return DiagnosticLine(time, trace, level == "error" || level == "warn", json)
    }

    private fun allowed(value: Any?, expected: Set<String>): Boolean = value == null || value in expected

    private fun integer(value: Any?, range: IntRange): Boolean = when (value) {
        null -> true
        is Int -> value in range
        is Long -> value in range.first.toLong()..range.last.toLong()
        else -> false
    }
}

internal const val DIAGNOSTIC_LINE_BYTES = 1024
