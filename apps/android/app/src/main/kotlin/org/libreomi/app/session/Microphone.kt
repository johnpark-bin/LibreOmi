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

/** 폰 마이크. 16 kHz 모노 PCM16을 0.1초씩 넘긴다. */
class Microphone(private val scope: CoroutineScope, private val onPcm: (ByteArray) -> Unit) {
    private var job: Job? = null

    /** 이미 켜져 있으면 그대로 둔다. 마이크를 열지 못하면 false. 권한은 부르는 쪽이 확인한다. */
    @Synchronized
    @SuppressLint("MissingPermission")
    fun start(onFailed: () -> Unit): Boolean {
        if (job?.isActive == true) return true
        val minimum = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        // 코어가 잠깐 바빠도 넘치지 않게 1초를 둔다.
        val record = try {
            AudioRecord(
                MediaRecorder.AudioSource.DEFAULT,
                RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                max(minimum, RATE * 2),
            )
        } catch (_: IllegalArgumentException) {
            return false
        }
        if (record.state == AudioRecord.STATE_INITIALIZED) record.startRecording()
        if (record.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
            record.release()
            return false
        }
        job = scope.launch(Dispatchers.IO) {
            try {
                val chunk = ByteArray(CHUNK)
                while (isActive) {
                    val read = record.read(chunk, 0, chunk.size)
                    if (read <= 0) {
                        Log.w(AndroidLog.TAG, "task=mic.read result=failed code=$read")
                        onFailed()
                        break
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
    }
}
