package org.libreomi.app.session

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import uniffi.weft.SessionSnapshot
import uniffi.weft.Source

/** 녹음을 켜고 끈다. 포그라운드 서비스와 마이크를 코어의 세션과 맞춘다. */
interface SessionController {
    /** 코어의 상태. 앱이 막 떴으면 null. */
    val snapshot: StateFlow<SessionSnapshot?>
    val problem: StateFlow<SessionProblem?>

    /** 사용자가 녹음을 껐다. 다시 켤 때까지 재연결, 버튼, 재부팅으로 녹음하지 않는다. */
    val paused: StateFlow<Boolean>

    /** 사용자가 시작한다. 일시 중지가 풀린다. 필요한 권한은 화면이 먼저 받는다. `OMI`는 연결돼 있어야 한다. */
    fun start(source: Source)

    /** 사용자가 끈다. 저장한 Omi가 있으면 일시 중지가 된다. */
    fun stop()

    /** 위젯과 알림의 스위치. [source]가 없으면 기본 위젯 소스로 켜거나 저장한 Omi를 기다린다. */
    suspend fun switch(on: Boolean, source: Source? = null)

    /** 앱이 최근 목록에서 사라졌다. 일시 중지하지 않고 멈춘다. */
    fun leave()
    fun saveNow()
    fun dismissProblem()

    /** 소리를 모아 WAV로 돌려준다. 최대 30초. */
    suspend fun recordTest(source: Source, seconds: Int): ByteArray?
}

/** 화면에 계속 보여야 하는 문제. */
sealed interface SessionProblem {
    data object NotConnected : SessionProblem
    data object MicrophonePermission : SessionProblem
    data object MicrophoneFailed : SessionProblem

    /** 시스템이 서비스를 띄우지 못하게 했다. */
    data object ServiceBlocked : SessionProblem
    data object UnsupportedCodec : SessionProblem
    data class Start(val failure: uniffi.weft.Failure) : SessionProblem

    /** 녹음은 이어지고 오디오는 나중에 전사한다. */
    data class Transcriber(val failure: uniffi.weft.Failure) : SessionProblem
    data object Storage : SessionProblem
}

/** 서비스 구현이 들어오기 전의 자리. */
object NoSession : SessionController {
    override val snapshot = MutableStateFlow<SessionSnapshot?>(null)
    override val problem = MutableStateFlow<SessionProblem?>(null)
    override val paused = MutableStateFlow(false)
    override fun start(source: Source) = Unit
    override fun stop() = Unit
    override suspend fun switch(on: Boolean, source: Source?) = Unit
    override fun leave() = Unit
    override fun saveNow() = Unit
    override fun dismissProblem() = Unit
    override suspend fun recordTest(source: Source, seconds: Int): ByteArray? = null
}
