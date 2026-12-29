package io.github.c1oudreamw.lumatile

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.util.Base64
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal fun interface SecretKeyProvider {
    fun getOrCreateKey(): SecretKey
}

internal class AndroidKeystoreKeyProvider(private val alias: String) : SecretKeyProvider {
    private val lock = Any()

    override fun getOrCreateKey(): SecretKey = synchronized(lock) {
        try {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            val existing = keyStore.getKey(alias, null) as? SecretKey
            if (existing != null) return existing
            val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
            val spec = KeyGenParameterSpec.Builder(
                alias,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setRandomizedEncryptionRequired(true)
                .build()
            generator.init(spec)
            generator.generateKey()
        } catch (error: GeneralSecurityException) {
            throw IOException("无法初始化本地加密主密钥", error)
        } catch (error: IOException) {
            throw IOException("无法访问系统密钥库", error)
        }
    }

    companion object {
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    }
}

/**
 * 本地 AES-256-GCM 加密器。
 * 容器格式：`LMT1`(4B) || version=1(1B) || iv(12B) || ciphertext || tag(16B)。
 * 文本格式：`LMT1:` + Base64(NO_WRAP)。
 * AAD 绑定 `${applicationId}:$purpose`，防止跨渠道或跨用途密文替换。
 */
internal class LocalCrypto(
    private val applicationId: String,
    private val keyProvider: SecretKeyProvider,
) {
    fun encrypt(purpose: String, plaintext: ByteArray): ByteArray {
        val key = keyProvider.getOrCreateKey()
        val aad = buildAad(purpose)
        try {
            // Android Keystore 在 randomizedEncryptionRequired=true 时禁止传入调用方 IV。
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, key)
            cipher.updateAAD(aad)
            val iv = cipher.iv
            if (iv == null || iv.size != IV_LEN) {
                throw IOException("加密随机数长度无效")
            }
            val ciphertextWithTag = cipher.doFinal(plaintext)
            val out = ByteArray(HEADER_LEN + ciphertextWithTag.size)
            System.arraycopy(ENVELOPE_MAGIC, 0, out, 0, ENVELOPE_MAGIC.size)
            out[ENVELOPE_MAGIC.size] = ENVELOPE_VERSION
            System.arraycopy(iv, 0, out, ENVELOPE_MAGIC.size + 1, IV_LEN)
            System.arraycopy(ciphertextWithTag, 0, out, HEADER_LEN, ciphertextWithTag.size)
            return out
        } catch (error: GeneralSecurityException) {
            throw IOException("本地数据加密失败", error)
        }
    }

    fun decrypt(purpose: String, envelope: ByteArray): ByteArray {
        if (envelope.size < HEADER_LEN + TAG_LEN) {
            throw IOException("加密数据长度无效")
        }
        if (!isEncrypted(envelope) || envelope[ENVELOPE_MAGIC.size] != ENVELOPE_VERSION) {
            throw IOException("加密数据格式或版本不受支持")
        }
        val key = keyProvider.getOrCreateKey()
        val aad = buildAad(purpose)
        val ivStart = ENVELOPE_MAGIC.size + 1
        val iv = envelope.copyOfRange(ivStart, HEADER_LEN)
        val body = envelope.copyOfRange(HEADER_LEN, envelope.size)
        try {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, iv))
            cipher.updateAAD(aad)
            return cipher.doFinal(body)
        } catch (error: GeneralSecurityException) {
            throw IOException("本地数据解密校验失败", error)
        }
    }

    fun encryptText(purpose: String, plaintext: String): String {
        val envelope = encrypt(purpose, plaintext.toByteArray(Charsets.UTF_8))
        return TEXT_PREFIX + Base64.getEncoder().encodeToString(envelope)
    }

    fun decryptText(purpose: String, encoded: String): String {
        if (!isEncryptedText(encoded)) {
            throw IOException("加密文本格式无效")
        }
        val envelope = try {
            Base64.getDecoder().decode(encoded.substring(TEXT_PREFIX.length))
        } catch (error: IllegalArgumentException) {
            throw IOException("加密文本编码无效", error)
        }
        return String(decrypt(purpose, envelope), Charsets.UTF_8)
    }

    private fun buildAad(purpose: String): ByteArray =
        "$applicationId:$purpose".toByteArray(Charsets.UTF_8)

    companion object {
        val ENVELOPE_MAGIC = byteArrayOf('L'.code.toByte(), 'M'.code.toByte(), 'T'.code.toByte(), '1'.code.toByte())
        const val ENVELOPE_VERSION: Byte = 1
        const val IV_LEN = 12
        const val TAG_LEN = 16
        const val TAG_BITS = 128
        const val HEADER_LEN = 4 + 1 + IV_LEN
        const val TEXT_PREFIX = "LMT1:"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"

        @Volatile
        private var instance: LocalCrypto? = null

        fun default(context: Context): LocalCrypto = instance ?: synchronized(this) {
            instance ?: run {
                val appId = BuildConfig.APPLICATION_ID
                val alias = "lumatile.local.master.$appId"
                LocalCrypto(appId, AndroidKeystoreKeyProvider(alias)).also { instance = it }
            }
        }

        fun isEncrypted(bytes: ByteArray): Boolean =
            bytes.size >= ENVELOPE_MAGIC.size &&
                ENVELOPE_MAGIC.indices.all { bytes[it] == ENVELOPE_MAGIC[it] }

        fun isEncryptedText(value: String): Boolean = value.startsWith(TEXT_PREFIX)

        fun atomicWrite(target: File, data: ByteArray) {
            val parent = target.parentFile ?: File(".")
            if (!parent.exists() && !parent.mkdirs()) {
                throw IOException("无法创建目标目录")
            }
            val tmp = File(parent, ".${target.name}.${UUID.randomUUID()}.tmp")
            var succeeded = false
            try {
                FileOutputStream(tmp).use { output ->
                    output.write(data)
                    output.flush()
                    output.fd.sync()
                }
                try {
                    Files.move(
                        tmp.toPath(),
                        target.toPath(),
                        StandardCopyOption.REPLACE_EXISTING,
                        StandardCopyOption.ATOMIC_MOVE,
                    )
                } catch (_: AtomicMoveNotSupportedException) {
                    Files.move(tmp.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING)
                }
                succeeded = true
            } finally {
                if (!succeeded && tmp.exists()) {
                    tmp.delete()
                }
            }
        }

        fun backupBroken(file: File) {
            if (!file.exists()) return
            var backup = File(file.parentFile, "${file.name}.broken")
            if (backup.exists()) {
                backup = File(file.parentFile, "${file.name}.broken.${UUID.randomUUID()}")
            }
            if (!file.renameTo(backup)) {
                file.delete()
            }
        }
    }
}
