package io.github.c1oudreamw.lumatile

import android.content.Context
import android.webkit.CookieManager
import android.webkit.WebStorage
import android.webkit.WebView
import java.io.File
import java.net.URI
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneOffset
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.concurrent.atomic.AtomicLong

internal interface CookieStoreAdapter {
    fun getCookie(url: String): String?
    fun setCookie(url: String, value: String)
    fun flush()
}

internal class AndroidCookieStoreAdapter(
    private val manager: CookieManager = CookieManager.getInstance(),
) : CookieStoreAdapter {
    override fun getCookie(url: String): String? = manager.getCookie(url)
    override fun setCookie(url: String, value: String) {
        manager.setCookie(url, value)
    }
    override fun flush() {
        manager.flush()
    }
}

/**
 * 单条教务/SSO Cookie。
 * `toString()` 严格屏蔽 `value`，防止日志或异常消息泄露登录凭据。
 */
internal data class StoredCookie(
    val name: String,
    val value: String,
    val domain: String,
    val path: String,
    val httpOnly: Boolean = false,
    val secure: Boolean = true,
    val sameSite: String? = null,
    val isSession: Boolean = true,
    val expiresAt: Long? = null,
    val capturedAt: Long = Instant.now().epochSecond,
) {
    fun key(): Triple<String, String, String> =
        Triple(domain.lowercase(Locale.ROOT), path, name)

    fun isExpired(nowSec: Long): Boolean =
        !isSession && expiresAt != null && expiresAt <= nowSec

    override fun toString(): String =
        "StoredCookie(name=$name, domain=$domain, path=$path, value=[REDACTED len=${value.length}], " +
            "httpOnly=$httpOnly, secure=$secure, isSession=$isSession, expiresAt=$expiresAt)"
}

/**
 * 按 `(domain, path, name)` 去重存储的教务 Cookie 容器，
 * 仅接受精确白名单域名 `jw.qlu.edu.cn` 与 `sso.qlu.edu.cn`。
 */
