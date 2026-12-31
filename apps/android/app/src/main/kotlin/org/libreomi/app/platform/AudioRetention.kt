package org.libreomi.app.platform

import java.io.File
import uniffi.weft.AudioRetention
import uniffi.weft.Core
import uniffi.weft.CoreException
import uniffi.weft.State

internal const val AUDIO_DAY_MS = 86_400_000L

private val AUDIO_EXTENSIONS = setOf("opus", "wav", "m4a", "caf", "flac", "mp3", "ogg", "aac", "rec")

/** 지정한 보관 정책에 따라 원본 오디오 파일이 만료됐는지 판정한다. */
fun isAudioExpired(policy: AudioRetention, modifiedAtMs: Long, nowMs: Long): Boolean = when (policy) {
    AudioRetention.DELETE_AFTER_TRANSCRIBE -> true
    AudioRetention.KEEP_UNTIL_DELETED -> false
    AudioRetention.KEEP1_DAY -> nowMs > modifiedAtMs && nowMs - modifiedAtMs >= AUDIO_DAY_MS
    AudioRetention.KEEP7_DAYS -> nowMs > modifiedAtMs && nowMs - modifiedAtMs >= 7L * AUDIO_DAY_MS
    AudioRetention.KEEP30_DAYS -> nowMs > modifiedAtMs && nowMs - modifiedAtMs >= 30L * AUDIO_DAY_MS
}

/**
 * 만료된 보관 오디오 파일을 정리하고 삭제한 개수를 반환한다.
 * 고정(Pin)된 대화·미전사 대기 녹음·임시 dotfile(`.recovery_session.pcm`, `.pending-*.wav`)·`.part`는 제외한다.
 */
fun sweepExpiredRecordings(
    dir: File,
    policy: AudioRetention,
    nowMs: Long,
    protectedIds: Set<String>,
    protectedFileNames: Set<String> = emptySet(),
): Int {
    if (policy == AudioRetention.KEEP_UNTIL_DELETED || !dir.isDirectory) return 0
    val files = dir.listFiles() ?: return 0
    var removed = 0
    for (file in files) {
        if (!file.isFile) continue
        val name = file.name
        if (name.startsWith(".")) continue
        if (file.extension.lowercase() !in AUDIO_EXTENSIONS) continue
        if (name in protectedFileNames || file.nameWithoutExtension in protectedIds) continue
        if (isAudioExpired(policy, file.lastModified(), nowMs) && file.delete()) {
            removed++
        }
    }
    return removed
}

/**
 * 코어의 고정(Pin) 보호 대화 및 미전사 대기 녹음 목록을 읽어 만료된 오디오 파일을 정리한다.
 * 녹음·처리 진행 중이거나 보호 목록 조회에 실패하면 안전을 위해 삭제하지 않고 0을 반환한다.
 */
fun sweepCoreRecordings(
    core: Core,
    recordingsDir: File,
    policy: AudioRetention,
    nowMs: Long = System.currentTimeMillis(),
    onSkipped: (CoreException) -> Unit = {},
): Int {
    if (policy == AudioRetention.KEEP_UNTIL_DELETED) return 0
    val protectedIds = mutableSetOf<String>()
    val protectedFileNames = mutableSetOf<String>()
    try {
        if (core.session().state != State.IDLE) return 0
        for (pinnedId in core.pinnedConversationIds()) {
            protectedIds += pinnedId
            core.retainedAudioPath(pinnedId)?.let { path ->
                protectedFileNames += File(path).name
            }
        }
        for (pending in core.recordings()) {
            protectedIds += pending.id
        }
    } catch (e: CoreException) {
        onSkipped(e)
        return 0
    }
    return sweepExpiredRecordings(recordingsDir, policy, nowMs, protectedIds, protectedFileNames)
}
