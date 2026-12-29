package io.github.c1oudreamw.lumatile

import java.io.IOException

/**
 * 零依赖纯 Kotlin RFC 8259 JSON 编解码器。
 * 用于避免纯 JVM 单元测试依赖 android.jar 中未实现的 org.json stub，
 * 同时统一处理 UTF-8 BOM 剥离与严格的尾随字符校验。
 */
internal object JsonCodec {
    private const val MAX_DEPTH = 128

    fun parse(bytes: ByteArray): Any? {
        val offset = if (
            bytes.size >= 3 &&
            bytes[0] == 0xEF.toByte() &&
            bytes[1] == 0xBB.toByte() &&
            bytes[2] == 0xBF.toByte()
        ) 3 else 0
        return parse(String(bytes, offset, bytes.size - offset, Charsets.UTF_8))
    }

    fun parse(text: String): Any? {
        val source = if (text.startsWith('\uFEFF')) text.substring(1) else text
        val parser = Parser(source)
        val value = parser.parseValue(0)
        parser.skipWhitespace()
        if (!parser.isAtEnd()) {
            throw IOException("JSON 包含无效的尾随字符")
        }
        return value
    }

    fun parseObject(bytes: ByteArray): Map<String, Any?> =
        asMap(parse(bytes)) ?: throw IOException("JSON 根节点必须是对象")

    fun parseObject(text: String): Map<String, Any?> =
        asMap(parse(text)) ?: throw IOException("JSON 根节点必须是对象")

    fun parseArray(bytes: ByteArray): List<Any?> =
        asList(parse(bytes)) ?: throw IOException("JSON 根节点必须是数组")

    fun parseArray(text: String): List<Any?> =
        asList(parse(text)) ?: throw IOException("JSON 根节点必须是数组")

    fun stringify(value: Any?): String {
        val out = StringBuilder()
        writeValue(out, value, 0)
        return out.toString()
    }

    fun asTrimmedString(value: Any?): String = when (value) {
        is String -> value.trimStart('\uFEFF').trim()
        is Number -> value.toString()
        is Boolean -> value.toString()
        else -> ""
    }

    @Suppress("UNCHECKED_CAST")
    fun asMap(value: Any?): Map<String, Any?>? = value as? Map<String, Any?>

    @Suppress("UNCHECKED_CAST")
    fun asList(value: Any?): List<Any?>? = value as? List<Any?>

    fun asIntOrNull(value: Any?): Int? = when (value) {
        is Int -> value
        is Long -> if (value in Int.MIN_VALUE..Int.MAX_VALUE) value.toInt() else null
        is Double -> if (value.isFinite() && value % 1.0 == 0.0) value.toInt() else null
        is Number -> value.toInt()
        is String -> asTrimmedString(value).toIntOrNull()
        else -> null
    }

    fun asLongOrNull(value: Any?): Long? = when (value) {
        is Long -> value
        is Int -> value.toLong()
        is Double -> if (value.isFinite() && value % 1.0 == 0.0) value.toLong() else null
        is Number -> value.toLong()
        is String -> asTrimmedString(value).toLongOrNull()
        else -> null
    }

    fun asBooleanOrNull(value: Any?): Boolean? = when (value) {
        is Boolean -> value
        is String -> when (asTrimmedString(value).lowercase()) {
            "true" -> true
            "false" -> false
            else -> null
        }
        else -> null
    }

    private fun writeValue(out: StringBuilder, value: Any?, depth: Int) {
        if (depth > MAX_DEPTH) throw IOException("JSON 嵌套层级过深")
        when (value) {
            null -> out.append("null")
            is Boolean -> out.append(if (value) "true" else "false")
            is Int, is Long, is Short, is Byte -> out.append(value.toString())
            is Double -> {
                if (!value.isFinite()) out.append("null")
                else out.append(value.toString())
            }
            is Float -> {
                if (!value.isFinite()) out.append("null")
                else out.append(value.toString())
            }
            is Number -> out.append(value.toString())
            is String -> writeString(out, value)
            is Map<*, *> -> {
                out.append('{')
                var first = true
                for ((k, v) in value) {
                    if (!first) out.append(',')
                    first = false
                    writeString(out, k?.toString() ?: "")
                    out.append(':')
                    writeValue(out, v, depth + 1)
                }
                out.append('}')
            }
            is Iterable<*> -> {
                out.append('[')
                var first = true
                for (item in value) {
                    if (!first) out.append(',')
                    first = false
                    writeValue(out, item, depth + 1)
                }
                out.append(']')
            }
            is Array<*> -> {
                out.append('[')
                for (i in value.indices) {
                    if (i > 0) out.append(',')
                    writeValue(out, value[i], depth + 1)
                }
                out.append(']')
            }
            else -> writeString(out, value.toString())
        }
    }

    private fun writeString(out: StringBuilder, text: String) {
        out.append('"')
        for (ch in text) {
            when (ch) {
                '"' -> out.append("\\\"")
                '\\' -> out.append("\\\\")
                '\b' -> out.append("\\b")
                '\u000C' -> out.append("\\f")
                '\n' -> out.append("\\n")
                '\r' -> out.append("\\r")
                '\t' -> out.append("\\t")
                else -> {
                    if (ch.code < 0x20) {
                        out.append("\\u")
                        out.append(ch.code.toString(16).padStart(4, '0'))
                    } else {
                        out.append(ch)
                    }
                }
            }
        }
        out.append('"')
    }

