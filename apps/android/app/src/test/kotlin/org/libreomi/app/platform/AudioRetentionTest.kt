package org.libreomi.app.platform

import java.io.File
import java.nio.file.Files
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.weft.AudioRetention
import uniffi.weft.CancelHandle
import uniffi.weft.Core
import uniffi.weft.Event
import uniffi.weft.EventListener
import uniffi.weft.LocalLlmReply
import uniffi.weft.LocalLlmRequest
import uniffi.weft.LogLevel
import uniffi.weft.LogSink
import uniffi.weft.OnDevice
import uniffi.weft.SecretStore
import uniffi.weft.SttSinkHandle
import uniffi.weft.SttStream
import uniffi.weft.VaultFolder

class AudioRetentionTest {
    private val dir = Files.createTempDirectory("weft-audio-retention").toFile()

    @After
    fun cleanUp() {
        dir.deleteRecursively()
    }

    private fun writeFile(name: String, modifiedAtMs: Long): File {
        val file = dir.resolve(name)
        file.writeBytes(byteArrayOf(1, 2, 3))
        file.setLastModified(modifiedAtMs)
        return file
    }

    @Test
    fun `보관 정책별 만료 경계를 판정한다`() {
        val base = 1_000_000_000L
        assertTrue(isAudioExpired(AudioRetention.DELETE_AFTER_TRANSCRIBE, base, base))
        assertFalse(isAudioExpired(AudioRetention.KEEP1_DAY, base, base + AUDIO_DAY_MS - 1))
        assertTrue(isAudioExpired(AudioRetention.KEEP1_DAY, base, base + AUDIO_DAY_MS))
        assertFalse(isAudioExpired(AudioRetention.KEEP7_DAYS, base, base + 7L * AUDIO_DAY_MS - 1))
        assertTrue(isAudioExpired(AudioRetention.KEEP7_DAYS, base, base + 7L * AUDIO_DAY_MS))
        assertFalse(isAudioExpired(AudioRetention.KEEP30_DAYS, base, base + 30L * AUDIO_DAY_MS - 1))
        assertTrue(isAudioExpired(AudioRetention.KEEP30_DAYS, base, base + 30L * AUDIO_DAY_MS))
        assertFalse(isAudioExpired(AudioRetention.KEEP_UNTIL_DELETED, base, base + 365L * AUDIO_DAY_MS))
        assertFalse(isAudioExpired(AudioRetention.KEEP7_DAYS, base + 5_000L, base))
    }

    @Test
    fun `만료 정리 시 Pin 보호와 대기 녹음 및 임시 파일을 건드리지 않는다`() {
        val now = 2_000_000_000L
        val oldTime = now - 8L * AUDIO_DAY_MS
        val freshTime = now - 6L * AUDIO_DAY_MS

        val expiredWav = writeFile("expired.wav", oldTime)
        val expiredRec = writeFile("expired-rec.rec", oldTime)
        val freshWav = writeFile("fresh.wav", freshTime)
        val pinnedById = writeFile("pinned-conv.wav", oldTime)
        val pinnedByName = writeFile("rec-linked-to-pin.rec", oldTime)
        val pendingRec = writeFile("pending-1.rec", oldTime)
        val recoveryPcm = writeFile(".recovery_session.pcm", oldTime)
        val pendingDotWav = writeFile(".pending-123.wav", oldTime)
        val partFile = writeFile("sd.part", oldTime)
        val textFile = writeFile("notes.txt", oldTime)

        assertEquals(
            0,
            sweepExpiredRecordings(
                dir = dir,
                policy = AudioRetention.KEEP_UNTIL_DELETED,
                nowMs = now,
                protectedIds = emptySet(),
            ),
        )
        assertTrue(expiredWav.exists())

        val removed = sweepExpiredRecordings(
            dir = dir,
            policy = AudioRetention.KEEP7_DAYS,
            nowMs = now,
            protectedIds = setOf("pinned-conv", "pending-1"),
            protectedFileNames = setOf("rec-linked-to-pin.rec"),
        )
        assertEquals(2, removed)
        assertFalse(expiredWav.exists())
        assertFalse(expiredRec.exists())
        assertTrue(freshWav.exists())
        assertTrue(pinnedById.exists())
        assertTrue(pinnedByName.exists())
        assertTrue(pendingRec.exists())
        assertTrue(recoveryPcm.exists())
        assertTrue(pendingDotWav.exists())
        assertTrue(partFile.exists())
        assertTrue(textFile.exists())
        assertEquals(0, sweepExpiredRecordings(dir.resolve("missing"), AudioRetention.KEEP1_DAY, now, emptySet()))
    }

    @Test
    fun `코어 기본 보관 정책은 7일이고 Pin 된 대화의 원음 파일명을 보호한다`() {
        val core = Core.open(
            dir.path,
            object : SecretStore {
                override fun get(key: String): String? = null
                override fun set(key: String, value: String) = Unit
            },
            object : VaultFolder {
                override fun read(path: String): ByteArray? = null
                override fun write(path: String, bytes: ByteArray) = Unit
                override fun delete(path: String) = Unit
            },
            object : OnDevice {
                override fun openStt(model: String, language: String, sink: SttSinkHandle, diarizeLive: Boolean): SttStream =
                    throw UnsupportedOperationException()
                override fun complete(model: String, request: LocalLlmRequest, cancel: CancelHandle) =
                    LocalLlmReply("{}")
                override fun maxInputChars(model: String) = 4_000u
                override fun hasLlm(model: String) = false
            },
            object : EventListener {
                override fun onEvent(event: Event) = Unit
            },
            object : LogSink {
                override fun log(level: LogLevel, message: String) = Unit
            },
        )
        try {
            assertEquals(AudioRetention.KEEP7_DAYS, core.settings().audioRetention)
            val recordingsDir = dir.resolve("recordings").apply { mkdirs() }
            val now = System.currentTimeMillis()
            val oldTime = now - 10L * AUDIO_DAY_MS
            val pinnedFile = recordingsDir.resolve("pinned-conv.wav").apply {
                writeBytes(byteArrayOf(0, 1))
                setLastModified(oldTime)
            }
            val unpinnedFile = recordingsDir.resolve("old-conv.wav").apply {
                writeBytes(byteArrayOf(0, 1))
                setLastModified(oldTime)
            }
            core.setConversationPinned("pinned-conv", true)

            val removed = sweepCoreRecordings(core, recordingsDir, AudioRetention.KEEP7_DAYS, now)
            assertEquals(1, removed)
            assertTrue(pinnedFile.exists())
            assertFalse(unpinnedFile.exists())
        } finally {
            core.shutdown()
            core.close()
        }
    }
}