internal class CookieJar(
    initialCookies: List<StoredCookie> = emptyList(),
) {
    private val items = ArrayList<StoredCookie>()

    init {
        for (cookie in initialCookies) {
            upsert(cookie)
        }
    }

    fun cookies(): List<StoredCookie> = items.toList()

    fun isEmpty(): Boolean = items.isEmpty()

    fun copy(): CookieJar = CookieJar(items.toList())

    fun hasUsableCookies(nowSec: Long = Instant.now().epochSecond): Boolean =
        items.any { normalizeAllowedDomain(it.domain) != null && !it.isExpired(nowSec) }

    fun hasAcademicCookies(nowSec: Long = Instant.now().epochSecond): Boolean =
        items.any {
            normalizeAllowedDomain(it.domain) == SchoolSessionVault.ACADEMIC_DOMAIN &&
                !it.isExpired(nowSec)
        }

    fun upsert(cookie: StoredCookie): Boolean {
        val allowed = normalizeAllowedDomain(cookie.domain) ?: return false
        if (cookie.name.isEmpty()) return false
        val normalizedPath = if (cookie.path.isEmpty() || !cookie.path.startsWith('/')) "/" else cookie.path
        val normalized = cookie.copy(domain = allowed, path = normalizedPath)
        val targetKey = normalized.key()
        val index = items.indexOfFirst { it.key() == targetKey }
        if (index >= 0) items[index] = normalized else items.add(normalized)
        return true
    }

    fun remove(domain: String, path: String, name: String) {
        val key = Triple(domain.lowercase(Locale.ROOT), path, name)
        items.removeAll { it.key() == key }
    }

    fun pruneExpired(nowSec: Long) {
        items.removeAll { normalizeAllowedDomain(it.domain) == null || it.isExpired(nowSec) }
    }

    fun merge(incoming: Iterable<StoredCookie>, nowSec: Long = Instant.now().epochSecond) {
        pruneExpired(nowSec)
        val map = LinkedHashMap<Triple<String, String, String>, StoredCookie>()
        for (existing in items) {
            map[existing.key()] = existing
        }
        for (raw in incoming) {
            val allowed = normalizeAllowedDomain(raw.domain) ?: continue
            if (raw.name.isEmpty()) continue
            val normalizedPath = if (raw.path.isEmpty() || !raw.path.startsWith('/')) "/" else raw.path
            val normalized = raw.copy(domain = allowed, path = normalizedPath)
            if (normalized.isExpired(nowSec)) {
                map.remove(normalized.key())
            } else {
                map[normalized.key()] = normalized
            }
        }
        items.clear()
        items.addAll(map.values)
    }

    /**
     * 构造请求 URL 对应的 `Cookie` 请求头。
     * 按 path 长度降序、name 升序排列，确保 `/jwglxt` 的 `JSESSIONID` 始终排在 `/` 之前。
     */
    fun cookieHeaderForUrl(
        uri: URI,
        nowSec: Long = Instant.now().epochSecond,
        allowInsecureTest: Boolean = false,
        domainOverride: String? = null,
    ): String? {
        val effectiveDomain = domainOverride?.let(::normalizeAllowedDomain)
            ?: uri.host?.let(::normalizeAllowedDomain)
            ?: return null
        val isHttps = uri.scheme.equals("https", ignoreCase = true) || allowInsecureTest
        val requestPath = uri.rawPath?.takeIf { it.isNotEmpty() } ?: "/"
        val matched = items
            .filter { cookie ->
                cookie.domain == effectiveDomain &&
                    !cookie.isExpired(nowSec) &&
                    (!cookie.secure || isHttps) &&
                    pathMatches(requestPath, cookie.path)
            }
            .sortedWith(compareByDescending<StoredCookie> { it.path.length }.thenBy { it.name })
        if (matched.isEmpty()) return null
        return matched.joinToString("; ") { "${it.name}=${it.value}" }
    }

    /**
     * 解析响应中的多条 RFC 6265 `Set-Cookie` 头并覆盖更新仓库。
     */
    fun applySetCookieHeaders(
        requestUri: URI,
        headers: Iterable<String>,
        nowSec: Long = Instant.now().epochSecond,
        domainOverrideForTest: String? = null,
    ) {
        val requestDomain = domainOverrideForTest?.let(::normalizeAllowedDomain)
            ?: requestUri.host?.let(::normalizeAllowedDomain)
            ?: return
        val requestPath = requestUri.rawPath?.takeIf { it.isNotEmpty() } ?: "/"
        val allowCrossDomainForTest = domainOverrideForTest != null
        for (raw in headers) {
            when (val action = parseSetCookie(raw, requestDomain, requestPath, nowSec, allowCrossDomainForTest)) {
                is SetCookieAction.Set -> upsert(action.cookie)
                is SetCookieAction.Delete -> remove(action.domain, action.path, action.name)
                null -> Unit
            }
        }
    }

    fun toJson(): String {
        val payload = linkedMapOf<String, Any?>(
            "schemaVersion" to SchoolSessionVault.VAULT_SCHEMA_VERSION,
            "cookies" to items.map { cookie ->
                linkedMapOf<String, Any?>(
                    "name" to cookie.name,
                    "value" to cookie.value,
                    "domain" to cookie.domain,
                    "path" to cookie.path,
                    "httpOnly" to cookie.httpOnly,
                    "secure" to cookie.secure,
                    "sameSite" to cookie.sameSite,
                    "isSession" to cookie.isSession,
                    "expiresAt" to cookie.expiresAt,
                    "capturedAt" to cookie.capturedAt,
                )
            },
        )
        return JsonCodec.stringify(payload)
    }

    override fun toString(): String = "CookieJar(count=${items.size}, cookies=$items)"

    private sealed class SetCookieAction {
        data class Set(val cookie: StoredCookie) : SetCookieAction()
        data class Delete(val domain: String, val path: String, val name: String) : SetCookieAction()
    }

    companion object {
        private val TOMCAT_EXPIRES_FORMATTERS = listOf(
            DateTimeFormatter.RFC_1123_DATE_TIME,
            DateTimeFormatter.ofPattern("dd-MMM-yyyy HH:mm:ss 'GMT'", Locale.US),
            DateTimeFormatter.ofPattern("dd MMM yyyy HH:mm:ss 'GMT'", Locale.US),
            DateTimeFormatter.ofPattern("dd-MMM-yy HH:mm:ss 'GMT'", Locale.US),
        )

        fun fromJson(raw: String): CookieJar? {
            return try {
                val root = JsonCodec.parseObject(raw)
                if (JsonCodec.asIntOrNull(root["schemaVersion"]) != SchoolSessionVault.VAULT_SCHEMA_VERSION) {
                    return null
                }
                val list = JsonCodec.asList(root["cookies"]) ?: return null
                val jar = CookieJar()
                for (entry in list) {
                    val obj = JsonCodec.asMap(entry) ?: continue
                    val name = obj["name"] as? String ?: continue
                    val value = obj["value"] as? String ?: continue
                    val domain = obj["domain"] as? String ?: continue
                    val path = (obj["path"] as? String)?.takeIf { it.startsWith('/') } ?: "/"
                    jar.upsert(
                        StoredCookie(
                            name = name,
                            value = value,
                            domain = domain,
                            path = path,
                            httpOnly = JsonCodec.asBooleanOrNull(obj["httpOnly"]) ?: false,
                            secure = JsonCodec.asBooleanOrNull(obj["secure"]) ?: true,
                            sameSite = (obj["sameSite"] as? String)?.takeIf { it.isNotBlank() },
                            isSession = JsonCodec.asBooleanOrNull(obj["isSession"]) ?: true,
                            expiresAt = JsonCodec.asLongOrNull(obj["expiresAt"]),
                            capturedAt = JsonCodec.asLongOrNull(obj["capturedAt"]) ?: Instant.now().epochSecond,
                        ),
                    )
                }
                jar
            } catch (_: Exception) {
                null
            }
        }

        private fun parseSetCookie(
            raw: String,
            requestDomain: String,
            requestPath: String,
            nowSec: Long,
            allowTestDomainOverride: Boolean,
        ): SetCookieAction? {
            val parts = raw.split(';')
            if (parts.isEmpty()) return null
            val first = parts[0].trim()
            val eqIndex = first.indexOf('=')
            if (eqIndex <= 0) return null
            val name = first.substring(0, eqIndex).trim()
            val value = first.substring(eqIndex + 1).trim()
            if (name.isEmpty()) return null

            var domain = requestDomain
            var path = defaultCookiePath(requestPath)
            var httpOnly = false
            var secure = false
            var sameSite: String? = null
            var expiresAt: Long? = null
            var maxAge: Long? = null

            for (i in 1 until parts.size) {
                val attr = parts[i].trim()
                if (attr.isEmpty()) continue
                val sep = attr.indexOf('=')
                val attrName = (if (sep >= 0) attr.substring(0, sep) else attr).trim().lowercase(Locale.ROOT)
                val attrValue = if (sep >= 0) attr.substring(sep + 1).trim() else null
                when (attrName) {
                    "domain" -> {
                        if (!attrValue.isNullOrEmpty()) {
                            val allowed = normalizeAllowedDomain(attrValue) ?: return null
                            if (!allowTestDomainOverride && allowed != requestDomain) return null
                            domain = allowed
                        }
                    }
                    "path" -> {
                        if (!attrValue.isNullOrEmpty() && attrValue.startsWith('/')) {
                            path = attrValue
                        }
                    }
                    "httponly" -> httpOnly = true
                    "secure" -> secure = true
                    "samesite" -> {
                        if (!attrValue.isNullOrEmpty()) {
                            sameSite = attrValue.lowercase(Locale.ROOT)
                        }
                    }
                    "max-age" -> {
                        maxAge = attrValue?.toLongOrNull() ?: maxAge
                    }
                    "expires" -> {
                        if (!attrValue.isNullOrEmpty()) {
                            expiresAt = parseCookieExpires(attrValue) ?: expiresAt
                        }
                    }
                }
            }

            // RFC 6265：Max-Age 优先级高于 Expires。
            val isSession: Boolean
            val finalExpires: Long?
            if (maxAge != null) {
                if (maxAge <= 0L) return SetCookieAction.Delete(domain, path, name)
                isSession = false
                finalExpires = nowSec + maxAge
            } else if (expiresAt != null) {
                if (expiresAt <= nowSec) return SetCookieAction.Delete(domain, path, name)
                isSession = false
                finalExpires = expiresAt
            } else {
                isSession = true
                finalExpires = null
            }

            return SetCookieAction.Set(
                StoredCookie(
                    name = name,
                    value = value,
                    domain = domain,
                    path = path,
                    httpOnly = httpOnly,
                    secure = secure,
                    sameSite = sameSite,
                    isSession = isSession,
                    expiresAt = finalExpires,
                    capturedAt = nowSec,
                ),
            )
        }

        private fun parseCookieExpires(raw: String): Long? {
            val trimmed = raw.trim()
            runCatching { return ZonedDateTime.parse(trimmed, DateTimeFormatter.RFC_1123_DATE_TIME).toEpochSecond() }
            runCatching { return Instant.parse(trimmed).epochSecond }
            val withoutWeekday = if (',' in trimmed) trimmed.substringAfter(',').trim() else trimmed
            for (formatter in TOMCAT_EXPIRES_FORMATTERS.drop(1)) {
                runCatching {
                    val naive = LocalDateTime.parse(withoutWeekday, formatter)
                    return naive.toEpochSecond(ZoneOffset.UTC)
                }
            }
            return null
        }

        private fun defaultCookiePath(requestPath: String): String {
            if (requestPath.isEmpty() || !requestPath.startsWith('/') || requestPath == "/") return "/"
            val lastSlash = requestPath.lastIndexOf('/')
            return if (lastSlash <= 0) "/" else requestPath.substring(0, lastSlash)
        }

        internal fun pathMatches(requestPath: String, cookiePath: String): Boolean {
            if (cookiePath == "/" || requestPath == cookiePath) return true
            if (requestPath.startsWith(cookiePath)) {
                return cookiePath.endsWith('/') || requestPath[cookiePath.length] == '/'
            }
            return false
        }
    }
}

