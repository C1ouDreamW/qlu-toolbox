package io.github.c1oudreamw.lumatile

import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.time.Instant
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class DiagnosticsStoreTest {
    @Test fun recordsTheFirstExportOutcomeEvenIfTheActivityHasClosedAndKeepsSaveRetries() {
        for (terminal in listOf("cancelled", "interrupted", "error")) {
            val state = GradeExportDiagnosticState()
            assertTrue(state.shouldRecord(terminal, if (terminal == "error") "failed" else terminal))
            assertFalse(state.shouldRecord("artifact_ready", "artifact_ready"))
        }
        val completed = GradeExportDiagnosticState()
        assertTrue(completed.shouldRecord("status", "validating"))
        // 任务先完成，页面销毁时没有发出中断；迟到的成功回调仍是首次终态。
        assertTrue(completed.shouldRecord("artifact_ready", "artifact_ready"))
        assertFalse(completed.shouldRecord("artifact_ready", "artifact_ready"))
        assertTrue(completed.shouldRecord("error", "artifact_ready"))
        assertTrue(completed.shouldRecord("save_cancelled", "artifact_ready"))
        assertTrue(completed.shouldRecord("artifact_saved", "success"))
    }

    @Test fun limitsMonotonicDurationsAndRecordsOnlyCreditWarningPresence() {
        assertEquals(0L, diagnosticDuration(10L, 0L))
        assertEquals(12L, diagnosticDuration(5_000L, 12_345_678L))
        assertEquals(86_400_000L, diagnosticDuration(0L, Long.MAX_VALUE))
        assertEquals("succeeded", creditCollectionOutcome(emptyList<String>()))
        for (channel in listOf("api", "webview")) {
            val outcome = creditCollectionOutcome(listOf("SyntheticSensitiveWarning"))
            val fields = DiagnosticEvent.record(DiagnosticEvent.trace(), "credits", "collect", outcome, "invalid_response", channel, durationMs = 12L)
            assertEquals("partial", fields["event"])
            assertEquals("warn", fields["level"])
            val json = checkNotNull(DiagnosticEvent.encode(fields, Instant.EPOCH)).json
            assertFalse(json.contains("SyntheticSensitiveWarning"))
            assertTrue(json.contains("\"durationMs\":12"))
        }
    }

    @get:Rule val temporary = TemporaryFolder()
    private val time = Instant.parse("2026-12-31T08:00:02Z")

    private fun fixture(): List<Map<String, Any?>> {
        val json = checkNotNull(javaClass.getResourceAsStream("/diagnostics-v1.json")).use { it.readBytes() }
        return checkNotNull(JsonCodec.asList(JsonCodec.parseObject(json)["events"])).map { checkNotNull(JsonCodec.asMap(it)) }
    }

    private fun events(contents: String) = JsonCodec.asList(JsonCodec.parseObject(contents)["events"]).orEmpty()

    @Test fun sharedFixtureAndPriorityPacking() {
        val fixture = fixture()
        val lines = fixture.map { checkNotNull(DiagnosticEvent.read(JsonCodec.stringify(it))) }
        val full = packDiagnostics(lines.reversed(), 24)
        assertEquals(fixture, events(full))
        val later = lines.first().copy(time = time.plusSeconds(1), trace = DiagnosticEvent.trace())
        val reduced = JsonCodec.parseObject(packDiagnostics(lines + later, 24, full.length))
        assertEquals(true, reduced["truncated"])
        assertEquals(fixture, reduced["events"])
        assertNull(DiagnosticEvent.read(JsonCodec.stringify(fixture.first() + ("name" to "SyntheticSensitiveName"))))
    }

    @Test fun skipsBrokenAndPartialLinesAndRemovesExpiredFiles() {
        val root = temporary.newFolder()
        val file = File(root, "2026-12-31_00000000.jsonl")
        val fixture = fixture().map(JsonCodec::stringify)
        file.writeText("${fixture[0]}\n{broken}\n${fixture[2]}\n${fixture[3]}")
        val expired = File(root, "2026-12-30_00000000.jsonl").apply { writeText("{}\n") }
        val store = DiagnosticsStore(root, File(root, "disabled")) { Instant.parse("2027-01-07T08:00:00.500Z") }
        assertEquals(listOf(this.fixture()[2]), events(store.freeze(168).contents))
        assertFalse(expired.exists())
    }

    @Test fun disabledClearAndSaveDoNotCrossChannelOrTouchAnExport() {
        val root = temporary.newFolder()
        val debug = File(root, "debug")
        val stable = File(root, "stable")
        val store = DiagnosticsStore(File(debug, "logs"), File(debug, "disabled")) { time }
        val other = DiagnosticsStore(File(stable, "logs"), File(stable, "disabled")) { time }
        val fields = fixture().first() - "timestamp"
        store.record(fields)
        other.record(fields)
        val snapshot = store.freeze(24)
        val stableSnapshot = other.freeze(24)
        assertEquals(1, events(snapshot.contents).size)
        val export = temporary.newFile()
        assertTrue(store.save(snapshot.id, export::writeText))
        assertFalse(store.settings(false).enabled)
        store.record(fields)
        assertEquals(0L, store.clear().bytes)
        assertFalse(store.save(snapshot.id, export::writeText))
        assertEquals(snapshot.contents, export.readText())
        assertNotNull(other.snapshot(stableSnapshot.id))
        assertFalse(DiagnosticsStore(File(debug, "logs"), File(debug, "disabled")).settings().enabled)
        assertTrue(events(store.freeze(24).contents).isEmpty())
    }

    @Test fun concurrentWritersBeforeClearCannotRestoreOldEvents() {
        val root = temporary.newFolder()
        val enteringClock = CountDownLatch(2)
        val releaseClock = CountDownLatch(1)
        val store = DiagnosticsStore(root, File(root, "disabled")) {
            if (Thread.currentThread().name.startsWith("diagnostic-producer")) {
                enteringClock.countDown()
                check(releaseClock.await(5, TimeUnit.SECONDS))
            }
            time
        }
        val executor = Executors.newFixedThreadPool(2) { Thread(it, "diagnostic-producer") }
        try {
            val fields = fixture().first() - "timestamp"
            val writers = List(2) { executor.submit { store.record(fields) } }
            assertTrue(enteringClock.await(5, TimeUnit.SECONDS))
            store.clear()
            releaseClock.countDown()
            writers.forEach { it.get(5, TimeUnit.SECONDS) }
            assertTrue(events(store.freeze(24).contents).isEmpty())
        } finally {
            releaseClock.countDown()
            executor.shutdownNow()
        }
    }

    @Test fun diskAndExportFailuresDoNotPropagateIntoProducers() {
        val blockedDirectory = temporary.newFile()
        val store = DiagnosticsStore(blockedDirectory, File(temporary.newFolder(), "disabled")) { time }
        store.record(fixture().first() - "timestamp")
        assertThrows(IOException::class.java) { store.freeze(24) }
        val disabled = store.settings(false)
        assertFalse(disabled.enabled)
        assertNull(disabled.bytes)
        val ready = DiagnosticsStore(temporary.newFolder(), temporary.newFile()) { time }
        val before = ready.freeze(24)
        assertThrows(IOException::class.java) { ready.save(before.id) { throw IOException("simulated full disk") } }
        assertEquals(before, ready.snapshot(before.id))
    }

    @Test fun cleansInterruptedDiagnosticWritesWithoutDeletingUnrelatedFiles() {
        val root = temporary.newFolder()
        val orphan = File(root, ".diagnostics-1928.tmp").apply { writeText(JsonCodec.stringify(fixture().first())) }
        val keep = File(root, "keep.tmp").apply { writeText("unrelated") }
        val store = DiagnosticsStore(root, File(temporary.newFolder(), "disabled")) { time }
        store.freeze(24)
        assertFalse(orphan.exists())
        orphan.writeText(JsonCodec.stringify(fixture().first()))
        store.clear()
        assertFalse(orphan.exists())
        assertTrue(keep.exists())
    }

    @Test fun rotatesAcrossDaysAndCapacity() {
        val root = temporary.newFolder()
        var clock = time
        val store = DiagnosticsStore(root, File(root, "disabled")) { clock }
        val fields = fixture().first() - "timestamp"
        store.record(fields)
        store.freeze(24)
        val before = checkNotNull(root.listFiles()).single()
        clock = time.plusSeconds(24 * 60 * 60)
        store.record(fields)
        assertEquals(2, events(store.freeze(72).contents).size)
        assertTrue(root.listFiles().orEmpty().any { it.name.startsWith("2027-01-01_") })
        val max = 2L * 1024 * 1024
        val debugFile = File(root, "2027-01-01_00000000.jsonl")
        for (index in 0..4) {
            val file = if (index == 0) debugFile else File(root, "2027-01-01_0000000$index.jsonl")
            RandomAccessFile(file, "rw").use { it.setLength(max) }
        }
        store.record(fields)
        store.freeze(72)
        assertFalse(before.exists())
        assertTrue(root.listFiles().orEmpty().all { it.length() <= max })
        assertTrue(root.listFiles().orEmpty().sumOf { it.length() } <= 5 * max)
    }
}
