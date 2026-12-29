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
                    val client = SchoolApiClient(
                        origins = ApiOrigins(academic.origin, sso.origin, allowHttpLoopback = true),
                        vault = vault,
                        vaultEpoch = epoch,
                        initialJar = seedJar(),
                        keepLogin = true,
                    )
                    val outcome = client.fetchSchedule("2026-2027", "3")
                    assertTrue(outcome is ApiOutcome.Success)
                    assertEquals(2, hits.get())
                    assertTrue(vault.load().cookies().any { it.value == "renewed-app" })
                }
            }
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun handlesRateLimitDisallowedRedirectLoginHtmlAndCancel() {
        // HTTP 904 -> FallbackToWebView
        MockServer { MockResponse(904) }.use { server ->
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
            )
            assertTrue(client.fetchSchedule("2026-2027", "3") is ApiOutcome.FallbackToWebView)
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
                val client = SchoolApiClient(
                    origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                    initialJar = seedJar(),
                )
                val outcome = client.fetchGradeExport("2025", "12", dir)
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
    fun creditApiUsesPlusSortNameStripsBomMergesEnrolledAndStripsPii() {
        val nodeId = "0123456789ABCDEF0123456789ABCDEF"
        var gradeBody = ""
        MockServer { req ->
            when {
                req.target.contains("cjcx_cxXsgrcj.html") -> {
                    gradeBody = req.body
                    MockResponse.json(
                        """
                        {
                          "totalPage": 1,
                          "items": [
                            {
                              "kch": "C001", "kcmc": "党史", "xf": "1", "cj": "90", "cjsfzf": "否",
                              "kclbmc": "公共选修课", "xnm": "2026", "xqm": "3",
                              "jg_id": "JG1", "njdm_id": "2024", "zyh_id": "ZY1",
                              "xh": "202400001", "xm": "测试姓名", "bj": "计科2401", "jgmc": "计算机学院"
                            },
                            {"kch": "VOID", "kcmc": "作废课", "cjsfzf": "是", "xnm": "2026", "xqm": "3"}
                          ]
                        }
                        """.trimIndent(),
                        withBom = true,
                    )
                }
                req.target.contains("jxzxjhck_cxJxzxjhckIndex.html") -> MockResponse.json(
                    """{"items":[{"jxzxjhxx_id":"PLAN1","jg_id":"JG1","njdm_id":"2024","zyh_id":"ZY1"}]}""",
                )
                req.target.contains("jxzxjhck_cxJxzxjhxdyqIndex.html") -> MockResponse(
                    200,
                    listOf("Content-Type" to "text/html;charset=UTF-8"),
                    """<ul><li id='li$nodeId'><p id='p$nodeId' yqzdxf='2'>思想政治理论</p><a class='more' jdkcsx='1'></a></li></ul>""".toByteArray(),
                )
                req.target.contains("jxzxjhxfyq_cxJxzxjhxfyqKcxx.html") -> MockResponse.json(
                    """[{"KCH":"C001","KCMC":"党史"}]""",
                )
                req.target.contains("xkmdcx_cxXkmdcxIndex.html") -> MockResponse.json(
                    """
                    {
                      "totalPage": 1,
                      "items": [
                        {"kch": "C001", "kcmc": "党史", "xnm": "2026", "xqm": "3", "xh": "202400001"},
                        {"kch": "C002", "kcmc": "消防安全", "xf": "2", "kclbmc": "公共选修课", "xnm": "2026", "xqm": "12", "xh": "202400001", "xm": "测试姓名"}
                      ]
                    }
                    """.trimIndent(),
                )
                else -> MockResponse.json("{}")
            }
        }.use { server ->
            val client = SchoolApiClient(
                origins = ApiOrigins(server.origin, "http://127.0.0.1:9", allowHttpLoopback = true),
                initialJar = seedJar(),
            )
            val outcome = client.fetchCreditReport()
            assertTrue(outcome is ApiOutcome.Success)
            // 验证 sortName 编码为 '+' 而非 '%2B'
            assertTrue(gradeBody.contains("queryModel.sortName=+&"))
            assertFalse(gradeBody.contains("queryModel.sortName=%2B"))

            val capture = (outcome as ApiOutcome.Success).data
            val items = JsonCodec.asList(capture["items"])!!.map { JsonCodec.asMap(it)!! }
            assertEquals(listOf("C001", "C002"), items.map { it["kch"] })
            assertEquals("", items[1]["cj"])
            for (item in items) {
                for (forbidden in listOf("xh", "xm", "bj", "jgmc", "jg_id", "njdm_id", "zyh_id")) {
                    assertFalse("must strip $forbidden", item.containsKey(forbidden))
                }
            }
            val courseMap = JsonCodec.asMap(capture["course_map"])!!
            assertNotNull(courseMap[nodeId])
        }
    }

    @Test
    fun creditReportPropagatesHttp904AndGradeExportFallsBackOnDoubleMismatch() {
        // 学分统计在修课程遇 HTTP 904 必须触发 FallbackToWebView，不得吞掉后以残缺结果成功返回
        MockServer { req ->
            when {
                req.target.contains("cjcx_cxXsgrcj.html") -> MockResponse.json(
                    """{"totalPage":1,"items":[{"kch":"C001","kcmc":"党史","xf":"1","cj":"90","cjsfzf":"否","xnm":"2026","xqm":"3"}]}""",
                )
                req.target.contains("xkmdcx_cxXkmdcxIndex.html") -> MockResponse(904)
                else -> MockResponse.json("{}")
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
