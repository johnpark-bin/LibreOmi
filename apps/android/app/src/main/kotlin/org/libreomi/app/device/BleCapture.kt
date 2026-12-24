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
import uniffi.libreomi.captureLinkLine

/** 개발자 설정이 켜져 있으면 연결마다 받은 알림을 앱 전용 폴더에 남긴다. 실패해도 연결은 이어진다. */
class BleCapture(private val dir: File, scope: CoroutineScope) {
    /** 글자로 바꾸는 일은 쓰는 스레드가 한다. */
    private class Entry(val file: File, val line: () -> String?)

    @Volatile private var file: File? = null
    @Volatile private var startedAt = 0L
    private val entries = Channel<Entry>(Channel.UNLIMITED)

    init {
        @OptIn(ExperimentalCoroutinesApi::class) // isEmpty
        scope.launch(Dispatchers.IO) {
            var open: Pair<File, BufferedWriter>? = null
            for (entry in entries) {
                try {
                    if (open?.first != entry.file) {
                        open?.second?.close()
                        open = null
                        dir.mkdirs()
                        open = entry.file to entry.file.bufferedWriter()
                    }
                    val writer = open.second
                    entry.line()?.let(writer::appendLine)
                    if (entries.isEmpty) writer.flush()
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

    /** 재생에 필요하지만 알림에는 없는 값. 주소, 이름, 시리얼은 남기지 않는다. */
    fun connected(mtu: Int, codec: Int?) = put { captureLinkLine(it, mtu.toUInt(), codec?.toUByte()) }

    fun stop() {
        put { captureLinkLine(it, null, null) }
        file = null
    }

    fun add(channel: String, bytes: ByteArray) = put { captureLine(it, channel, bytes) }

    private fun put(line: (atMs: ULong) -> String?) {
        val file = file ?: return
        val at = (System.currentTimeMillis() - startedAt).toULong()
        entries.trySend(Entry(file) { line(at) })
    }
}
