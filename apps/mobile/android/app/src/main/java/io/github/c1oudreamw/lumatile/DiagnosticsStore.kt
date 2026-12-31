package io.github.c1oudreamw.lumatile

import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption.ATOMIC_MOVE
import java.nio.file.StandardCopyOption.REPLACE_EXISTING
import java.time.Duration
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneOffset
import java.time.format.DateTimeParseException
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.ExecutionException
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong

internal const val DIAGNOSTIC_SNAPSHOT_BYTES = 496 * 1024
private const val FILE_BYTES = 2 * 1024 * 1024
private const val TOTAL_BYTES = 10 * 1024 * 1024
private const val MAX_EVENTS = 4096
private const val DISABLED = 1L
private val retention = Duration.ofDays(7)
private val filename = Regex("([0-9]{4}-[0-9]{2}-[0-9]{2})_([0-9]{8})\\.jsonl")
private val temporaryFilename = Regex("\\.diagnostics-[0-9]+\\.tmp")

internal data class DiagnosticSettings(val enabled: Boolean, val bytes: Long?)
internal data class FrozenDiagnostics(val id: String, val contents: String)

internal class DiagnosticsStore(
    private val root: File,
    private val disabledFile: File,
    private val now: () -> Instant = Instant::now,
) {
    private val generation = AtomicLong(if (disabledFile.exists()) DISABLED else 0)
    private val lock = Any()
    private var active: File? = null
    private var frozen: FrozenDiagnostics? = null
    private val worker = ThreadPoolExecutor(
        1, 1, 0L, TimeUnit.MILLISECONDS, ArrayBlockingQueue(256),
        { work -> Thread(work, "lumatile-diagnostics").apply { isDaemon = true } },
    )

    init {
        worker.execute {
            discardDiskFailure {
                synchronized(lock) {
                    disabledFile.parentFile?.let(::cleanTemporaryFiles)
                    prune(now())
                }
            }
        }
    }

    fun record(fields: Map<String, Any?>) {
        val epoch = generation.get()
        if (epoch and DISABLED != 0L) return
        val line = DiagnosticEvent.encode(fields, now()) ?: return
        try {
            worker.execute {
                discardDiskFailure {
                    synchronized(lock) {
                        if (generation.get() == epoch) append(line)
                    }
                }
            }
        } catch (_: RejectedExecutionException) {
            // 诊断不阻塞教务任务、原生界面或小组件。
        }
    }

    fun settings(enabled: Boolean? = null): DiagnosticSettings = synchronized(lock) {
        val epoch = generation.get()
        if (enabled != null && enabled != (epoch and DISABLED == 0L)) {
            if (enabled) {
                Files.deleteIfExists(disabledFile.toPath())
            } else {
                atomicWrite(disabledFile, byteArrayOf(1))
            }
            generation.set(((epoch + 2) and DISABLED.inv()) or if (enabled) 0L else DISABLED)
        }
        val bytes = try { prune(now()) } catch (_: IOException) { null } catch (_: SecurityException) { null }
        DiagnosticSettings(generation.get() and DISABLED == 0L, bytes)
    }

    fun clear(): DiagnosticSettings = synchronized(lock) {
        generation.addAndGet(2)
        active = null
        frozen = null
        var failure: IOException? = try { cleanTemporaryFiles(root); null } catch (error: IOException) { error }
        files().forEach { log ->
            try { Files.deleteIfExists(log.file.toPath()) } catch (error: IOException) { failure = error }
        }
        failure?.let { throw it }
        DiagnosticSettings(generation.get() and DISABLED == 0L, 0)
    }

    fun freeze(hours: Int): FrozenDiagnostics {
        require(hours in DiagnosticEvent.ranges)
        try {
            worker.submit {}.get()
        } catch (_: RejectedExecutionException) {
            // 队满仍可预览已落盘的事件。
        } catch (_: ExecutionException) { }
        return synchronized(lock) {
            frozen = null
            val end = now()
            prune(end)
            val cutoff = end.minus(Duration.ofHours(hours.toLong()))
            val lines = files().filter { it.day >= day(cutoff) }.flatMap { log ->
                readLines(log.file).filter { it.time >= cutoff && it.time <= end }
            }
            FrozenDiagnostics(DiagnosticEvent.trace(), packDiagnostics(lines, hours)).also { frozen = it }
        }
    }

    fun snapshot(id: String): FrozenDiagnostics? = synchronized(lock) { frozen?.takeIf { it.id == id } }

    fun release(id: String) = synchronized(lock) {
        if (frozen?.id == id) frozen = null
    }

    fun save(id: String, write: (String) -> Unit): Boolean = synchronized(lock) {
        val contents = frozen?.takeIf { it.id == id }?.contents ?: return@synchronized false
        write(contents)
        true
    }

    private data class LogFile(val file: File, val day: LocalDate, val index: Int, val size: Long)

    private fun files(): List<LogFile> {
        if (!root.exists()) return emptyList()
        val entries = root.listFiles() ?: throw IOException("diagnostics directory unavailable")
        return entries.mapNotNull { file ->
            val match = filename.matchEntire(file.name) ?: return@mapNotNull null
            if (!Files.isRegularFile(file.toPath(), java.nio.file.LinkOption.NOFOLLOW_LINKS)) return@mapNotNull null
            val date = try { LocalDate.parse(match.groupValues[1]) } catch (_: DateTimeParseException) { return@mapNotNull null }
            LogFile(file, date, match.groupValues[2].toInt(), file.length())
        }.sortedBy { it.file.name }
    }

    private fun remove(file: File) {
        Files.deleteIfExists(file.toPath())
        if (active == file) active = null
    }

    private fun prune(now: Instant, incoming: Int = 0): Long {
        cleanTemporaryFiles(root)
        val cutoff = now.minus(retention)
        val day = day(cutoff)
        val live = mutableListOf<LogFile>()
        var total = 0L
        for (log in files()) {
            if (log.day < day || log.day > day(now).plusDays(1) || log.size > FILE_BYTES) {
                remove(log.file)
                continue
            }
            if (log.day == day) {
                val retained = readLines(log.file).filter { it.time >= cutoff }
                if (retained.isEmpty()) {
                    remove(log.file)
                    continue
                }
                val bytes = retained.joinToString("\n", postfix = "\n") { it.json }.toByteArray(Charsets.UTF_8)
                if (bytes.size.toLong() != log.size) atomicWrite(log.file, bytes)
                live += log.copy(size = bytes.size.toLong())
                total += bytes.size
            } else {
                live += log
                total += log.size
            }
        }
        for (log in live) {
            if (total + incoming <= TOTAL_BYTES) break
            remove(log.file)
            total -= log.size
        }
        return total
    }

    private fun append(line: DiagnosticLine) {
        val now = now()
        if (line.time < now.minus(retention)) return
        val bytes = (line.json + "\n").toByteArray(Charsets.UTF_8)
        prune(now, bytes.size)
        if (!root.isDirectory && !root.mkdirs()) throw IOException("diagnostics directory unavailable")
        val date = day(line.time)
        val current = active?.takeIf { it.name.startsWith("${date}_") && it.isFile && it.length() + bytes.size <= FILE_BYTES }
        active = null
        val file = current ?: run {
            val index = (files().lastOrNull { it.day == date }?.index ?: -1) + 1
            File(root, "${date}_${index.toString().padStart(8, '0')}.jsonl").also {
                if (!it.createNewFile()) throw IOException("diagnostics file already exists")
            }
        }
        // 发生短写后，不再追加到这份文件，读取时跳过其不完整尾行。
        file.appendBytes(bytes)
        active = file
    }

    private fun day(instant: Instant): LocalDate = instant.atOffset(ZoneOffset.UTC).toLocalDate()
}