internal fun normalizeAllowedDomain(raw: String): String? {
    val trimmed = raw.trim().lowercase(Locale.ROOT)
    val bare = trimmed.removePrefix(".")
    return when (bare) {
        SchoolSessionVault.ACADEMIC_DOMAIN -> SchoolSessionVault.ACADEMIC_DOMAIN
        SchoolSessionVault.SSO_DOMAIN -> SchoolSessionVault.SSO_DOMAIN
        else -> null
    }
}

/**
 * 加密的教务/SSO 会话 Cookie 仓库，支持与 `CookieManager` 多路径差分双向同步及 `vaultEpoch` 并发防回写。
 */
internal class SchoolSessionVault internal constructor(
    val vaultFile: File,
    private val crypto: LocalCrypto,
) {
    private val epoch = AtomicLong(0L)
    private val lock = Any()

    fun currentEpoch(): Long = epoch.get()

    fun load(nowSec: Long = Instant.now().epochSecond): CookieJar = synchronized(lock) {
        if (!vaultFile.isFile) return CookieJar()
        val bytes = try {
            vaultFile.readBytes()
        } catch (_: Exception) {
            return CookieJar()
        }
        if (!LocalCrypto.isEncrypted(bytes)) {
            LocalCrypto.backupBroken(vaultFile)
            return CookieJar()
        }
        val plaintext = try {
            String(crypto.decrypt(VAULT_PURPOSE, bytes), Charsets.UTF_8)
        } catch (_: Exception) {
            LocalCrypto.backupBroken(vaultFile)
            return CookieJar()
        }
        val jar = CookieJar.fromJson(plaintext) ?: run {
            LocalCrypto.backupBroken(vaultFile)
            return CookieJar()
        }
        jar.pruneExpired(nowSec)
        jar
    }

    fun saveIfEpoch(
        jar: CookieJar,
        expectedEpoch: Long,
        nowSec: Long = Instant.now().epochSecond,
    ): Boolean {
        if (epoch.get() != expectedEpoch) return false
        synchronized(lock) {
            if (epoch.get() != expectedEpoch) return false
            val clean = jar.copy()
            clean.pruneExpired(nowSec)
            val encrypted = crypto.encrypt(VAULT_PURPOSE, clean.toJson().toByteArray(Charsets.UTF_8))
            if (epoch.get() != expectedEpoch) return false
            LocalCrypto.atomicWrite(vaultFile, encrypted)
            if (epoch.get() != expectedEpoch) {
                vaultFile.delete()
                return false
            }
            return true
        }
    }

    fun mergeAndSaveIfEpoch(
        incoming: Iterable<StoredCookie>,
        expectedEpoch: Long,
        nowSec: Long = Instant.now().epochSecond,
    ): Boolean {
        if (epoch.get() != expectedEpoch) return false
        synchronized(lock) {
            if (epoch.get() != expectedEpoch) return false
            val jar = load(nowSec)
            jar.merge(incoming, nowSec)
            return saveIfEpoch(jar, expectedEpoch, nowSec)
        }
    }

    fun hasUsableCookies(nowSec: Long = Instant.now().epochSecond): Boolean =
        load(nowSec).hasUsableCookies(nowSec)

    /**
     * 先递增 `vaultEpoch` 再删除密文文件，确保在途任务无法将旧 Cookie 回写。
     */
    fun clear(): Long {
        val nextEpoch = epoch.incrementAndGet()
        synchronized(lock) {
            if (vaultFile.exists()) {
                vaultFile.delete()
            }
        }
        return nextEpoch
    }

    fun extractFromCookieManager(
        manager: CookieManager = CookieManager.getInstance(),
        existing: CookieJar? = null,
        nowSec: Long = Instant.now().epochSecond,
    ): CookieJar = extractFromCookieStore(
        store = AndroidCookieStoreAdapter(manager),
        existing = existing ?: load(nowSec),
        nowSec = nowSec,
    )

    fun injectIntoCookieManager(
        manager: CookieManager = CookieManager.getInstance(),
        jar: CookieJar? = null,
        nowSec: Long = Instant.now().epochSecond,
    ) {
        val source = jar ?: load(nowSec)
        injectIntoCookieStore(AndroidCookieStoreAdapter(manager), source, nowSec)
    }

    companion object {
        const val ACADEMIC_DOMAIN = "jw.qlu.edu.cn"
        const val SSO_DOMAIN = "sso.qlu.edu.cn"
        const val VAULT_FILE = "school-session.vault"
        const val VAULT_PURPOSE = "school-session-vault"
        const val VAULT_SCHEMA_VERSION = 1

        private val ACADEMIC_PROBE_PATHS = listOf(
            "https://$ACADEMIC_DOMAIN/" to "/",
            "https://$ACADEMIC_DOMAIN/jwglxt/" to "/jwglxt",
            "https://$ACADEMIC_DOMAIN/jwglxt/xtgl/" to "/jwglxt/xtgl",
        )
        private val SSO_PROBE_PATHS = listOf(
            "https://$SSO_DOMAIN/" to "/",
            "https://$SSO_DOMAIN/login" to "/login",
        )

        @Volatile
        private var instance: SchoolSessionVault? = null

        fun get(context: Context): SchoolSessionVault = instance ?: synchronized(this) {
            instance ?: SchoolSessionVault(
                vaultFile = File(context.applicationContext.filesDir, VAULT_FILE),
                crypto = LocalCrypto.default(context.applicationContext),
            ).also { instance = it }
        }

        /**
         * 通过多路径 `(name, value)` 多重集差集从 `CookieManager` 还原每条 Cookie 的真实 Path，
         * 避免 `/` 与 `/jwglxt` 两个同名 `JSESSIONID` 相互覆盖。
         */
        internal fun extractFromCookieStore(
            store: CookieStoreAdapter,
            existing: CookieJar? = null,
            nowSec: Long = Instant.now().epochSecond,
        ): CookieJar {
            val result = CookieJar()
            val existingByKey = existing?.cookies()?.associateBy { it.key() }.orEmpty()
            extractDomainPaths(ACADEMIC_DOMAIN, ACADEMIC_PROBE_PATHS, store, existingByKey, result, nowSec)
            extractDomainPaths(SSO_DOMAIN, SSO_PROBE_PATHS, store, existingByKey, result, nowSec)
            return result
        }

        private fun extractDomainPaths(
            domain: String,
            probes: List<Pair<String, String>>,
            store: CookieStoreAdapter,
            existingByKey: Map<Triple<String, String, String>, StoredCookie>,
            output: CookieJar,
            nowSec: Long,
        ) {
            val seenCounts = HashMap<Pair<String, String>, Int>()
            for ((url, attributedPath) in probes) {
                val pairs = parseCookieHeaderPairs(store.getCookie(url))
                if (pairs.isEmpty()) continue
                val remainingFromParent = HashMap(seenCounts)
                val currentCounts = HashMap<Pair<String, String>, Int>()
                for (pair in pairs) {
                    currentCounts[pair] = (currentCounts[pair] ?: 0) + 1
                    val parentCount = remainingFromParent[pair] ?: 0
                    if (parentCount > 0) {
                        remainingFromParent[pair] = parentCount - 1
                        continue
                    }
                    val (name, value) = pair
                    val prev = existingByKey[Triple(domain, attributedPath, name)]
                    val cookie = if (prev != null && prev.value == value) {
                        prev.copy(capturedAt = nowSec)
                    } else {
                        // CookieManager.getCookie() 不返回 HttpOnly 属性；对敏感会话 Cookie 默认保持 HttpOnly 保护。
                        val defaultHttpOnly = name.equals("JSESSIONID", ignoreCase = true) ||
                            name.equals("CASTGC", ignoreCase = true)
                        StoredCookie(
                            name = name,
                            value = value,
                            domain = domain,
                            path = attributedPath,
                            httpOnly = defaultHttpOnly,
                            secure = true,
                            isSession = true,
                            capturedAt = nowSec,
                        )
                    }
                    output.upsert(cookie)
                }
                for ((pair, count) in currentCounts) {
                    val prevMax = seenCounts[pair] ?: 0
                    if (count > prevMax) seenCounts[pair] = count
                }
            }
        }

        /**
         * 按每条未过期 Cookie 拼装 RFC 6265 `Set-Cookie` 串回注到 `CookieManager`。
         * 不设置 `Domain=` 属性以保持 host-only，防止作用域放宽到 `.qlu.edu.cn`。
         */
        internal fun injectIntoCookieStore(
            store: CookieStoreAdapter,
            jar: CookieJar,
            nowSec: Long = Instant.now().epochSecond,
        ) {
            for (cookie in jar.cookies()) {
                val domain = normalizeAllowedDomain(cookie.domain) ?: continue
                if (cookie.isExpired(nowSec)) continue
                val header = buildString {
                    append(cookie.name)
                    append('=')
                    append(cookie.value)
                    append("; Path=")
                    append(cookie.path.ifEmpty { "/" })
                    append("; Secure")
                    if (cookie.httpOnly) {
                        append("; HttpOnly")
                    }
                    if (!cookie.sameSite.isNullOrBlank()) {
                        val normalized = cookie.sameSite.lowercase(Locale.ROOT)
                            .replaceFirstChar { it.uppercaseChar() }
                        append("; SameSite=")
                        append(normalized)
                    }
                    if (!cookie.isSession && cookie.expiresAt != null) {
                        val formatted = DateTimeFormatter.RFC_1123_DATE_TIME.format(
                            Instant.ofEpochSecond(cookie.expiresAt).atZone(ZoneOffset.UTC),
                        )
                        append("; Expires=")
                        append(formatted)
                    }
                }
                store.setCookie("https://$domain", header)
            }
            store.flush()
        }

        internal fun parseCookieHeaderPairs(raw: String?): List<Pair<String, String>> {
            if (raw.isNullOrBlank()) return emptyList()
            val pairs = ArrayList<Pair<String, String>>()
            for (part in raw.split(';')) {
                val trimmed = part.trim()
                if (trimmed.isEmpty()) continue
                val eq = trimmed.indexOf('=')
                if (eq <= 0) continue
                val name = trimmed.substring(0, eq).trim()
                val value = trimmed.substring(eq + 1).trim()
                if (name.isNotEmpty()) {
                    pairs.add(name to value)
                }
            }
            return pairs
        }

        /**
         * 仅筛选教务与 SSO 域名的 WebStorage origin，严禁误删主 Capacitor WebView（`https://localhost`）的 localStorage。
         */
        internal fun selectSchoolStorageOrigins(storedOrigins: Iterable<String>): Set<String> {
            val selected = linkedSetOf(
                "https://$ACADEMIC_DOMAIN",
                "https://$SSO_DOMAIN",
            )
            for (origin in storedOrigins) {
                val host = runCatching { URI.create(origin).host }.getOrNull() ?: continue
                if (normalizeAllowedDomain(host) != null) {
                    selected.add(origin)
                }
            }
            return selected
        }

        /**
         * 清理 WebView Cookie、教务/SSO 域 WebStorage 与可选缓存。必须在主线程调用或由内部切回调用方回调。
         */
        fun clearWebViewSession(webViewToClear: WebView? = null, onComplete: (() -> Unit)? = null) {
            val manager = CookieManager.getInstance()
            manager.removeAllCookies {
                manager.flush()
                val storage = WebStorage.getInstance()
                storage.getOrigins { origins ->
                    val stored = origins?.keys?.filterIsInstance<String>().orEmpty()
                    for (origin in selectSchoolStorageOrigins(stored)) {
                        storage.deleteOrigin(origin)
                    }
                    webViewToClear?.apply {
                        clearCache(true)
                        clearHistory()
                    }
                    onComplete?.invoke()
                }
            }
        }
    }
}
