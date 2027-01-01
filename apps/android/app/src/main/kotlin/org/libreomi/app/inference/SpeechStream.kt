package org.libreomi.app.inference

import java.util.concurrent.LinkedBlockingQueue
import kotlin.concurrent.thread
import uniffi.weft.SttSinkHandleInterface
import uniffi.weft.SttStream

/** 발화 확정 결과(텍스트와 공용 화자 구분으로 배정된 화자 ID). */
internal data class UtteranceResult(
    val text: String,
    val speakerId: Long = 0L,
)

/** 스트림 하나가 쓰는 네이티브 객체. 한 스레드에서만 부른다. */
internal interface SpeechEngine : AutoCloseable {
    /** 창 하나(`SpeechStream.WINDOW`)를 듣고 지금 말하는 중인지 답한다. */
    fun isSpeech(window: FloatArray): Boolean

    /** 발화의 오디오를 더하고 지금까지의 자막을 돌려준다. */
    fun accept(samples: FloatArray): String

    /** 발화를 끝내고 확정된 자막을 돌려준다. 다음 `accept`는 새 발화다. */
    fun endUtterance(): String

    /** 화자 ID를 함께 돌려준다. 기본 구현은 화자 구분이 없는 기존 엔진 호환(`0L`). */
    fun endUtteranceWithSpeaker(): UtteranceResult = UtteranceResult(endUtterance())

    /** 앞뒤가 이어지지 않는 오디오가 온다. */
    fun resetSpeech()
}

/**
 * 16 kHz PCM을 VAD로 나눠 발화마다 조각 하나를 낸다. 말이 없는 동안은 인식기를 돌리지 않는다.
 * 네이티브 객체는 작업 스레드만 만지고 그 스레드가 끝날 때 닫는다.
 */
internal class SpeechStream(
    private val engine: SpeechEngine,
    private val sink: SttSinkHandleInterface,
    private val maxUtteranceSamples: Int = MAX_UTTERANCE,
    private val onOutOfMemory: (() -> Unit)? = null,
) : SttStream {
    private class Chunk(val samples: FloatArray, val at: Long)

    /** 빈 청크는 `finish`다. */
    private val queue = LinkedBlockingQueue<Chunk>()
    private val lock = Any()
    private var queued = 0L
    private var behind = false
    private var closed = false

    @Volatile
    private var aborted = false

    // 아래는 작업 스레드만 쓴다.
    private val clock = SampleClock()
    private var rest = FloatArray(0)
    private val recent = ArrayDeque<FloatArray>()
    /** 지금까지 처리한 샘플 수. */
    private var tail = 0L
    /** 말하는 중인 발화의 첫 샘플. 없으면 -1이다. */
    private var start = -1L
    private var partial = ""

    private val worker = thread(start = false, name = "stt") { run() }

    fun start() = worker.start()

    override fun feed(pcm: ByteArray, at: Long): UInt = synchronized(lock) {
        val samples = toFloats(pcm)
        if (samples.isNotEmpty() && !closed) {
            queued += samples.size
            queue.add(Chunk(samples, at))
            if (!behind && queued > OVERLOADED) {
                behind = true
                sink.overloaded()
            }
        }
        (queued / PER_MS).toUInt()
    }

    override fun finish() = synchronized(lock) {
        if (!closed) {
            closed = true
            queue.add(Chunk(FloatArray(0), 0))
        }
    }

    override fun abort() = synchronized(lock) {
        closed = true
        aborted = true
        queue.clear()
        queued = 0
        queue.add(Chunk(FloatArray(0), 0))
        Unit
    }

    private fun run() {
        try {
            engine.use {
                while (true) {
                    val chunk = queue.take()
                    if (aborted) return
                    if (chunk.samples.isEmpty()) break
                    process(chunk)
                    done(chunk.samples.size)
                }
                if (start >= 0 && rest.isNotEmpty()) {
                    engine.accept(rest)
                    tail += rest.size
                }
                endUtterance(tail)
            }
            if (!aborted) sink.finished()
        } catch (e: Throwable) {
            // 메모리 부족도 여기로 온다. 앱은 살아 있고 풀을 비워 추가 종료를 막으며 코어가 파일로 남긴다.
            if (e is OutOfMemoryError || "alloc" in e.message.orEmpty()) {
                try {
                    onOutOfMemory?.invoke()
                } catch (_: Throwable) {
                }
            }
            synchronized(lock) {
                closed = true
                queue.clear()
                queued = 0
            }
            if (!aborted) sink.failed("recognizer: ${e.javaClass.simpleName}")
        }
    }

    private fun done(samples: Int): Unit = synchronized(lock) {
        if (aborted) return
        queued -= samples
        if (behind && queued < CAUGHT_UP) {
            behind = false
            sink.ready()
        }
    }

    private fun process(chunk: Chunk) {
        if (clock.jumps(tail + rest.size, chunk.at)) {
            // 사이에 빠진 오디오가 있다. 한 조각이 그 위로 걸치지 않게 끊는다.
            endUtterance(tail)
            engine.resetSpeech()
            recent.clear()
            rest = FloatArray(0)
        }
        clock.mark(tail + rest.size, chunk.at)
        val samples = rest + chunk.samples
        var from = 0
        while (from + WINDOW <= samples.size) {
            if (aborted) return
            window(samples.copyOfRange(from, from + WINDOW))
            from += WINDOW
        }
        rest = samples.copyOfRange(from, samples.size)
    }

    private fun window(window: FloatArray) {
        tail += WINDOW
        recent.addLast(window)
        if (recent.size > PREROLL_WINDOWS) recent.removeFirst()
        val speech = engine.isSpeech(window)
        if (start < 0) {
            clock.forgetBefore(tail - PREROLL_WINDOWS * WINDOW)
            if (!speech) return
            // VAD는 말이 0.25초 이어진 뒤에야 알린다. 그 앞부분부터 인식기에 넣는다. 넉넉히 되돌아간 만큼은
            // 대개 침묵이라 시작 시각에는 넣지 않는다.
            start = tail - minOf(recent.size, ONSET_WINDOWS) * WINDOW
            recent.forEach { show(engine.accept(it)) }
            return
        }
        show(engine.accept(window))
        if (!speech) {
            endUtterance(tail - MIN_SILENCE)
            // 앞 발화의 말이 다음 발화에 다시 들어가지 않게 침묵만 남긴다.
            while (recent.size > MIN_SILENCE / WINDOW) recent.removeFirst()
        } else if (tail - start >= maxUtteranceSamples) {
            endUtterance(tail)
            recent.clear()
        }
    }

    private fun show(text: String) {
        if (text == partial) return
        partial = text
        sink.partial(text)
    }

    private fun endUtterance(end: Long) {
        if (start < 0) return
        val result = engine.endUtteranceWithSpeaker()
        val text = result.text.trim()
        if (text.isEmpty()) {
            show("")
        } else {
            sink.segmentWithSpeaker(
                text,
                clock.timeOf(start),
                clock.endOf(maxOf(end, start + 1)),
                result.speakerId.coerceAtLeast(0L),
            )
        }
        start = -1
        partial = ""
    }

    companion object {
        const val RATE = 16_000
        const val WINDOW = 512
        private const val PER_MS = RATE / 1_000

        /** VAD가 발화를 끝내기까지의 침묵. */
        const val MIN_SILENCE = RATE / 2
        const val MIN_SPEECH = RATE / 4

        /**
         * 말이 시작된 것을 안 뒤 되돌아가 인식기에 넣는 창 수(약 1초). VAD는 짧게 끊어 말하면 0.25초를 다시
         * 세므로 첫 낱말이 그보다 훨씬 앞에 있을 수 있다.
         */
        const val PREROLL_WINDOWS = RATE / WINDOW

        /** VAD가 알린 때에서 말이 시작된 때를 어림하는 창 수. */
        const val ONSET_WINDOWS = MIN_SPEECH / WINDOW + 6

        /** 쉬지 않고 말하면 여기서 끊는다. VAD는 20초부터 짧은 틈에서도 끊으려 한다. */
        const val MAX_UTTERANCE = 30 * RATE

        /** 이만큼 밀리면 코어에 알린다. 파일 전사가 미리 넣어 두는 양(30초)과 별개다. */
        private const val OVERLOADED = 20L * RATE
        private const val CAUGHT_UP = 2L * RATE
    }
}

