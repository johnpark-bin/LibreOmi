package org.libreomi.app.inference

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * 무거운 네이티브 객체를 나눠 쓴다. 쓰는 곳이 하나라도 있으면 닫지 않고, 모두 놓은 뒤 `idleMs`가 지나면 닫는다.
 * 다른 모델을 열면 쉬는 것은 바로, 쓰는 중인 것은 놓을 때 닫는다.
 */
internal class IdlePool<T>(
    private val scope: CoroutineScope,
    private val idleMs: Long,
    private val open: (CatalogModel) -> T,
    private val close: (T) -> Unit,
) {
    inner class Lease(private val entry: Entry<T>) : AutoCloseable {
        val value get() = entry.value
        private var closed = false

        override fun close() = synchronized(this@IdlePool) {
            if (!closed) {
                closed = true
                release(entry)
            }
        }
    }

    class Entry<T>(val id: String, val value: T) {
        var users = 0
        var timer: Job? = null
    }

    private var current: Entry<T>? = null

    /** 없으면 연다. 여는 동안 다른 쪽은 기다린다. */
    @Synchronized
    fun acquire(model: CatalogModel): Lease {
        val entry = current?.takeIf { it.id == model.id } ?: run {
            // 두 모델이 함께 올라가지 않게 먼저 내린다.
            val old = current
            current = null
            if (old != null && old.users == 0) shut(old)
            Entry(model.id, open(model)).also { current = it }
        }
        entry.timer?.cancel()
        entry.users++
        return Lease(entry)
    }

    private fun release(entry: Entry<T>) {
        if (--entry.users > 0) return
        if (entry !== current) return shut(entry)
        entry.timer = scope.launch {
            delay(idleMs)
            synchronized(this@IdlePool) {
                if (entry === current && entry.users == 0) {
                    current = null
                    shut(entry)
                }
            }
        }
    }

    private fun shut(entry: Entry<T>) {
        entry.timer?.cancel()
        close(entry.value)
    }
}
