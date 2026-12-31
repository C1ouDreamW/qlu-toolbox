package io.github.c1oudreamw.lumatile

import java.io.ByteArrayOutputStream
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import javax.crypto.KeyGenerator
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SchoolApiClientTest {
    private data class RecordedRequest(
        val method: String,
        val target: String,
        val headers: Map<String, String>,
        val body: String,
    )

    private class MockServer(
        private val handler: (RecordedRequest) -> MockResponse,
    ) : AutoCloseable {
        val recorded = mutableListOf<RecordedRequest>()
        private val closed = AtomicBoolean(false)
        private val pool = Executors.newCachedThreadPool()
        private val server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        val origin: String get() = "http://127.0.0.1:${server.localPort}"

        init {
            pool.execute {
                while (!closed.get()) {
                    val socket = try {
                        server.accept()
                    } catch (_: Exception) {
                        break
                    }
                    pool.execute { handle(socket) }
                }
            }
        }

        private fun handle(socket: Socket) {
            socket.use { sock ->
                sock.soTimeout = 5_000
                val req = readRequest(sock) ?: return
                synchronized(recorded) { recorded.add(req) }
                val resp = handler(req)
                val out = sock.getOutputStream()
                val header = buildString {
                    append("HTTP/1.1 ${resp.status} Test\r\n")
                    append("Content-Length: ${resp.body.size}\r\n")
                    append("Connection: close\r\n")
                    for ((k, v) in resp.headers) {
                        append("$k: $v\r\n")
                    }
                    append("\r\n")
                }
                runCatching {
                    out.write(header.toByteArray(Charsets.ISO_8859_1))
                    if (resp.body.isNotEmpty()) out.write(resp.body)
                    out.flush()
                }
            }
        }

        private fun readRequest(socket: Socket): RecordedRequest? {
            val input = socket.getInputStream()
            val buf = ByteArrayOutputStream()
            val temp = ByteArray(4096)
            var headerEnd = -1
            while (headerEnd < 0) {
                val n = runCatching { input.read(temp) }.getOrElse { return null }
                if (n <= 0) return null
                buf.write(temp, 0, n)
                val bytes = buf.toByteArray()
                for (i in 0..bytes.size - 4) {
                    if (bytes[i] == '\r'.code.toByte() && bytes[i + 1] == '\n'.code.toByte() &&
                        bytes[i + 2] == '\r'.code.toByte() && bytes[i + 3] == '\n'.code.toByte()
                    ) {
                        headerEnd = i + 4
                        break
                    }
                }
            }
            val raw = buf.toByteArray()
            val headerLines = String(raw, 0, headerEnd - 4, Charsets.ISO_8859_1).split("\r\n")
            val requestParts = headerLines.firstOrNull()?.split(" ") ?: return null
            if (requestParts.size < 2) return null
            val headers = LinkedHashMap<String, String>()
            var contentLength = 0
            for (line in headerLines.drop(1)) {
                val sep = line.indexOf(':')
                if (sep <= 0) continue
                val key = line.substring(0, sep).trim().lowercase()
                val value = line.substring(sep + 1).trim()
                if (key == "content-length") contentLength = value.toIntOrNull() ?: 0
                headers[key] = if (headers.containsKey(key)) "${headers[key]}; $value" else value
            }
            val bodyOut = ByteArrayOutputStream()
            val already = raw.size - headerEnd
            if (already > 0) bodyOut.write(raw, headerEnd, minOf(already, contentLength))
            while (bodyOut.size() < contentLength) {
                val n = runCatching { input.read(temp) }.getOrElse { break }
                if (n <= 0) break
                bodyOut.write(temp, 0, minOf(n, contentLength - bodyOut.size()))
            }
            return RecordedRequest(
                method = requestParts[0],
                target = requestParts[1],
                headers = headers,
                body = bodyOut.toByteArray().toString(Charsets.UTF_8),
            )
        }

        override fun close() {
            closed.set(true)
            runCatching { server.close() }
            pool.shutdownNow()
        }
    }

    private data class MockResponse(
        val status: Int = 200,
        val headers: List<Pair<String, String>> = emptyList(),
        val body: ByteArray = ByteArray(0),
    ) {
        companion object {
            fun json(text: String, withBom: Boolean = false): MockResponse {
                val bytes = text.toByteArray(Charsets.UTF_8)
                val body = if (withBom) byteArrayOf(0xEF.toByte(), 0xBB.toByte(), 0xBF.toByte()) + bytes else bytes
                return MockResponse(200, listOf("Content-Type" to "application/json;charset=UTF-8"), body)
            }
        }
    }

    private fun testCrypto(): LocalCrypto {
        val key = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
        return LocalCrypto("io.github.c1oudreamw.lumatile.debug") { key }
    }

    private fun seedJar(): CookieJar = CookieJar(
        listOf(
            StoredCookie("JSESSIONID", "root-sid", "jw.qlu.edu.cn", "/", httpOnly = true, secure = true),
            StoredCookie("JSESSIONID", "app-sid", "jw.qlu.edu.cn", "/jwglxt", httpOnly = true, secure = true),
            StoredCookie("route", "node-a", "jw.qlu.edu.cn", "/", httpOnly = false, secure = true),
            StoredCookie("CASTGC", "sso-ticket", "sso.qlu.edu.cn", "/", httpOnly = true, secure = true),
        ),
    )

    private fun syntheticXlsx(semester: String): ByteArray {
        val out = ByteArrayOutputStream()
        ZipOutputStream(out).use { zip ->
            fun entry(name: String, content: String) {
                zip.putNextEntry(ZipEntry(name))
                zip.write(content.toByteArray(StandardCharsets.UTF_8))
                zip.closeEntry()
            }
            entry(
                "xl/workbook.xml",
                """<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="成绩" r:id="rId1"/></sheets></workbook>""",
            )
            entry(
                "xl/_rels/workbook.xml.rels",
                """<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>""",
            )
            entry(
                "xl/worksheets/sheet1.xml",
                """
                <worksheet><sheetData>
                  <row r="1"><c r="A1" t="inlineStr"><is><t>课程名称</t></is></c><c r="B1" t="inlineStr"><is><t>学期</t></is></c></row>
                  <row r="2"><c r="A2" t="inlineStr"><is><t>合成课程</t></is></c><c r="B2" t="inlineStr"><is><t>$semester</t></is></c></row>
                </sheetData></worksheet>
                """.trimIndent(),
            )
        }
        return out.toByteArray()
    }

    @Test
    fun scheduleApiSendsOrderedDualJsessionIdStripsBomAndPii() {
        MockServer { req ->
            if (req.target.contains("xskbcx_cxXsgrkb.html")) {
                MockResponse.json(
                    """{"xsxx":{"XNM":"2026","XQM":"3","XNMC":"2026-2027","XQMMC":"1","XH":"202400001","XM":"保密姓名"},"zs":"4","kbList":[{"kcmc":"算法","xqj":"1","jcs":"1-2","zcd":"1-16周"}],"sjkList":[]}""",
                    withBom = true,
                )
            } else {
                MockResponse.json("{}")
            }
        }.use { server ->
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
            )
            val outcome = client.fetchSchedule("2026-2027", "3")
            assertTrue(outcome is ApiOutcome.Success)
            val data = (outcome as ApiOutcome.Success).data
            assertEquals("qlu-api", data["kind"])
            val api = JsonCodec.asMap(data["api"])!!
            val xsxx = JsonCodec.asMap(api["xsxx"])!!
            assertFalse(xsxx.containsKey("XH"))
            assertFalse(xsxx.containsKey("XM"))
            assertEquals("2026-2027", xsxx["XNMC"])

            val kbReq = server.recorded.first { it.target.contains("xskbcx_cxXsgrkb.html") }
            assertEquals("XMLHttpRequest", kbReq.headers["x-requested-with"])
            assertEquals("JSESSIONID=app-sid; JSESSIONID=root-sid; route=node-a", kbReq.headers["cookie"])
        }
    }

    @Test
    fun handlesHttp901WithSingleSilentSsoRenewAndUpdatesVault() {
        val dir = Files.createTempDirectory("lumatile-api-renew-").toFile()
        try {
            val vaultFile = File(dir, SchoolSessionVault.VAULT_FILE)
            val vault = SchoolSessionVault(vaultFile, testCrypto())
            val epoch = vault.currentEpoch()
            val hits = AtomicInteger(0)
            var ssoOrigin = ""

            MockServer { req ->
                when {
                    req.target.contains("sso-callback") -> MockResponse(
                        status = 200,
                        headers = listOf(
                            "Content-Type" to "text/html;charset=UTF-8",
                            "Set-Cookie" to "JSESSIONID=renewed-app; Path=/jwglxt; HttpOnly",
                        ),
                        body = "<html><body>OK</body></html>".toByteArray(),
                    )
                    req.target.contains("index_cxWdyy.html") -> MockResponse.json("""{"ok":true}""")
                    req.target.contains("xskbcx_cxXsgrkb.html") -> {
                        if (hits.incrementAndGet() == 1) {
                            MockResponse(901)
                        } else {
                            assertTrue(req.headers["cookie"].orEmpty().contains("JSESSIONID=renewed-app"))
                            MockResponse.json("""{"xsxx":{"XNMC":"2026-2027"},"kbList":[{"kcmc":"计网"}],"sjkList":[]}""")
                        }
                    }
                    req.target == "/" -> MockResponse(
                        status = 302,
                        headers = listOf("Location" to "$ssoOrigin/login"),
                    )
                    else -> MockResponse.json("{}")
                }
            }.use { academic ->
                MockServer { req ->
                    assertTrue(req.headers["cookie"].orEmpty().contains("CASTGC=sso-ticket"))
                    MockResponse(
                        status = 302,
                        headers = listOf("Location" to "${academic.origin}/sso-callback"),
                    )
                }.use { sso ->
                    ssoOrigin = sso.origin
                    val renewal = mutableListOf<Triple<String, String?, Int?>>()
                    val client = SchoolApiClient(
                        origins = ApiOrigins(academic.origin, sso.origin, allowHttpLoopback = true),
                        vault = vault,
                        vaultEpoch = epoch,
                        initialJar = seedJar(),
                        keepLogin = true,
                        diagnostic = { stage, outcome, error, status, duration ->
                            if (stage == "renewal") renewal += Triple(outcome, error, status)
                            if (outcome == "succeeded") assertTrue(duration != null && duration in 0L..86_400_000L)
                        },
                    )
                    val outcome = client.fetchSchedule("2026-2027", "3")
                    assertTrue(outcome is ApiOutcome.Success)
                    assertEquals(2, hits.get())
                    assertTrue(vault.load().cookies().any { it.value == "renewed-app" })
                    assertEquals(listOf(Triple("retry", "session_expired", 901), Triple("succeeded", null, null)), renewal)
                }
            }
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun renewalHttpFailuresKeepLoginFallbackAndOriginalStatus() {
        for ((entry, finalCheck, code) in listOf(
            Triple(503, null, "http_error"),
            Triple(429, null, "rate_limited"),
            Triple(200, 503, "http_error"),
            Triple(200, 429, "rate_limited"),
        )) {
            MockServer { req ->
                when {
                    req.target == "/" -> MockResponse(entry)
                    req.target.contains("index_initMenu.html") -> MockResponse(checkNotNull(finalCheck))
                    else -> MockResponse(901)
                }
            }.use { server ->
                val traced = mutableListOf<List<Any?>>()
                val client = SchoolApiClient(
                    origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                    initialJar = seedJar(),
                    diagnostic = { stage, outcome, error, status, _ -> traced += listOf(stage, outcome, error, status) },
                )
                assertTrue(client.fetchSchedule("2026-2027", "3") is ApiOutcome.NeedsLogin)
                val status = finalCheck ?: entry
                assertEquals(listOf(
                    listOf("query", "started", null, null),
                    listOf("renewal", "retry", "session_expired", 901),
                    listOf("renewal", "failed", code, status),
                    listOf("query", "fallback", code, status),
                ), traced)
            }
        }
    }

    @Test
    fun handlesRateLimitDisallowedRedirectLoginHtmlAndCancel() {
        // HTTP 904 -> FallbackToWebView
        MockServer { MockResponse(904) }.use { server ->
            val traced = mutableListOf<List<Any?>>()
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
                diagnostic = { stage, outcome, error, status, _ -> traced += listOf(stage, outcome, error, status) },
            )
            assertTrue(client.fetchSchedule("2026-2027", "3") is ApiOutcome.FallbackToWebView)
            assertEquals(listOf(listOf("query", "started", null, null), listOf("query", "fallback", "rate_limited", 904)), traced)
        }

        // 外域 302 -> Failed (绝不发送凭据到外域)
        MockServer {
            MockResponse(302, listOf("Location" to "https://evil.example/steal"))
        }.use { server ->
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
            )
            val outcome = client.fetchSchedule("2026-2027", "3")
            assertTrue(outcome is ApiOutcome.Failed)
            assertEquals("NAVIGATION_BLOCKED", (outcome as ApiOutcome.Failed).code)
        }

        // 200 登录 HTML 且 SSO 失效 -> NeedsLogin
        MockServer { req ->
            if (req.target == "/") {
                MockResponse(
                    200,
                    listOf("Content-Type" to "text/html;charset=UTF-8"),
                    """<html><form action="login_slogin.html"><input id="yhm"/><input type="password"/></form></html>""".toByteArray(),
                )
            } else {
                MockResponse(
                    200,
                    listOf("Content-Type" to "text/html;charset=UTF-8"),
                    """<html><input name="yhm"/></html>""".toByteArray(),
                )
            }
        }.use { server ->
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
            )
            assertTrue(client.fetchSchedule("2026-2027", "3") is ApiOutcome.NeedsLogin)
        }

        // 取消句柄立即返回 Cancelled
        val handle = CancelHandle()
        MockServer {
            Thread.sleep(2_000)
            MockResponse.json("{}")
        }.use { server ->
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
                cancelHandle = handle,
            )
            Thread {
                Thread.sleep(100)
                handle.cancel()
            }.start()
            assertTrue(client.fetchSchedule("2026-2027", "3") is ApiOutcome.Cancelled)
        }
    }

    @Test
    fun queryTerminalsDistinguishEmptyScheduleMalformedResponseAndHttpFailure() {
        for ((response, expected, code) in listOf(
            Triple(MockResponse.json("""{"kbList":[],"sjkList":[]}"""), "failed", "empty_result"),
            Triple(MockResponse.json("not-json"), "fallback", "parse_failed"),
            Triple(MockResponse(502), "fallback", "http_error"),
        )) {
            MockServer { response }.use { server ->
                val records = mutableListOf<Map<String, Any?>>()
                val trace = DiagnosticEvent.trace()
                val client = SchoolApiClient(
                    origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                    initialJar = seedJar(),
                    diagnostic = { stage, outcome, error, status, duration ->
                        records += DiagnosticEvent.record(trace, "schedule", stage, outcome, error, "api", status, durationMs = duration)
                    },
                )
                val result = client.fetchSchedule("2026-2027", "3")
                if (code == "empty_result") assertEquals("EMPTY_SCHEDULE", (result as ApiOutcome.Failed).code)
                else assertTrue(result is ApiOutcome.FallbackToWebView)
                assertEquals(listOf("started", expected), records.map { it["event"] })
                assertEquals(code, records.last()["errorCode"])
                assertEquals(if (code == "http_error") 502 else null, records.last()["httpStatus"])
                assertTrue(records.last()["durationMs"] as Long in 0L..86_400_000L)
            }
        }
    }

    @Test
    fun unavailableWorkbookDirectoryRecordsOneStorageFailure() {
        val notDirectory = Files.createTempFile("lumatile-grade-", ".tmp").toFile()
        try {
            MockServer { MockResponse(200, emptyList(), syntheticXlsx("1")) }.use { server ->
                val failures = mutableListOf<String?>()
                val client = SchoolApiClient(
                    origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                    initialJar = seedJar(),
                    diagnostic = { _, outcome, error, _, _ -> if (outcome == "failed") failures.add(error) },
                )
                val result = client.fetchGradeExport("2025", "3", notDirectory)
                assertEquals("SAVE_FAILED", (result as ApiOutcome.Failed).code)
                assertEquals(listOf("write_failed"), failures)
            }
        } finally {
            notDirectory.delete()
        }
    }

    @Test
    fun gradeExportRetriesCompatibleSemesterCodeAndValidatesXlsx() {
        val dir = Files.createTempDirectory("lumatile-api-grade-").toFile()
        try {
            val attempts = mutableListOf<String>()
            MockServer { req ->
                attempts.add(req.body)
                // 首次 xqm=12 返回错误学期 1，兼容重试 xqm=2 返回正确学期 2
                val body = if (req.body.contains("xqm=12")) syntheticXlsx("1") else syntheticXlsx("2")
                MockResponse(200, listOf("Content-Type" to GradeTaskRepository.XLSX_MIME), body)
            }.use { server ->
                val parsed = mutableListOf<String>()
                val client = SchoolApiClient(
                    origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                    initialJar = seedJar(),
                    diagnostic = { stage, outcome, _, _, duration ->
                        if (stage == "parse") {
                            assertTrue(duration != null && duration in 0L..86_400_000L)
                            parsed += outcome
                        }
                    },
                )
                val outcome = client.fetchGradeExport("2025", "12", dir)
                assertEquals(listOf("retry", "succeeded"), parsed)
                assertTrue(outcome is ApiOutcome.Success)
                val exported = (outcome as ApiOutcome.Success).data
                assertTrue(exported.tempFile.isFile)
                assertEquals(64, exported.sha256.length)
                assertEquals(2, attempts.size)
                assertTrue(attempts[0].contains("xqm=12"))
                assertTrue(attempts[1].contains("xqm=2"))
                exported.tempFile.delete()
            }
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun creditApiParsesBothHtmlVariantsSplitsKcxxAndStripsAllPii() {
        val indexHtml = """
            <html><body>
              <div id="alertBox">保密姓名（202400001） 统计时间2026-12-29 10:00之前有效 计划内总课程10门，通过6，未通过1，未修2，在读1；计划外通过1，未通过0</div>
              <input type="hidden" id="xh_id" name="xh_id" value="SECRET_XH_ID">
              <input type="hidden" name="cjlrxn" value="2026">
              <input type="hidden" name="cjlrxq" value="3">
              <input type="hidden" name="bkcjlrxn" value="2025">
              <input type="hidden" name="bkcjlrxq" value="12">
              <input type="hidden" name="xscjcxkz" value="1">
              <input type="hidden" name="cjcxkzzt" value="0">
              <input type="hidden" name="cjztkz" value="1">
              <input type="hidden" name="cjzt" value="3">
              <ul>
                <li id="liROOT1" fxfyqjd_id="" xfyqjd_id="ROOT1" sfmjd="0">
                  <div class="title" xfyqzjdgx="1" xfyqjd_id="ROOT1" sfmjd="0"><p id="pROOT1" yqzdxf="10" yxxf="8" sftg="0">主修</p></div>
                  <ul>
                    <li id="liLEAF1" xfyqjd_id="LEAF1" fxfyqjd_id="ROOT1" sfmjd="1" jdkcsx="1">
                      <div class="title" jdkcsx="1" leaf="false" sfmjd="1" xfyqjd_id="LEAF1"><p id="pLEAF1" yqzdxf="6" yxxf="6" sftg="1">公共必修课&nbsp;最低要求学分:6</p></div>
                    </li>
                  </ul>
                </li>
              </ul>
              <script>
                ${'$'}("<ul id='ulLEAF2'><li id='liLEAF2' fxfyqjd_id='' xfyqjd_id='LEAF2' sfmjd='1'><div class='title' jdkcsx='4' xfyqjd_id='LEAF2' sfmjd='1'><p id='pLEAF2' yqzdxf='4' yxxf='2' sftg='0'>其他模块</p></div></li></ul>").appendTo(${'$'}("#liROOT1"));
              </script>
              <div id="kcxxLEAF2">课程组: 体育类，自然科学类,人文社科类</div>
              <div id="qtkcxfyq"></div>
              <div id="cxcyqkxfyq"></div>
            </body></html>
        """.trimIndent()

        MockServer { req ->
            when {
                req.target.contains("xsxyqk_cxXsxyqkIndex.html") -> MockResponse(
                    200,
                    listOf("Content-Type" to "text/html;charset=UTF-8"),
                    indexHtml.toByteArray(Charsets.UTF_8),
                )
                req.target.contains("xsxyqk_cxJxzxjhxfyqKcxx.html") && req.body.contains("xfyqjd_id=LEAF1") -> {
                    assertTrue(req.body.contains("xh_id=SECRET_XH_ID"))
                    MockResponse.json(
                        """[{"KCH":"MATH101","KCMC":"高等数学","XF":"6","XDZT":"4","CJ":"90","XH":"202400001","XM":"保密姓名","BJMC":"计科2401"}]""",
                        withBom = true,
                    )
                }
                req.target.contains("xsxyqk_cxJxzxjhxfyqFKcxx.html") -> {
                    assertTrue(req.body.contains("xfyqjd_id=LEAF2"))
                    MockResponse.json(
                        """[{"KCH":"GE01","KCMC":"现代科学导论","JHXF":"2","XDZT":"4","CJ":"88","KCGSMC":"自然科学类","XH_ID":"SECRET_XH_ID"}]""",
                    )
                }
                req.target.contains("xsxyqk_cxJxzxjhxfyqKcxx.html") && req.body.contains("xfyqjd_id=qtkcxfyq") -> {
                    assertTrue(req.body.contains("cjlrxn=2026"))
                    assertTrue(req.body.contains("bkcjlrxq=12"))
                    MockResponse.json(
                        """[{"KCH":"OUT1","KCMC":"计划外课","XF":"1","XDZT":"4","CJ":"85","XM":"保密姓名"}]""",
                    )
                }
                req.target.contains("xsxyqk_cxJxzxjhxfyqKcxx.html") && req.body.contains("xfyqjd_id=cxcyqkxfyq") -> {
                    MockResponse.json(
                        """[{"XMBH":"CX1","XMMC":"创新竞赛","HDXF":"2","XDZT":"4","CJ":"通过"}]""",
                    )
                }
                else -> MockResponse.json("[]")
            }
        }.use { server ->
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
            )
            val outcome = client.fetchCreditReport()
            assertTrue(outcome is ApiOutcome.Success)
            val capture = (outcome as ApiOutcome.Success).data
            val serialized = JsonCodec.stringify(capture)
            for (forbidden in listOf("SECRET_XH_ID", "202400001", "保密姓名", "计科2401", "<html")) {
                assertFalse("must strip $forbidden", serialized.contains(forbidden))
            }
            assertEquals(2, capture["schemaVersion"])
            assertEquals("2026-12-29 10:00", capture["generatedAt"])
            val nodes = JsonCodec.asList(capture["nodes"])!!.map { JsonCodec.asMap(it)!! }
            assertEquals(3, nodes.size)
            assertEquals("ROOT1", nodes[1]["parentId"])
            assertEquals(true, nodes[1]["isLeaf"])
            assertEquals("ROOT1", nodes[2]["parentId"])
            assertEquals(listOf("体育类", "自然科学类", "人文社科类"), nodes[2]["courseGroups"])
            assertEquals(1, JsonCodec.asList(capture["outsideCourses"])!!.size)
            assertEquals(1, JsonCodec.asList(capture["innovationItems"])!!.size)
        }

        // 脚本字面量中出现 qtkcxfyq/cxcyqkxfyq 不得误触发请求
        val scriptOnlyHtml = """
            <li id="liR" xfyqjd_id="R" fxfyqjd_id="" sfmjd="0"><div class="title" xfyqjd_id="R"><p id="pR" yqzdxf="2" yxxf="2">主修</p></div></li>
            <script>if (id === 'qtkcxfyq' || id === 'cxcyqkxfyq') {}</script>
        """.trimIndent()
        assertFalse(SchoolApiClient.parseAcademicProgressIndexHtml(scriptOnlyHtml).hasOutside)
        assertFalse(SchoolApiClient.parseAcademicProgressIndexHtml(scriptOnlyHtml).hasInnovation)

        // 属性边界校验：xfyqjd_id 不得误匹配 fxfyqjd_id
        val tag = """<li id="liCHILD" fxfyqjd_id="PARENT_ID" xfyqjd_id="CHILD_ID">"""
        assertEquals("CHILD_ID", SchoolApiClient.extractHtmlAttr(tag, "xfyqjd_id"))
        assertEquals("PARENT_ID", SchoolApiClient.extractHtmlAttr(tag, "fxfyqjd_id"))
        assertEquals(null, SchoolApiClient.extractHtmlAttr("""<li fxfyqjd_id="PARENT_ONLY">""", "xfyqjd_id"))
    }

    @Test
    fun creditApiParsesJspConcatLabelsAppendToGroupsSchoolBranchesAndStripsStartId() {
        fun jspTemplate(xxdm: String): String = """
            <html><body>
              <input type="hidden" name="xxdm" value="$xxdm">
              <input type="hidden" id="xh_id" value="SECRET_XH">
              <script>
                ${'$'}("<ul id='ul'><li id='liROOT1' fxfyqjd_id='' xfyqjd_id='ROOT1' sfmjd='0'><div class='title' xfyqjd_id='ROOT1' sfmjd='0'><p class='title1' id='pROOT1' yxxf='8.0' yqzdxf='10' sftg='0'>" +
                  "主修&nbsp;" + ${'$'}.i18n.get('yqxf') + ":10.0</p></div><div class='more_con' id='kcxxROOT1'></div></li></ul>").appendTo(${'$'}("#ul2024000001start"));
                ${'$'}("<ul id='ulROOT1'><li id='liLEAF1' fxfyqjd_id='ROOT1' xfyqjd_id='LEAF1' sfmjd='1'><div class='title' xfyqjd_id='LEAF1' jdkcsx='1' sfmjd='1'><p class='title1' id='pLEAF1' yxxf='6.0' yqzdxf='6' sftg='1'>" +
                  "公共基础必修课&nbsp;" + ${'$'}.i18n.get('yqxf') + ":6.0</p></div><div class='more_con' id='kcxxLEAF1'></div></li></ul>").appendTo(${'$'}("#liROOT1"));
                ${'$'}("<ul id='ulROOT1'><li id='liLEAF2' fxfyqjd_id='ROOT1' xfyqjd_id='LEAF2' sfmjd='1'><div class='title' xfyqjd_id='LEAF2' jdkcsx='4' sfmjd='1'><p class='title1' id='pLEAF2' yxxf='2.0' yqzdxf='4' sftg='0'>" +
                  "其他模块&nbsp;" + ${'$'}.i18n.get('yqxf') + ":4.0</p></div><div class='more_con' id='kcxxLEAF2'></div></li></ul>").appendTo(${'$'}("#liROOT1"));
                var name = getJdsxName('4');
                ${'$'}("<table class='table'><thead>" +
                  "<tr>" + name + ":体育类,自然科学类,人文社科类 </tr>" +
                  "<tr><th>修读状态</th></tr></thead><tbody id='tbodyLEAF2'></tbody></table>").appendTo(${'$'}("#kcxxLEAF2"));
                if (${'$'}("#xxdm").val() == '10005' || ${'$'}("#xxdm").val() == '10144') {
                  ${'$'}("<li id='licxcyqkxfyq'><div class='title' xfyqjd_id='cxcyqkxfyq'><p id='pcxcyqkxfyq'>创新创业情况</p></div></li>").appendTo(${'$'}("#ul2024000001start"));
                  ${'$'}("<table><tbody id='tbodycxcyqkxfyq'></tbody></table>").appendTo(${'$'}("#kcxxcxcyqkxfyq"));
                } else {
                  ${'$'}("<li id='licxcyqkxfyq'><div class='title' xfyqjd_id='cxcyqkxfyq'><p id='pcxcyqkxfyq'>创新创业情况" + ${'$'}.i18n.get('swsjxx') + "</p></div></li>").appendTo(${'$'}("#ul2024000001start"));
                }
                ${'$'}("<li id='liqtkcxfyq'><div class='title' xfyqjd_id='qtkcxfyq'><p id='pqtkcxfyq'>其他课程</p></div></li>").appendTo(${'$'}("#ul2024000001start"));
              </script>
            </body></html>
        """.trimIndent()

        val parsedQlu = SchoolApiClient.parseAcademicProgressIndexHtml(jspTemplate("10431"))
        assertEquals(3, parsedQlu.nodes.size)
        assertEquals("主修", parsedQlu.nodes[0].label)
        assertEquals(null, parsedQlu.nodes[0].parentId)
        assertEquals("公共基础必修课", parsedQlu.nodes[1].label)
        assertEquals("ROOT1", parsedQlu.nodes[1].parentId)
        assertEquals("其他模块", parsedQlu.nodes[2].label)
        assertEquals(listOf("体育类", "自然科学类", "人文社科类"), parsedQlu.nodes[2].courseGroups)
        assertTrue(parsedQlu.hasOutside)
        assertFalse(parsedQlu.hasInnovation)

        val parsed10005 = SchoolApiClient.parseAcademicProgressIndexHtml(jspTemplate("10005"))
        assertTrue(parsed10005.hasInnovation)

        val singleQuoteHtml = """<li id="liSQ" xfyqjd_id="SQ"><p id="pSQ">' + '安全教育模块&nbsp;' + ${'$'}.i18n.get('yqxf')</p></li>"""
        assertEquals("安全教育模块", SchoolApiClient.parseAcademicProgressIndexHtml(singleQuoteHtml).nodes[0].label)
        val bareQuoteHtml = """<li id="liSQ2" xfyqjd_id="SQ2"><p id="pSQ2">'艺术体育模块' + ${'$'}.i18n.get('yqxf')</p></li>"""
        assertEquals("艺术体育模块", SchoolApiClient.parseAcademicProgressIndexHtml(bareQuoteHtml).nodes[0].label)

        val isolatedHtml = """
            <div id="kcxxN1"></div>
            <div id="kcxxN2"></div>
            <div id="kcxxN3"><table><thead><tr>课程组: 艺术类、自然科学类</tr></thead></table></div>
            <script>
              var name = getJdsxName('4');
              ${'$'}("<tr>" + name + ":人文社科类</tr>").appendTo (${'$'}("#kcxxN1"));
              ${'$'}("<tr><th>修读状态</th></tr>").appendTo(${'$'}("#kcxxN2"));
              var name = '其他标题';
              ${'$'}("<tr>" + name + ":不应捕获</tr>").appendTo(${'$'}("#kcxxN4"));
            </script>
        """.trimIndent()
        val groups = SchoolApiClient.extractCourseGroupsMap(isolatedHtml)
        assertEquals(listOf("人文社科类"), groups["N1"])
        assertEquals(null, groups["N2"])
        assertEquals(listOf("艺术类", "自然科学类"), groups["N3"])

        val tbodyHtml = """<input type="hidden" name="xxdm" value="10431"><p>尚无数据信息</p><tbody id="tbodycxcyqkxfyq"></tbody>"""
        assertTrue(SchoolApiClient.parseAcademicProgressIndexHtml(tbodyHtml).hasInnovation)
        val scriptOnly10005 = """<input type="hidden" name="xxdm" value="10005"><script>var k='cxcyqkxfyq'; var s='swsjxx';</script>"""
        assertFalse(SchoolApiClient.parseAcademicProgressIndexHtml(scriptOnly10005).hasInnovation)
    }

    @Test
    fun creditReportDistinguishesPartialWarningAllLeafFailureHttp904AndGradeFallback() {
        val twoLeafHtml = """
            <li id="liR" xfyqjd_id="R" fxfyqjd_id="" sfmjd="0"><div class="title" xfyqjd_id="R"><p id="pR" yqzdxf="4" yxxf="2">主修</p></div>
              <li id="liA" xfyqjd_id="A" fxfyqjd_id="R" sfmjd="1" jdkcsx="1"><div class="title" xfyqjd_id="A" jdkcsx="1"><p id="pA" yqzdxf="2" yxxf="2">模块A</p></div></li>
              <li id="liB" xfyqjd_id="B" fxfyqjd_id="R" sfmjd="1" jdkcsx="4"><div class="title" xfyqjd_id="B" jdkcsx="4"><p id="pB" yqzdxf="2" yxxf="0">模块B</p></div></li>
            </li>
            <div id="qtkcxfyq"></div>
        """.trimIndent()

        // 部分节点失败 -> 成功并带显式 warnings
        MockServer { req ->
            when {
                req.target.contains("xsxyqk_cxXsxyqkIndex.html") -> MockResponse(
                    200,
                    listOf("Content-Type" to "text/html;charset=UTF-8"),
                    twoLeafHtml.toByteArray(Charsets.UTF_8),
                )
                req.body.contains("xfyqjd_id=A") -> MockResponse.json(
                    """[{"KCH":"A1","KCMC":"课A","XF":"2","XDZT":"4"}]""",
                )
                else -> MockResponse(500)
            }
        }.use { server ->
            val traced = mutableListOf<List<Any?>>()
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
                diagnostic = { stage, outcome, error, _, _ -> traced += listOf(stage, outcome, error) },
            )
            val outcome = client.fetchCreditReport()
            assertTrue(outcome is ApiOutcome.Success)
            assertEquals(listOf(listOf("query", "started", null), listOf("query", "partial", "invalid_response")), traced)
            val warnings = JsonCodec.asList((outcome as ApiOutcome.Success).data["warnings"])!!.joinToString("")
            assertTrue(warnings.contains("部分培养方案节点的课程明细读取失败"))
            assertTrue(warnings.contains("其他课程"))
        }

        // 所有叶子失败 -> FallbackToWebView（不得伪装成功）
        MockServer { req ->
            when {
                req.target.contains("xsxyqk_cxXsxyqkIndex.html") -> MockResponse(
                    200,
                    listOf("Content-Type" to "text/html;charset=UTF-8"),
                    twoLeafHtml.toByteArray(Charsets.UTF_8),
                )
                req.body.contains("xfyqjd_id=A") -> MockResponse(503)
                else -> MockResponse(429)
            }
        }.use { server ->
            val traced = mutableListOf<List<Any?>>()
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
                diagnostic = { stage, outcome, error, status, _ -> traced += listOf(stage, outcome, error, status) },
            )
            assertTrue(client.fetchCreditReport() is ApiOutcome.FallbackToWebView)
            assertEquals(listOf(listOf("query", "started", null, null), listOf("query", "fallback", "http_error", 503)), traced)
        }

        // 学分统计叶子节点遇 HTTP 904 必须触发 FallbackToWebView
        MockServer { req ->
            when {
                req.target.contains("xsxyqk_cxXsxyqkIndex.html") -> MockResponse(
                    200,
                    listOf("Content-Type" to "text/html;charset=UTF-8"),
                    twoLeafHtml.toByteArray(Charsets.UTF_8),
                )
                else -> MockResponse(904)
            }
        }.use { server ->
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
            )
            assertTrue(client.fetchCreditReport() is ApiOutcome.FallbackToWebView)
        }

        // 分项成绩连续两次学期不匹配必须回退浏览器通道
        val dir = Files.createTempDirectory("lumatile-api-grade-mismatch-").toFile()
        try {
            MockServer {
                MockResponse(200, listOf("Content-Type" to GradeTaskRepository.XLSX_MIME), syntheticXlsx("1"))
            }.use { server ->
                val client = SchoolApiClient(
                    origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                    initialJar = seedJar(),
                )
                assertTrue(client.fetchGradeExport("2025", "12", dir) is ApiOutcome.FallbackToWebView)
            }
        } finally {
            dir.deleteRecursively()
        }
    }
}
