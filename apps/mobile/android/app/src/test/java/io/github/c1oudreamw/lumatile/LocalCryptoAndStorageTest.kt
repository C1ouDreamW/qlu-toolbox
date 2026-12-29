package io.github.c1oudreamw.lumatile

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.time.LocalDate
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class LocalCryptoAndStorageTest {
    private fun generateTestKey(): SecretKey = KeyGenerator.getInstance("AES").apply {
        init(256)
    }.generateKey()

    private fun testCrypto(
        appId: String = "io.github.c1oudreamw.lumatile.debug",
        key: SecretKey = generateTestKey(),
    ): LocalCrypto = LocalCrypto(appId) { key }

    @Test
    fun localCryptoRoundTripsAndRejectsTamperingAndWrongAad() {
        val key = generateTestKey()
        val crypto = testCrypto(key = key)
        val plain = """{"courses":["合成高数"]}""".toByteArray(Charsets.UTF_8)

        val enc1 = crypto.encrypt("schedules", plain)
        val enc2 = crypto.encrypt("schedules", plain)
        assertTrue(LocalCrypto.isEncrypted(enc1))
        assertFalse(enc1.contentEquals(enc2)) // 随机 IV 不得复用
        assertFalse(String(enc1, Charsets.ISO_8859_1).contains("synthetic"))
        assertFalse(enc1.toString(Charsets.UTF_8).contains("合成高数"))
        assertArrayEquals(plain, crypto.decrypt("schedules", enc1))

        // 错误 purpose AAD 必须拒绝
        assertThrowsIo { crypto.decrypt("school-session-vault", enc1) }

        // 错误 applicationId AAD 必须拒绝
        val otherApp = testCrypto(appId = "io.github.c1oudreamw.lumatile", key = key)
        assertThrowsIo { otherApp.decrypt("schedules", enc1) }

        // 篡改 IV、密文和 Tag 任一字节必须拒绝
        for (index in listOf(LocalCrypto.ENVELOPE_MAGIC.size + 1, LocalCrypto.HEADER_LEN, enc1.lastIndex)) {
            val tampered = enc1.copyOf()
            tampered[index] = (tampered[index].toInt() xor 0x01).toByte()
            assertThrowsIo { crypto.decrypt("schedules", tampered) }
        }

        // 截断或错误 magic / version 必须拒绝
        assertThrowsIo { crypto.decrypt("schedules", "LMT1".toByteArray()) }
        val wrongMagic = enc1.copyOf().also { it[0] = 'X'.code.toByte() }
        assertThrowsIo { crypto.decrypt("schedules", wrongMagic) }
        val wrongVersion = enc1.copyOf().also { it[4] = 2 }
        assertThrowsIo { crypto.decrypt("schedules", wrongVersion) }
    }

    @Test
    fun scheduleCodecAndWidgetDecodeHandleEncryptionMigrationAndCorruption() {
        val crypto = testCrypto()
        val codec = ScheduleStorageCodec(crypto)
        val plainSchedule = """
            {
              "schemaVersion": 1,
              "startDate": "2026-09-07",
              "totalWeeks": 19,
              "periods": [{"period": 1, "start": "08:30", "end": "09:15"}, {"period": 2, "start": "09:20", "end": "10:05"}],
              "noClassDates": [],
              "courses": [{
                "name": "合成算法",
                "color": "#4F86C6",
                "meetings": [{"weeks": [1], "weekday": 1, "startPeriod": 1, "endPeriod": 2, "location": "长清校区2号公教楼101"}]
              }]
            }
        """.trimIndent()

        // 旧明文兼容并标记需迁移
        val legacy = codec.decode(plainSchedule)
        assertTrue(legacy.needsMigration)
        assertEquals(plainSchedule, legacy.plaintext)

        // 加密格式以 LMT1: 开头且不含课程明文
        val encoded = codec.encode(plainSchedule)
        assertTrue(LocalCrypto.isEncryptedText(encoded))
        assertFalse(encoded.contains("合成算法"))
        val encrypted = codec.decode(encoded)
        assertFalse(encrypted.needsMigration)
        assertEquals(plainSchedule, encrypted.plaintext)

        // 小组件解密与解析：加密、旧明文均可正常显示，损坏密文优雅返回 null
        val fromEncrypted = ScheduleWidgetData.decodeAndParseSchedule(encoded) { codec.decode(it).plaintext }
        assertNotNull(fromEncrypted)
        assertEquals(1, ScheduleWidgetData.classesOn(fromEncrypted!!, LocalDate.parse("2026-09-07")).size)
        val fromLegacy = ScheduleWidgetData.decodeAndParseSchedule(plainSchedule) { codec.decode(it).plaintext }
        assertNotNull(fromLegacy)
        assertNull(ScheduleWidgetData.decodeAndParseSchedule("LMT1:corrupted!!!") { codec.decode(it).plaintext })
        assertThrowsIo { codec.decode("not-json-or-lmt1") }
    }

    @Test
    fun gradeArtifactStoreEncryptsAtRestSupportsLegacyAndCleansShareCopies() {
        val root = Files.createTempDirectory("lumatile-artifact-test-").toFile()
        try {
            val crypto = testCrypto()
            val artifactDir = File(root, "grade-artifacts")
            val shareDir = File(root, "grade-shares")
            val store = GradeArtifactStore(artifactDir, shareDir, crypto)

            val plainBytes = byteArrayOf('P'.code.toByte(), 'K'.code.toByte(), 3, 4) +
                "synthetic-grade-content".toByteArray(Charsets.UTF_8)
            val source = File(root, "source.xlsx").apply { writeBytes(plainBytes) }

            val size = store.writeEncrypted("art-1", source)
            assertEquals(plainBytes.size.toLong(), size)
            assertFalse(source.exists())
            assertTrue(store.hasArtifact("art-1"))

            val encFile = File(artifactDir, "art-1.enc")
            assertTrue(encFile.isFile)
            assertFalse(File(artifactDir, "art-1.xlsx").exists())
            val disk = encFile.readBytes()
            assertTrue(LocalCrypto.isEncrypted(disk))
            assertFalse(disk.toString(Charsets.ISO_8859_1).contains("synthetic-grade-content"))

            // SAF 流解密恢复原内容
            val out = ByteArrayOutputStream()
            assertTrue(store.copyDecryptedTo("art-1", out))
            assertArrayEquals(plainBytes, out.toByteArray())

            // 短生命周期临时文件读取并在结束后自动清理
            var leakedTemp: File? = null
            val tempBytes = store.withDecryptedTempFile("art-1", root) { file ->
                leakedTemp = file
                assertTrue(file.isFile)
                file.readBytes()
            }
            assertArrayEquals(plainBytes, tempBytes)
            assertFalse(leakedTemp!!.exists())

            // 分享副本仅生成单一明文文件并在再次分享或释放时清除旧副本
            val share1 = store.prepareShareFile("art-1", "分项成绩/第1学期")
            assertNotNull(share1)
            assertTrue(share1!!.isFile)
            assertTrue(share1.name.endsWith(".xlsx"))
            assertArrayEquals(plainBytes, share1.readBytes())

            val share2 = store.prepareShareFile("art-1", "新的分享名.xlsx")
            assertNotNull(share2)
            assertEquals(listOf(share2!!.name), shareDir.listFiles()?.map { it.name })

            // 篡改密文拒绝解密
            val tampered = encFile.readBytes().also { it[it.lastIndex] = (it[it.lastIndex].toInt() xor 0xFF).toByte() }
            encFile.writeBytes(tampered)
            assertThrowsIo { store.readDecryptedBytes("art-1") }

            // 删除释放同时清理分享目录
            store.deleteArtifact("art-1")
            assertFalse(store.hasArtifact("art-1"))
            assertTrue(shareDir.listFiles().isNullOrEmpty())

            // 兼容读取尚未过期的旧版明文 .xlsx
            val legacy = File(artifactDir, "art-legacy.xlsx").apply { writeBytes(plainBytes) }
            assertTrue(store.hasArtifact("art-legacy"))
            assertArrayEquals(plainBytes, store.readDecryptedBytes("art-legacy"))
            store.deleteArtifact("art-legacy")
            assertFalse(legacy.exists())
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun jsonCodecStripsBomHandlesEscapesAndRejectsTrailingGarbage() {
        val withBom = byteArrayOf(0xEF.toByte(), 0xBB.toByte(), 0xBF.toByte()) +
            """{"name":"测试\u0020课表","num":42,"nested":[true,null,-3.5]}""".toByteArray(Charsets.UTF_8)
        val obj = JsonCodec.parseObject(withBom)
        assertEquals("测试 课表", obj["name"])
        assertEquals(42L, obj["num"])
        val roundTrip = JsonCodec.parseObject(JsonCodec.stringify(obj))
        assertEquals(obj, roundTrip)
        assertThrowsIo { JsonCodec.parse("""{"ok":true} garbage""") }
    }

    @Test
    fun creditSnapshotStoreEncryptsStripsPiiBacksUpCorruptionAndClears() {
        val root = Files.createTempDirectory("lumatile-credit-vault-").toFile()
        try {
            val file = File(root, CreditSnapshotStore.FILE_NAME)
            val store = CreditSnapshotStore(file, testCrypto())
            val raw = linkedMapOf<String, Any?>(
                "schemaVersion" to 2,
                "generatedAt" to "2026-12-29 10:00",
                "capturedAt" to "2026-12-29T02:00:00Z",
                "html" to "<html>SECRET_HTML</html>",
                "xh_id" to "SECRET_XH_ID",
                "summaryCounts" to linkedMapOf("planTotal" to 10, "extra" to 99),
                "nodes" to listOf(
                    linkedMapOf(
                        "id" to "ROOT",
                        "parentId" to null,
                        "label" to "主修",
                        "relationCode" to "1",
                        "courseAttr" to "",
                        "isLeaf" to false,
                        "requiredCredits" to 10,
                        "earnedCredits" to 6,
                        "passedFlag" to false,
                        "courseGroups" to listOf("人文社科类", "人文社科类"),
                        "courses" to listOf(
                            linkedMapOf(
                                "code" to "G001",
                                "name" to "合成课",
                                "credit" to "2",
                                "statusCode" to "4",
                                "score" to "88",
                                "xh" to "202400001",
                                "xm" to "测试姓名",
                            ),
                        ),
                    ),
                ),
                "outsideCourses" to emptyList<Any>(),
                "innovationItems" to emptyList<Any>(),
                "warnings" to listOf("提示A", "提示A"),
            )

            val saved = store.save(raw)
            assertFalse(saved.containsKey("html"))
            assertFalse(saved.containsKey("xh_id"))
            val disk = file.readBytes()
            assertTrue(LocalCrypto.isEncrypted(disk))
            val diskText = disk.toString(Charsets.UTF_8)
            for (forbidden in listOf("SECRET_HTML", "SECRET_XH_ID", "202400001", "测试姓名", "合成课")) {
                assertFalse("must not persist $forbidden", diskText.contains(forbidden))
            }
            val loaded = store.load()
            assertNotNull(loaded)
            assertEquals(listOf("提示A"), loaded!!["warnings"])
            assertEquals(linkedMapOf("planTotal" to 10L), loaded["summaryCounts"])

            // 损坏密文自动备份为 .broken 并安全回退 null
            val corrupted = disk.copyOf().also { it[it.lastIndex] = (it[it.lastIndex].toInt() xor 0xFF).toByte() }
            file.writeBytes(corrupted)
            assertNull(store.load())
            assertTrue(File(root, "${CreditSnapshotStore.FILE_NAME}.broken").isFile)

            // 拒绝旧版 schemaVersion 与循环 parentId
            assertThrowsIo { store.save(linkedMapOf("schemaVersion" to 1, "nodes" to emptyList<Any>())) }
            assertThrowsIo {
                store.save(
                    linkedMapOf(
                        "schemaVersion" to 2,
                        "nodes" to listOf(
                            linkedMapOf("id" to "A", "parentId" to "B", "label" to "A"),
                            linkedMapOf("id" to "B", "parentId" to "A", "label" to "B"),
                        ),
                    ),
                )
            }

            // 悬空 parentId（如 ul<xh_id>start 容器 ID）会被强制归零为 null 且不得落盘
            val dangling = store.save(
                linkedMapOf(
                    "schemaVersion" to 2,
                    "nodes" to listOf(
                        linkedMapOf("id" to "ROOT1", "parentId" to "2024000001start", "label" to "主修"),
                    ),
                ),
            )
            val savedRoot = JsonCodec.asMap(JsonCodec.asList(dangling["nodes"])!![0])!!
            assertNull(savedRoot["parentId"])
            assertFalse(JsonCodec.stringify(dangling).contains("2024000001start"))

            // clear 同时移除快照文件及 .broken 备份
            store.save(raw)
            store.clear()
            assertFalse(file.exists())
            assertFalse(File(root, "${CreditSnapshotStore.FILE_NAME}.broken").exists())
        } finally {
            root.deleteRecursively()
        }
    }

    private fun assertThrowsIo(block: () -> Unit) {
        try {
            block()
            fail("Expected IOException")
        } catch (_: IOException) {
            // expected
        }
    }
}
