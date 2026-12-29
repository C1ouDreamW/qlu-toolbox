package io.github.c1oudreamw.lumatile

import java.io.File
import java.io.IOException
import java.io.OutputStream

/**
 * 管理 24 小时临时成绩文件的加密落盘与按需一次性明文分享副本。
 * 私有目录 `grade-artifacts/` 中仅保存 `LMT1` 密文 `.enc`（兼容读取尚未过期的旧版 `.xlsx`），
 * `grade-shares/` 仅在点击分享时写入单一临时明文副本，并在下次分享、释放或过期清理时清除。
 */
internal class GradeArtifactStore(
    val artifactDirectory: File,
    val shareDirectory: File,
    private val crypto: LocalCrypto,
) {
    private fun purpose(artifactId: String): String = "grade-artifact:$artifactId"
    private fun encryptedFile(artifactId: String): File = File(artifactDirectory, "$artifactId.enc")
    private fun legacyFile(artifactId: String): File = File(artifactDirectory, "$artifactId.xlsx")

    fun writeEncrypted(artifactId: String, sourcePlainFile: File): Long {
        if (!artifactDirectory.exists() && !artifactDirectory.mkdirs()) {
            throw IOException("无法创建成绩缓存目录")
        }
        val plaintext = sourcePlainFile.readBytes()
        val encrypted = crypto.encrypt(purpose(artifactId), plaintext)
        LocalCrypto.atomicWrite(encryptedFile(artifactId), encrypted)
        sourcePlainFile.delete()
        legacyFile(artifactId).delete()
        return plaintext.size.toLong()
    }

    fun hasArtifact(artifactId: String): Boolean =
        encryptedFile(artifactId).isFile || legacyFile(artifactId).isFile

    fun readDecryptedBytes(artifactId: String): ByteArray? {
        val enc = encryptedFile(artifactId)
        if (enc.isFile) {
            return crypto.decrypt(purpose(artifactId), enc.readBytes())
        }
        val legacy = legacyFile(artifactId)
        if (legacy.isFile) {
            return legacy.readBytes()
        }
        return null
    }

    fun copyDecryptedTo(artifactId: String, output: OutputStream): Boolean {
        val bytes = readDecryptedBytes(artifactId) ?: return false
        output.write(bytes)
        output.flush()
        return true
    }

    fun <T> withDecryptedTempFile(artifactId: String, tempDir: File, block: (File) -> T): T {
        val bytes = readDecryptedBytes(artifactId) ?: throw IOException("ARTIFACT_UNAVAILABLE")
        if (!tempDir.exists() && !tempDir.mkdirs()) {
            throw IOException("无法创建临时解密目录")
        }
        val temp = File.createTempFile("grade-read-", ".xlsx", tempDir)
        try {
            temp.writeBytes(bytes)
            return block(temp)
        } finally {
            temp.delete()
        }
    }

    fun prepareShareFile(artifactId: String, displayName: String?): File? {
        val bytes = readDecryptedBytes(artifactId) ?: return null
        clearShareDirectory()
        if (!shareDirectory.exists() && !shareDirectory.mkdirs()) {
            throw IOException("无法创建分享临时目录")
        }
        val target = File(shareDirectory, safeXlsxName(displayName))
        LocalCrypto.atomicWrite(target, bytes)
        return target
    }

    fun deleteArtifact(artifactId: String) {
        encryptedFile(artifactId).delete()
        legacyFile(artifactId).delete()
        clearShareDirectory()
    }

    fun clearShareDirectory() {
        shareDirectory.listFiles()?.forEach { file ->
            if (file.isFile) file.delete()
        }
    }

    companion object {
        fun safeXlsxName(displayName: String?): String {
            val cleaned = (displayName ?: "")
                .replace(Regex("[^\\p{L}\\p{N}._-]"), "_")
                .trim('_', '.')
                .take(115)
            val base = cleaned.ifEmpty { "成绩" }
            return if (base.lowercase().endsWith(".xlsx")) base else "$base.xlsx"
        }
    }
}
