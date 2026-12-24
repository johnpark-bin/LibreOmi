package org.libreomi.app.device

import android.util.Log
import java.io.BufferedWriter
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import org.libreomi.app.platform.AndroidLog
import uniffi.libreomi.captureLine

/** 개발자 설정이 켜져 있으면 연결마다 받은 알림을 앱 전용 폴더에 남긴다. 실패해도 연결은 이어진다. */
class BleCapture(private val dir: File, scope: CoroutineScope) {
    private class Packet(val file: File, val atMs: Long, val channel: String, val bytes: ByteArray)

    @Volatile private var file: File? = null
    @Volatile private var startedAt = 0L
    private val packets = Channel<Packet>(Channel.UNLIMITED)

    init {
        @OptIn(ExperimentalCoroutinesApi::class) // isEmpty
        scope.launch(Dispatchers.IO) {
            var open: Pair<File, BufferedWriter>? = null
            for (packet in packets) {
                try {
                    if (open?.first != packet.file) {
                        open?.second?.close()
                        open = null
                        dir.mkdirs()
                        open = packet.file to packet.file.bufferedWriter()
                    }
                    val writer = open.second
                    captureLine(packet.atMs.toULong(), packet.channel, packet.bytes)?.let(writer::appendLine)
                    if (packets.isEmpty) writer.flush()
                } catch (e: IOException) {
                    Log.w(AndroidLog.TAG, "task=ble.capture result=failed error=${e.javaClass.simpleName}")
                    file = null
                }
            }
        }
    }

    fun start() {
        startedAt = System.currentTimeMillis()
        file = File(dir, "ble_session_$startedAt.jsonl")
    }

    fun stop() {
        file = null
    }

    fun add(channel: String, bytes: ByteArray) {
        file?.let { packets.trySend(Packet(it, System.currentTimeMillis() - startedAt, channel, bytes)) }
    }
}
