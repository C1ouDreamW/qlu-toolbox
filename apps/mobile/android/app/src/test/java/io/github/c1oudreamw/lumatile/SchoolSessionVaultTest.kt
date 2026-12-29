package io.github.c1oudreamw.lumatile

import java.io.File
import java.net.URI
import java.nio.file.Files
import javax.crypto.KeyGenerator
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SchoolSessionVaultTest {
    private class FakeCookieStore(
        private val responses: Map<String, String> = emptyMap(),
    ) : CookieStoreAdapter {
        val written = mutableListOf<Pair<String, String>>()
        var flushCount = 0

        override fun getCookie(url: String): String? = responses[url]
        override fun setCookie(url: String, value: String) {
            written.add(url to value)
        }
        override fun flush() {
            flushCount++
        }
    }

    private fun testCrypto(): LocalCrypto {
        val key = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
        return LocalCrypto("io.github.c1oudreamw.lumatile.debug") { key }
    }

    private fun sampleCookie(
        domain: String,
        path: String,
        name: String,
        value: String,
        httpOnly: Boolean = true,
        isSession: Boolean = true,
        expiresAt: Long? = null,
    ) = StoredCookie(
        name = name,
        value = value,
        domain = domain,
        path = path,
        httpOnly = httpOnly,
        secure = true,
        sameSite = "lax",
        isSession = isSession,
        expiresAt = expiresAt,
        capturedAt = 1_700_000_000L,
    )

    @Test
    fun preservesDualJsessionIdAndRouteViaDifferentialExtractionAndInjection() {
        val now = 1_700_000_000L
        val existing = CookieJar(
            listOf(
                sampleCookie("jw.qlu.edu.cn", "/jwglxt", "JSESSIONID", "app-sid", httpOnly = true),
            ),
        )
        val store = FakeCookieStore(
            mapOf(
                "https://jw.qlu.edu.cn/" to "JSESSIONID=root-sid; route=node-1",
                "https://jw.qlu.edu.cn/jwglxt/" to "JSESSIONID=app-sid; JSESSIONID=root-sid; route=node-1",
                "https://jw.qlu.edu.cn/jwglxt/xtgl/" to "JSESSIONID=app-sid; JSESSIONID=root-sid; route=node-1; xtglToken=tk-9",
                "https://sso.qlu.edu.cn/" to "CASTGC=tgt-secret",
                "https://sso.qlu.edu.cn/login" to "CASTGC=tgt-secret; loginState=st-1",
            ),
        )

        val extracted = SchoolSessionVault.extractFromCookieStore(store, existing, now)
        val cookies = extracted.cookies()
        assertEquals(6, cookies.size)

        // 校验同名不同路径 JSESSIONID 与 route 均被保留且现有元数据得以继承
        val rootSid = cookies.first { it.domain == "jw.qlu.edu.cn" && it.path == "/" && it.name == "JSESSIONID" }
        val route = cookies.first { it.domain == "jw.qlu.edu.cn" && it.path == "/" && it.name == "route" }
        val appSid = cookies.first { it.domain == "jw.qlu.edu.cn" && it.path == "/jwglxt" && it.name == "JSESSIONID" }
        val xtgl = cookies.first { it.domain == "jw.qlu.edu.cn" && it.path == "/jwglxt/xtgl" && it.name == "xtglToken" }
        val castgc = cookies.first { it.domain == "sso.qlu.edu.cn" && it.path == "/" && it.name == "CASTGC" }
        val loginState = cookies.first { it.domain == "sso.qlu.edu.cn" && it.path == "/login" && it.name == "loginState" }
        assertEquals("root-sid", rootSid.value)
        assertTrue(rootSid.httpOnly)
        assertEquals("node-1", route.value)
        assertEquals("app-sid", appSid.value)
        assertTrue(appSid.httpOnly)
        assertEquals("tk-9", xtgl.value)
        assertEquals("tgt-secret", castgc.value)
        assertTrue(castgc.httpOnly)
        assertEquals("st-1", loginState.value)

        // 请求头严格按 path 长度降序排列（/jwglxt 在 / 之前）
        val header = extracted.cookieHeaderForUrl(
            URI.create("https://jw.qlu.edu.cn/jwglxt/kbcx/xskbcx_cxXsgrkb.html"),
            now,
        )
        assertEquals("JSESSIONID=app-sid; JSESSIONID=root-sid; route=node-1", header)
        assertFalse(header!!.contains("tgt-secret"))

        // 回注不写 Domain= 保持 host-only，并调用 flush()
        val injectStore = FakeCookieStore()
        SchoolSessionVault.injectIntoCookieStore(injectStore, extracted, now)
        assertEquals(1, injectStore.flushCount)
        assertEquals(6, injectStore.written.size)
        assertTrue(injectStore.written.any { it.first == "https://jw.qlu.edu.cn" && it.second.startsWith("JSESSIONID=app-sid; Path=/jwglxt; Secure; HttpOnly") })
        assertTrue(injectStore.written.any { it.first == "https://sso.qlu.edu.cn" && it.second.startsWith("CASTGC=tgt-secret; Path=/; Secure") })
        assertTrue(injectStore.written.none { it.second.contains("Domain=", ignoreCase = true) })

        // toString 严格脱敏，不得泄露 Cookie 值
        val text = extracted.toString()
        assertTrue(text.contains("[REDACTED"))
        assertFalse(text.contains("app-sid"))
        assertFalse(text.contains("tgt-secret"))
    }

    @Test
    fun rejectsForeignDomainsAndParsesSetCookieExpiry() {
        assertEquals("jw.qlu.edu.cn", normalizeAllowedDomain("jw.qlu.edu.cn"))
        assertEquals("sso.qlu.edu.cn", normalizeAllowedDomain(".sso.qlu.edu.cn"))
        for (bad in listOf(".qlu.edu.cn", "qlu.edu.cn", "evil.jw.qlu.edu.cn", "jw.qlu.edu.cn.evil.com", "example.com")) {
            assertEquals(null, normalizeAllowedDomain(bad))
        }

        val now = 1_700_000_000L
        val url = URI.create("https://jw.qlu.edu.cn/jwglxt/xtgl/login_slogin.html")
        val jar = CookieJar()
        jar.applySetCookieHeaders(
            url,
            listOf(
                "JSESSIONID=first; Path=/jwglxt; HttpOnly; Secure",
                "JSESSIONID=root; Path=/; HttpOnly",
                "route=sticky; Path=/; SameSite=Lax",
                "bad=leak; Domain=.qlu.edu.cn; Path=/",
                "cross=leak; Domain=sso.qlu.edu.cn; Path=/",
            ),
            now,
        )
        assertEquals(3, jar.cookies().size)

        jar.applySetCookieHeaders(
            url,
            listOf(
                "route=; Path=/; Max-Age=0",
                "JSESSIONID=deleted; Path=/; Expires=Thu, 01-Jan-1970 00:00:00 GMT",
            ),
            now,
        )
        assertEquals(1, jar.cookies().size)
        assertEquals("/jwglxt", jar.cookies()[0].path)
    }

    @Test
    fun encryptsVaultBacksUpCorruptionAndGuardsAgainstStaleEpochWrites() {
        val dir = Files.createTempDirectory("lumatile-vault-test-").toFile()
        try {
            val vaultFile = File(dir, SchoolSessionVault.VAULT_FILE)
            val vault = SchoolSessionVault(vaultFile, testCrypto())
            assertFalse(vault.hasUsableCookies())

            val initialEpoch = vault.currentEpoch()
            assertTrue(
                vault.mergeAndSaveIfEpoch(
                    listOf(
                        sampleCookie("jw.qlu.edu.cn", "/jwglxt", "JSESSIONID", "secret-sid-123"),
                        sampleCookie("sso.qlu.edu.cn", "/", "CASTGC", "secret-tgt-456"),
                    ),
                    initialEpoch,
                ),
            )
            assertTrue(vault.hasUsableCookies())
            val diskBytes = vaultFile.readBytes()
            assertTrue(LocalCrypto.isEncrypted(diskBytes))
            assertFalse(String(diskBytes, Charsets.ISO_8859_1).contains("secret-sid-123"))
            assertFalse(String(diskBytes, Charsets.ISO_8859_1).contains("secret-tgt-456"))

            // 清除后递增 vaultEpoch，旧任务不得将旧 Cookie 回写
            val newEpoch = vault.clear()
            assertTrue(newEpoch > initialEpoch)
            assertFalse(vaultFile.exists())
            assertFalse(
                vault.mergeAndSaveIfEpoch(
                    listOf(sampleCookie("jw.qlu.edu.cn", "/", "JSESSIONID", "stale-sid")),
                    initialEpoch,
                ),
            )
            assertFalse(vaultFile.exists())

            // 新 epoch 可正常写入
            assertTrue(
                vault.saveIfEpoch(
                    CookieJar(listOf(sampleCookie("jw.qlu.edu.cn", "/", "JSESSIONID", "fresh-sid"))),
                    newEpoch,
                ),
            )
            assertTrue(vault.hasUsableCookies())

            // 损坏/明文文件备份为 .broken 并返回空仓库
            vaultFile.writeText("plaintext-corrupted")
            assertTrue(vault.load().isEmpty())
            assertNotNull(dir.listFiles()?.firstOrNull { it.name.startsWith("${SchoolSessionVault.VAULT_FILE}.broken") })
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun selectsOnlySchoolOriginsForWebStorageCleanup() {
        val selected = SchoolSessionVault.selectSchoolStorageOrigins(
            listOf(
                "https://localhost",
                "http://localhost",
                "https://example.com",
                "https://jw.qlu.edu.cn/",
                "https://sso.qlu.edu.cn:443",
                "not a uri",
            ),
        )
        assertTrue("https://jw.qlu.edu.cn" in selected)
        assertTrue("https://sso.qlu.edu.cn" in selected)
        assertTrue("https://jw.qlu.edu.cn/" in selected)
        assertTrue("https://sso.qlu.edu.cn:443" in selected)
        assertFalse("https://localhost" in selected)
        assertFalse("http://localhost" in selected)
        assertFalse("https://example.com" in selected)
        assertFalse("not a uri" in selected)
    }
}
