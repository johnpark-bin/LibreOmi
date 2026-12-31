package org.libreomi.app

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onSubscription
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import uniffi.libreomi.Core
import uniffi.libreomi.Event
import uniffi.libreomi.EventListener
import uniffi.libreomi.Settings
import uniffi.libreomi.Topic

/** 코어의 스레드에서 온 사건을 순서대로 앱의 흐름으로 옮긴다. */
class CoreEvents : EventListener {
    val queue = Channel<Event>(Channel.UNLIMITED)

    override fun onEvent(event: Event) {
        queue.trySend(event)
    }
}

/** 화면이 코어를 쓰는 길. 코어의 함수는 블로킹이라 모두 IO 스레드에서 부른다. */
class AppData(private val core: Core, source: CoreEvents, scope: CoroutineScope) {
    private val shared = MutableSharedFlow<Event>(extraBufferCapacity = 64)

    /** 코어의 사건. 늦게 구독하면 지난 것은 오지 않는다. */
    val events: SharedFlow<Event> = shared

    private val settingsState = MutableStateFlow(core.settings())
    private val settingsLock = Mutex()
    val settings: StateFlow<Settings> = settingsState.asStateFlow()

    init {
        scope.launch { for (event in source.queue) shared.emit(event) }
    }

    /** 실패하면 `CoreException`을 던진다. */
    suspend fun <T> io(block: Core.() -> T): T = withContext(Dispatchers.IO) { core.block() }

    /** 지금 값을 읽고, `topics` 중 하나가 바뀔 때마다 다시 읽는다. */
    fun <T> watch(vararg topics: Topic, read: Core.() -> T): Flow<T> = events
        // 구독한 뒤에 처음 값을 읽는다. 거꾸로 하면 그사이의 변화를 놓친다.
        .onSubscription { emit(Event.Changed(topics.first())) }
        .filter { it is Event.Changed && it.topic in topics }
        .map { }
        .conflate()
        .map { core.read() }
        .flowOn(Dispatchers.IO)

    suspend fun updateSettings(change: Settings.() -> Settings) = settingsLock.withLock {
        val next = settingsState.value.change()
        if (next != settingsState.value) {
            // 코어가 정리해 저장하는 값이 있어 다시 읽는다.
            settingsState.value = io {
                saveSettings(next)
                settings()
            }
        }
    }

    /** 코어가 직접 설정을 바꾼 뒤(예: 교정 제안 수락) 메모리 상태를 맞춘다. */
    suspend fun refreshSettings() = settingsLock.withLock {
        settingsState.value = io { settings() }
    }
}
