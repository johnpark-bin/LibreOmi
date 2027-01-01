package org.libreomi.app.inference

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * 무거운 네이티브 객체를 키별로 나눠 쓴다. 쓰는 곳이 하나라도 있으면 닫지 않고, 모두 놓은 뒤 `idleMs`가 지나면 닫는다.
 * 다른 키를 열면 쉬는 것은 바로, 쓰는 중인 것은 놓을 때 닫아 두 모델이 함께 올라가지 않게 한다.
 */
internal class KeyedIdlePool<K : Any, T>(
    private val scope: CoroutineScope,
    private val idleMs: Long,
    private val close: (T) -> Unit,
) {
    inner class Lease(private val entry: Entry<K, T>) : AutoCloseable {
        val value get() = entry.value
        private var closed = false

        override fun close() = synchronized(this@KeyedIdlePool) {
            if (!closed) {
                closed = true
                release(entry)
            }
        }
    }

    class Entry<K : Any, T>(val key: K, val value: T) {
        var users = 0
        var timer: Job? = null
    }

    private var current: Entry<K, T>? = null

    /** 같은 키의 객체가 없으면 연다. 여는 동안 다른 쪽은 기다린다. */
    @Synchronized
    fun acquire(key: K, open: () -> T): Lease {
        val entry = current?.takeIf { it.key == key } ?: run {
            // 두 모델이 함께 올라가지 않게 먼저 내린다.
            val old = current
            current = null
            if (old != null && old.users == 0) shut(old)
            Entry(key, open()).also { current = it }
        }
        entry.timer?.cancel()
        entry.users++
        return Lease(entry)
    }

    private fun release(entry: Entry<K, T>) {
        if (--entry.users > 0) return
        if (entry !== current) return shut(entry)
        entry.timer = scope.launch {
            delay(idleMs)
            synchronized(this@KeyedIdlePool) {
                if (entry === current && entry.users == 0) {
                    current = null
                    shut(entry)
                }
            }
        }
    }

    /** 유휴 상태인 객체를 즉시 닫고 슬롯을 비운다. 사용 중인 객체는 반환 시점에 닫힌다. */
    @Synchronized
    fun clear() {
        val old = current
        current = null
        if (old != null && old.users == 0) shut(old)
    }

    private fun shut(entry: Entry<K, T>) {
        entry.timer?.cancel()
        close(entry.value)
    }
}

/** 모델 ID를 키로 쓰는 기존 `IdlePool` 래퍼. */
internal class IdlePool<T>(
    scope: CoroutineScope,
    idleMs: Long,
    private val open: (CatalogModel) -> T,
    close: (T) -> Unit,
) {
    private val pool = KeyedIdlePool<String, T>(scope, idleMs, close)

    fun acquire(model: CatalogModel): KeyedIdlePool<String, T>.Lease =
        pool.acquire(model.id) { open(model) }

    fun clear() = pool.clear()
}
