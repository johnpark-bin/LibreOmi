package org.libreomi.app.device

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/**
 * GATT 작업을 하나씩 시작하고 콜백을 기다린다. Android는 겹친 작업을 조용히 버린다.
 *
 * 콜백이 오지 않으면 스택이 그 작업을 계속 붙들고 있어 이 연결로는 더 할 수 있는 일이 없다. 그때는 큐를
 * 닫고 [onStuck]을 부른다.
 */
class GattQueue(private val onStuck: () -> Unit) {
    private class Pending(val key: Any) {
        val result = CompletableDeferred<Any?>()
    }

    private val turn = Mutex()
    private val lock = Any()
    private var pending: Pending? = null
    private var closed = false

    /** 실패, 시간 초과, 끊김이면 null. 부른 쪽이 취소돼도 시작한 작업은 끝까지 기다린다. */
    @Suppress("UNCHECKED_CAST")
    suspend fun <T : Any> run(key: Any, timeoutMs: Long = TIMEOUT_MS, start: () -> Boolean): T? = turn.withLock {
        withContext(NonCancellable) {
            val mine = Pending(key)
            val open = synchronized(lock) {
                if (!closed) pending = mine
                !closed
            }
            if (!open) return@withContext null
            if (!start()) {
                synchronized(lock) { pending = null }
                return@withContext null
            }
            val answered = withTimeoutOrNull(timeoutMs) {
                mine.result.join()
                true
            }
            if (answered == null) {
                close()
                onStuck()
            }
            mine.result.await() as T?
        }
    }

    /** 콜백에서 부른다. 기다리던 작업이 아니면 무시한다. 실패는 null. */
    fun complete(key: Any, value: Any?) {
        synchronized(lock) { pending?.takeIf { it.key == key }?.also { pending = null } }?.result?.complete(value)
    }

    fun close() {
        synchronized(lock) {
            closed = true
            pending.also { pending = null }
        }?.result?.complete(null)
    }

    private companion object {
        const val TIMEOUT_MS = 10_000L
    }
}
