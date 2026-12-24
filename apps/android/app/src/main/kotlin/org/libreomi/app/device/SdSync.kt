package org.libreomi.app.device

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import uniffi.libreomi.CoreException
import uniffi.libreomi.CoreInterface
import uniffi.libreomi.Event
import uniffi.libreomi.SdFailure
import uniffi.libreomi.SdPending
import uniffi.libreomi.sdPending

/** 연결된 기기의 저장소 서비스. */
interface SdPort {
    val codec: UByte?

    /** 저장소 제어 특성의 값. 읽지 못했으면 null. */
    suspend fun list(): ByteArray?
    suspend fun listen(on: Boolean): Boolean
    suspend fun send(bytes: ByteArray): Boolean
}

/** 전송 규칙은 코어에 있다. 여기서는 코어의 명령을 기기에 쓰고 상태를 화면에 맞춘다. */
class SdSync(private val core: CoreInterface, scope: CoroutineScope) {
    private val current = MutableStateFlow<SdState>(SdState.Unavailable)
    val state: StateFlow<SdState> = current.asStateFlow()

    private val inbox = Channel<suspend () -> Unit>(Channel.UNLIMITED)
    private var port: SdPort? = null
    private var pending: SdPending? = null

    /** 옮기다 끊겼다. 같은 기기가 돌아오면 이어서 옮긴다. */
    private var resume = false

    init {
        scope.launch(Dispatchers.IO) { for (task in inbox) task() }
    }

    fun attach(port: SdPort) = post {
        this.port = port
        look()
        if (resume) begin()
    }

    /** [returning]이면 같은 기기를 다시 기다리는 중이다. */
    fun detach(returning: Boolean) = post {
        port = null
        val interrupted = current.value is SdState.Syncing
        if (interrupted) core.sdDisconnected()
        resume = returning && (interrupted || resume)
        current.value = if (resume) SdState.Failed(SdFailureReason.DISCONNECTED) else SdState.Unavailable
    }

    fun check() = post { if (current.value !is SdState.Syncing) look() }

    fun start() = post {
        if (current.value !is SdState.Syncing) {
            look()
            begin()
        }
    }

    fun cancel() = post {
        resume = false
        if (current.value is SdState.Syncing) {
            // 정지 명령은 코어가 `SdCommand`로 보낸다.
            core.sdCancel()
            port?.listen(false)
            look()
        }
    }

    fun onEvent(event: Event) {
        when (event) {
            is Event.SdCommand -> post { port?.send(event.bytes) }
            is Event.SdClear -> post { core.sdCleared(port?.send(event.bytes) == true) }
            is Event.SdProgress -> post {
                if (current.value is SdState.Syncing) current.value = SdState.Syncing(event.progress)
            }
            is Event.SdDone -> post { finish(SdState.Done) }
            is Event.SdFailed -> post { finish(SdState.Failed(event.failure.reason())) }
            else -> Unit
        }
    }

    private fun post(task: suspend () -> Unit) {
        inbox.trySend(task)
    }

    private suspend fun look() {
        val port = port ?: return
        current.value = SdState.Checking
        pending = null
        val list = port.list()
        current.value = when {
            list == null -> SdState.Failed(SdFailureReason.DEVICE)
            list.isEmpty() -> SdState.Unavailable
            else -> try {
                val found = sdPending(list, port.codec)
                pending = found
                SdState.Pending(found.seconds.toInt(), (found.total - found.offset).toLong())
            } catch (_: CoreException.NothingPending) {
                SdState.Empty
            } catch (_: CoreException.UnsupportedCodec) {
                SdState.Failed(SdFailureReason.UNSUPPORTED_CODEC)
            }
        }
    }

    private suspend fun begin() {
        resume = false
        val port = port ?: return
        val pending = pending ?: return
        if (!port.listen(true)) {
            current.value = SdState.Failed(SdFailureReason.DEVICE)
            return
        }
        current.value = SdState.Syncing(0f)
        try {
            core.sdStart(pending)
        } catch (_: CoreException) {
            finish(SdState.Failed(SdFailureReason.DISK))
        }
    }

    /** 취소한 전송의 뒤늦은 결과는 무시한다. */
    private suspend fun finish(result: SdState) {
        if (current.value !is SdState.Syncing) return
        port?.listen(false)
        current.value = result
    }

    private fun SdFailure.reason() = when (this) {
        is SdFailure.Stalled -> SdFailureReason.STALLED
        is SdFailure.Incomplete -> SdFailureReason.INCOMPLETE
        is SdFailure.Empty, is SdFailure.Device -> SdFailureReason.DEVICE
        is SdFailure.Disk -> SdFailureReason.DISK
    }
}