private fun cleanTemporaryFiles(root: File) {
    if (!root.exists()) return
    val entries = root.listFiles() ?: throw IOException("diagnostics directory unavailable")
    for (file in entries) {
        if (temporaryFilename.matches(file.name) && Files.isRegularFile(file.toPath(), java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
            Files.deleteIfExists(file.toPath())
        }
    }
}

private fun readLines(file: File): List<DiagnosticLine> {
    val bytes = file.inputStream().use { input ->
        val buffer = ByteArray(file.length().coerceAtMost(FILE_BYTES.toLong()).toInt())
        var count = 0
        while (count < buffer.size) {
            val n = input.read(buffer, count, buffer.size - count)
            if (n < 0) break
            count += n
        }
        buffer.copyOf(count)
    }
    val lines = ArrayList<DiagnosticLine>()
    var start = 0
    for (end in bytes.indices) {
        if (bytes[end] != '\n'.code.toByte()) continue
        val size = end - start
        if (size in 1..DIAGNOSTIC_LINE_BYTES) {
            DiagnosticEvent.read(String(bytes, start, size, Charsets.UTF_8))?.let(lines::add)
        }
        start = end + 1
    }
    return lines
}

private fun atomicWrite(path: File, bytes: ByteArray) {
    val parent = path.parentFile ?: throw IOException("diagnostics directory unavailable")
    if (!parent.isDirectory && !parent.mkdirs()) throw IOException("diagnostics directory unavailable")
    val temp = File.createTempFile(".diagnostics-", ".tmp", parent)
    try {
        temp.outputStream().use { file -> file.write(bytes); file.fd.sync() }
        Files.move(temp.toPath(), path.toPath(), ATOMIC_MOVE, REPLACE_EXISTING)
    } finally {
        temp.delete()
    }
}

private inline fun discardDiskFailure(write: () -> Unit) {
    try { write() } catch (_: IOException) { } catch (_: SecurityException) { }
}

internal fun packDiagnostics(input: List<DiagnosticLine>, hours: Int, maxBytes: Int = DIAGNOSTIC_SNAPSHOT_BYTES): String {
    val lines = input.sortedBy { it.time }
    val prefix = """{"schemaVersion":1,"rangeHours":$hours,"truncated":"""
    var remaining = maxBytes - prefix.length - """false,"events":[]}""".length
    val traces = lines.filter { it.important }.mapTo(HashSet()) { it.trace }
    val chosen = BooleanArray(lines.size)
    val sizes = lines.map { it.json.toByteArray(Charsets.UTF_8).size }
    var count = 0
    for (priority in 0..2) {
        for (index in lines.indices.reversed()) {
            val line = lines[index]
            val rank = if (line.important) 0 else if (line.trace in traces) 1 else 2
            val size = sizes[index] + if (count == 0) 0 else 1
            if (priority == rank && count < MAX_EVENTS && size <= remaining) {
                chosen[index] = true
                remaining -= size
                count++
            }
        }
    }
    val data = lines.filterIndexed { index, _ -> chosen[index] }.joinToString(",") { it.json }
    return """$prefix${count != lines.size},"events":[$data]}"""
}
