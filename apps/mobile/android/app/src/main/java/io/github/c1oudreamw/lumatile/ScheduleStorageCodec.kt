package io.github.c1oudreamw.lumatile

import java.io.IOException

/**
 * Room `schedules.payload` 列的应用层加密编解码器。
 * 保持 Room schema version 1 不变；读取时自动识别旧版明文 JSON 并标记需原地加密迁移。
 */
internal class ScheduleStorageCodec(private val crypto: LocalCrypto) {
    data class DecodedPayload(
        val plaintext: String,
        val needsMigration: Boolean,
    )

    fun encode(plaintextJson: String): String = crypto.encryptText(PURPOSE, plaintextJson)

    fun decode(stored: String): DecodedPayload = when {
        LocalCrypto.isEncryptedText(stored) -> DecodedPayload(
            plaintext = crypto.decryptText(PURPOSE, stored),
            needsMigration = false,
        )
        stored.trimStart('\uFEFF').trimStart().startsWith("{") -> DecodedPayload(
            plaintext = stored,
            needsMigration = true,
        )
        else -> throw IOException("课表存储格式无效")
    }

    companion object {
        const val PURPOSE = "schedules"
    }
}