    private class Parser(private val src: String) {
        private var pos = 0

        fun isAtEnd(): Boolean = pos >= src.length

        fun skipWhitespace() {
            while (pos < src.length) {
                when (src[pos]) {
                    ' ', '\t', '\r', '\n' -> pos++
                    else -> return
                }
            }
        }

        fun parseValue(depth: Int): Any? {
            if (depth > MAX_DEPTH) throw IOException("JSON 嵌套层级过深")
            skipWhitespace()
            if (isAtEnd()) throw IOException("JSON 意外结束")
            return when (src[pos]) {
                '{' -> parseObject(depth + 1)
                '[' -> parseArray(depth + 1)
                '"' -> parseString()
                't' -> expectLiteral("true", true)
                'f' -> expectLiteral("false", false)
                'n' -> expectLiteral("null", null)
                '-', in '0'..'9' -> parseNumber()
                else -> throw IOException("JSON 包含非法字符")
            }
        }

        private fun parseObject(depth: Int): Map<String, Any?> {
            pos++ // '{'
            val map = LinkedHashMap<String, Any?>()
            skipWhitespace()
            if (!isAtEnd() && src[pos] == '}') {
                pos++
                return map
            }
            while (true) {
                skipWhitespace()
                if (isAtEnd() || src[pos] != '"') throw IOException("JSON 对象键必须是字符串")
                val key = parseString()
                skipWhitespace()
                if (isAtEnd() || src[pos] != ':') throw IOException("JSON 对象缺少冒号")
                pos++
                map[key] = parseValue(depth)
                skipWhitespace()
                if (isAtEnd()) throw IOException("JSON 对象未闭合")
                when (src[pos]) {
                    ',' -> pos++
                    '}' -> {
                        pos++
                        return map
                    }
                    else -> throw IOException("JSON 对象分隔符无效")
                }
            }
        }

        private fun parseArray(depth: Int): List<Any?> {
            pos++ // '['
            val list = ArrayList<Any?>()
            skipWhitespace()
            if (!isAtEnd() && src[pos] == ']') {
                pos++
                return list
            }
            while (true) {
                list.add(parseValue(depth))
                skipWhitespace()
                if (isAtEnd()) throw IOException("JSON 数组未闭合")
                when (src[pos]) {
                    ',' -> pos++
                    ']' -> {
                        pos++
                        return list
                    }
                    else -> throw IOException("JSON 数组分隔符无效")
                }
            }
        }

        private fun parseString(): String {
            pos++ // '"'
            val out = StringBuilder()
            while (pos < src.length) {
                val ch = src[pos++]
                when {
                    ch == '"' -> return out.toString()
                    ch == '\\' -> {
                        if (pos >= src.length) throw IOException("JSON 转义序列未闭合")
                        when (val esc = src[pos++]) {
                            '"', '\\', '/' -> out.append(esc)
                            'b' -> out.append('\b')
                            'f' -> out.append('\u000C')
                            'n' -> out.append('\n')
                            'r' -> out.append('\r')
                            't' -> out.append('\t')
                            'u' -> {
                                if (pos + 4 > src.length) throw IOException("JSON Unicode 转义长度不足")
                                val hex = src.substring(pos, pos + 4)
                                pos += 4
                                val code = hex.toIntOrNull(16) ?: throw IOException("JSON Unicode 转义无效")
                                out.append(code.toChar())
                            }
                            else -> throw IOException("JSON 包含不支持的转义字符")
                        }
                    }
                    ch.code < 0x20 -> throw IOException("JSON 字符串包含未转义控制字符")
                    else -> out.append(ch)
                }
            }
            throw IOException("JSON 字符串未闭合")
        }

        private fun parseNumber(): Number {
            val start = pos
            if (src[pos] == '-') pos++
            if (isAtEnd()) throw IOException("JSON 数字格式无效")
            if (src[pos] == '0') {
                pos++
            } else if (src[pos] in '1'..'9') {
                while (pos < src.length && src[pos] in '0'..'9') pos++
            } else {
                throw IOException("JSON 数字格式无效")
            }
            var isFloating = false
            if (pos < src.length && src[pos] == '.') {
                isFloating = true
                pos++
                if (isAtEnd() || src[pos] !in '0'..'9') throw IOException("JSON 小数格式无效")
                while (pos < src.length && src[pos] in '0'..'9') pos++
            }
            if (pos < src.length && (src[pos] == 'e' || src[pos] == 'E')) {
                isFloating = true
                pos++
                if (pos < src.length && (src[pos] == '+' || src[pos] == '-')) pos++
                if (isAtEnd() || src[pos] !in '0'..'9') throw IOException("JSON 指数格式无效")
                while (pos < src.length && src[pos] in '0'..'9') pos++
            }
            val token = src.substring(start, pos)
            return if (isFloating) {
                token.toDoubleOrNull()?.takeIf { it.isFinite() } ?: throw IOException("JSON 浮点数溢出")
            } else {
                token.toLongOrNull() ?: token.toDoubleOrNull()?.takeIf { it.isFinite() }
                    ?: throw IOException("JSON 数字溢出")
            }
        }

        private fun <T> expectLiteral(literal: String, value: T): T {
            if (!src.startsWith(literal, pos)) throw IOException("JSON 字面量无效")
            pos += literal.length
            return value
        }
    }
}