/** 스트림의 샘플 위치를 유닉스 밀리초로 바꾼다. 패킷이 빠져 시각이 건너뛰어도 청크마다 맞춘다. */
internal class SampleClock {
    private class Mark(val sample: Long, val at: Long) {
        fun plus(other: Long) = at + (other - sample) * 1_000 / SpeechStream.RATE
    }

    private val marks = ArrayDeque<Mark>()

    fun mark(sample: Long, at: Long) {
        // 이어지는 청크는 앞의 표시로 계산된다.
        if (marks.isEmpty() || timeOf(sample) != at) marks.addLast(Mark(sample, at))
    }

    /** `sample`에서 시작하는 청크가 앞의 오디오와 이어지지 않는다. */
    fun jumps(sample: Long, at: Long) = marks.isNotEmpty() && at - timeOf(sample) > GAP_MS

    fun timeOf(sample: Long) = marks.last { it.sample <= sample || it === marks.first() }.plus(sample)

    /** `sample` 바로 앞에서 끝난 오디오의 끝 시각. 빠진 구간 뒤의 표시로 건너뛰지 않는다. */
    fun endOf(sample: Long) = marks.last { it.sample < sample || it === marks.first() }.plus(sample)

    fun forgetBefore(sample: Long) {
        while (marks.size > 1 && marks[1].sample <= sample) marks.removeFirst()
    }

    private companion object {
        const val GAP_MS = 1_000L
    }
}

/** 16비트 리틀엔디언. 짝이 없는 마지막 바이트는 버린다. */
internal fun toFloats(pcm: ByteArray) = FloatArray(pcm.size / 2) { i ->
    ((pcm[2 * i + 1].toInt() shl 8) or (pcm[2 * i].toInt() and 0xff)) / 32_768f
}
