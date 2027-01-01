package org.libreomi.app.session

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.util.Log
import kotlin.math.max
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.libreomi.app.platform.AndroidLog
import org.libreomi.app.ui.pcmPeakAmplitude

/** 폰 마이크. 16 kHz 모노 PCM16을 0.1초씩 넘긴다. */
class Microphone(private val scope: CoroutineScope, private val onPcm: (ByteArray) -> Unit) {
    private var job: Job? = null

    /** 이미 켜져 있으면 그대로 둔다. 마이크를 열지 못하면 false. 권한은 부르는 쪽이 확인한다. */
    @Synchronized
    @SuppressLint("MissingPermission")
    fun start(onFailed: () -> Unit): Boolean {
        if (job?.isActive == true) return true
        val minimum = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val bufferSize = max(minimum, RATE * 2)
        val audioSource = MediaRecorder.AudioSource.DEFAULT
        // 코어가 잠깐 바빠도 넘치지 않게 1초를 둔다.
        val record = try {
            AudioRecord(
                audioSource,
                RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                bufferSize,
            )
        } catch (e: RuntimeException) {
            Log.w(AndroidLog.TAG, "task=mic.start result=init_failed source=$audioSource error=${e.javaClass.simpleName}")
            return false
        }
        if (record.state == AudioRecord.STATE_INITIALIZED) record.startRecording()
        if (record.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
            Log.w(
                AndroidLog.TAG,
                "task=mic.start result=not_recording source=$audioSource state=${record.state} recording_state=${record.recordingState}",
            )
            record.release()
            return false
        }
        Log.i(AndroidLog.TAG, "task=mic.start result=ok source=$audioSource rate=$RATE min_buf=$minimum buf_size=$bufferSize")
        job = scope.launch(Dispatchers.IO) {
            try {
                val chunk = ByteArray(CHUNK)
                var zeroChunks = 0
                var warnedAllZero = false
                while (isActive) {
                    val read = record.read(chunk, 0, chunk.size)
                    if (read <= 0) {
                        Log.w(AndroidLog.TAG, "task=mic.read result=failed code=$read")
                        onFailed()
                        break
                    }
                    if (!warnedAllZero) {
                        if (pcmPeakAmplitude(chunk, read) == 0) {
                            zeroChunks++
                            if (zeroChunks >= ZERO_WARN_CHUNKS) {
                                warnedAllZero = true
                                Log.w(
                                    AndroidLog.TAG,
                                    "task=mic.signal result=all_zero source=$audioSource chunks=$zeroChunks",
                                )
                            }
                        } else {
                            zeroChunks = 0
                        }
                    }
                    onPcm(chunk.copyOf(read))
                }
            } finally {
                record.release()
            }
        }
        return true
    }

    @Synchronized
    fun stop() {
        job?.cancel()
        job = null
    }

    private companion object {
        const val RATE = 16_000
        const val CHUNK = RATE * 2 / 10
        const val ZERO_WARN_CHUNKS = 30
    }
}
