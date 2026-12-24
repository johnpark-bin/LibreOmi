package org.libreomi.app.session

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import uniffi.libreomi.SessionSnapshot
import uniffi.libreomi.Source

/** 녹음을 켜고 끈다. 포그라운드 서비스와 마이크를 코어의 세션과 맞춘다. */
interface SessionController {
    /** 코어의 상태. 앱이 막 떴으면 null. */
    val snapshot: StateFlow<SessionSnapshot?>
    val problem: StateFlow<SessionProblem?>

    /** 필요한 권한은 화면이 먼저 받는다. `OMI`는 연결돼 있어야 한다. */
    fun start(source: Source)
    fun stop()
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
    data class Start(val failure: uniffi.libreomi.Failure) : SessionProblem

    /** 녹음은 이어지고 오디오는 나중에 전사한다. */
    data class Transcriber(val failure: uniffi.libreomi.Failure) : SessionProblem
    data object Storage : SessionProblem
}

/** 서비스 구현이 들어오기 전의 자리. */
object NoSession : SessionController {
    override val snapshot = MutableStateFlow<SessionSnapshot?>(null)
    override val problem = MutableStateFlow<SessionProblem?>(null)
    override fun start(source: Source) = Unit
    override fun stop() = Unit
    override fun saveNow() = Unit
    override fun dismissProblem() = Unit
    override suspend fun recordTest(source: Source, seconds: Int): ByteArray? = null
}
