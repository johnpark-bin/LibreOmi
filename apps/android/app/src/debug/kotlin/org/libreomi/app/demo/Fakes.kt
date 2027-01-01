package org.libreomi.app.demo

import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.sin
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.libreomi.app.device.DeviceController
import org.libreomi.app.device.DeviceError
import org.libreomi.app.device.DeviceInfo
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceOverview
import org.libreomi.app.device.DeviceState
import org.libreomi.app.device.FoundDevice
import org.libreomi.app.device.ScanState
import org.libreomi.app.device.SdFailureReason
import org.libreomi.app.device.SdState
import org.libreomi.app.device.overviews
import org.libreomi.app.inference.CATALOG
import org.libreomi.app.inference.DIARIZATION_CATALOG
import org.libreomi.app.inference.ModelFailure
import org.libreomi.app.inference.ModelInfo
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelManager
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.TINYASR_CATALOG
import org.libreomi.app.session.SessionController
import org.libreomi.app.session.SessionProblem
import uniffi.weft.DeviceStatus
import uniffi.weft.DeviceStorage
import uniffi.weft.Failure
import uniffi.weft.FailureKind
import uniffi.weft.Link
import uniffi.weft.Segment
import uniffi.weft.SessionSnapshot
import uniffi.weft.Source
import uniffi.weft.State

object Demo {
    @Volatile
    var fail = false
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
}

object DemoDevice : DeviceController {
    override val state = MutableStateFlow(DeviceState())
    override val scan = MutableStateFlow(ScanState())
    override val sd = MutableStateFlow<SdState>(SdState.Unavailable)
    private val storage = MutableStateFlow<DeviceStorage?>(null)
    private var kept: DeviceStatus? = null
    override val overview = overviews(state, storage, sd, load = { kept }, save = { kept = it })
        .stateIn(Demo.scope, SharingStarted.Eagerly, DeviceOverview())
    private var work: Job? = null

    override fun startScan() {
        work?.cancel()
        scan.value = ScanState(running = true)
        work = Demo.scope.launch {
            delay(1_500)
            if (!Demo.fail) scan.value = ScanState(true, listOf(FoundDevice("00:11:22:33:44:55", "Omi Demo", -58)))
            delay(1_500)
            scan.update { it.copy(running = false) }
        }
    }

    override fun stopScan() {
        work?.cancel()
        scan.update { it.copy(running = false) }
    }

    override fun connect(id: String, name: String) {
        stopScan()
        state.value = DeviceState(DeviceLink.CONNECTING, id, name)
        work = Demo.scope.launch {
            delay(1_500)
            if (Demo.fail) {
                state.value = DeviceState(DeviceLink.DISCONNECTED, id, name, error = DeviceError.TIMEOUT)
                return@launch
            }
            val info = DeviceInfo("Omi", "2.0.10", "1.0", "Demo", 247, 20, hasButton = true, hasStorage = true, 40, 4)
            state.value = DeviceState(DeviceLink.CONNECTED, id, name, info, 18)
            checkSd()
        }
    }

    override fun disconnect() {
        work?.cancel()
        state.update { DeviceState(id = it.id, name = it.name) }
        sd.value = SdState.Unavailable
    }

    override fun forget() {
        disconnect()
        state.value = DeviceState()
    }

    override suspend fun setLedBrightness(percent: Int) = write { copy(ledBrightness = percent) }
    override suspend fun setMicGain(level: Int) = write { copy(micGain = level) }

    private suspend fun write(change: DeviceInfo.() -> DeviceInfo): Boolean {
        delay(100)
        if (Demo.fail) return false
        state.update { it.copy(info = it.info?.change()) }
        return true
    }

    override fun checkSd() {
        if (state.value.link != DeviceLink.CONNECTED || sd.value is SdState.Done) return
        sd.value = SdState.Pending(754, 6_032_000)
        storage.value = DeviceStorage(6_032_000uL, 754u, 480_000_000uL, 108_108u, true)
    }

    override fun startSd() {
        work = Demo.scope.launch {
            for (step in 0..40) {
                sd.value = SdState.Syncing(step / 40f, if (step < 2) null else (40 - step) * 5)
                delay(150)
                if (Demo.fail && step == 10) {
                    sd.value = SdState.Failed(SdFailureReason.STALLED)
                    return@launch
                }
            }
            storage.value = DeviceStorage(0uL, 0u, 486_032_000uL, 109_467u, true)
            sd.value = SdState.Done
        }
    }

    override fun cancelSd() {
        work?.cancel()
        sd.value = SdState.Pending(754, 6_032_000)
    }

    override fun clearSd() {
        sd.value = if (Demo.fail) SdState.Failed(SdFailureReason.DEVICE) else SdState.Empty
    }
}

object DemoSession : SessionController {
    override val snapshot = MutableStateFlow<SessionSnapshot?>(null)
    override val problem = MutableStateFlow<SessionProblem?>(null)
    override val paused = MutableStateFlow(false)
    private var work: Job? = null

    private val lines = listOf(
        0L to "이번 주말에 도서관 앞에서 만날까요?",
        1L to "Sounds good. Let's meet at ten in the morning.",
        0L to "좋아요. 제가 지도를 미리 찾아서 보내 드릴게요.",
        2L to "저는 간식을 준비하겠습니다. 견과류 알레르기가 있는 분 계신가요?",
        1L to "No allergies here, but I'd love some fruit.",
        0L to "그럼 과일이랑 물을 넉넉하게 챙겨 가요.",
    )

    override fun start(source: Source) {
        problem.value = null
        paused.value = false
        if (Demo.fail) {
            problem.value = SessionProblem.Start(Failure(FailureKind.NOT_CONFIGURED, "key"))
            return
        }
        val empty = SessionSnapshot(State.STARTING, Link.CONNECTING, source, "demo", emptyList(), "", 0uL)
        snapshot.value = empty
        work = Demo.scope.launch {
            delay(1_200)
            snapshot.value = empty.copy(state = State.LISTENING, link = Link.READY)
            var at = 0.0
            while (true) {
                for ((speaker, text) in lines) {
                    delay(700)
                    snapshot.update { it?.copy(partial = text.take(text.length / 2)) }
                    delay(700)
                    val segment = Segment(text, speaker, at, at + 3, false, null, null, null, userEdited = false)
                    at += 4
                    snapshot.update { it?.copy(partial = "", segments = it.segments + segment) }
                }
            }
        }
    }

    override suspend fun switch(on: Boolean, source: Source?) {
        paused.value = !on
        if (!on) return
        val target = source ?: Source.OMI
        if (target == Source.PHONE_MIC || DemoDevice.state.value.link == DeviceLink.CONNECTED) start(target)
    }

    override fun leave() = stop()

    override fun stop() {
        paused.value = DemoDevice.state.value.id.isNotEmpty()
        work?.cancel()
        snapshot.update { it?.copy(state = State.STOPPING) }
        Demo.scope.launch {
            delay(1_000)
            snapshot.update { it?.copy(state = State.IDLE, segments = emptyList(), partial = "") }
        }
    }

    override fun saveNow() = snapshot.update { it?.copy(segments = emptyList(), partial = "") }

    override fun dismissProblem() {
        problem.value = null
    }

    /** 0.25초의 낮은 소리를 되풀이한다. */
    override suspend fun recordTest(source: Source, seconds: Int): ByteArray? {
        delay(seconds * 1_000L)
        if (Demo.fail) return null
        val samples = seconds * 16_000
        val wav = ByteBuffer.allocate(44 + samples * 2).order(ByteOrder.LITTLE_ENDIAN).position(44) as ByteBuffer
        repeat(samples) { wav.putShort((sin(2 * PI * 220 * it / 16_000) * 4_000).toInt().toShort()) }
        return wav.array()
    }
}

object DemoModels : ModelManager {
    @Volatile
    var showTinyAsr = false

    @Volatile
    var showOfflineStt = false

    @Volatile
    var showDiarization = false

    private val defaultModels = listOf(
        ModelInfo("demo-stt", ModelKind.STT, "Demo Transcribe Nano", 516_000_000, true),
        ModelInfo("demo-stt-stream", ModelKind.STT, "Demo Streaming 0.6B", 475_000_000, false),
        ModelInfo("demo-llm", ModelKind.LLM, "Demo Summary 2B", 2_580_000_000, true),
    )

    override val models: List<ModelInfo>
        get() = if (showOfflineStt) {
            CATALOG.filter { it.kind == ModelKind.STT }.map { it.info } + defaultModels.filter { it.kind == ModelKind.LLM }
        } else {
            defaultModels
        }
    override val tinyAsrPacks: List<ModelInfo>
        get() = if (showTinyAsr) TINYASR_CATALOG.map { it.info } else emptyList()
    override val diarizationModels: List<ModelInfo>
        get() = if (showDiarization || showOfflineStt) DIARIZATION_CATALOG.map { it.info } else emptyList()
    override val states = MutableStateFlow(emptyMap<String, ModelState>())
    override val orphans = MutableStateFlow(mapOf("demo-retired-model" to 310_000_000L))
    private val work = mutableMapOf<String, Job>()

    private fun set(id: String, state: ModelState) = states.update { it + (id to state) }

    fun setStateForTest(id: String, state: ModelState) = set(id, state)
    fun resetStatesForTest() {
        work.values.forEach { it.cancel() }
        work.clear()
        states.value = emptyMap()
    }

    override fun download(id: String) {
        val total = (models + tinyAsrPacks + diarizationModels).first { it.id == id }.downloadBytes
        work[id] = Demo.scope.launch {
            for (step in 0..30) {
                set(id, ModelState.Downloading(total * step / 30, total))
                delay(200)
                if (Demo.fail && step == 8) {
                    set(id, ModelState.Failed(ModelFailure.NO_SPACE))
                    return@launch
                }
            }
            set(id, ModelState.Installing)
            delay(1_500)
            set(id, ModelState.Ready)
        }
    }

    override fun cancel(id: String) {
        work.remove(id)?.cancel()
        set(id, ModelState.Missing)
    }

    override fun delete(id: String) {
        if (id in orphans.value) orphans.update { it - id } else set(id, ModelState.Missing)
    }
}

/** 지어낸 기록. 내보내기 형식 v1이다. */
fun demoBackup(now: Long): String {
    val hour = 3_600_000L
    val topics = listOf(
        "주말 모임 준비" to "토요일 오전 10시에 도서관 앞에서 만나기로 했다. 간식은 과일로 정했다.",
        "Garden planning" to "Decided to plant tomatoes and basil by the south fence. Soil arrives on Friday.",
        "" to "",
        "읽을 책 고르기" to "다음 달에 함께 읽을 책으로 우주 탐사를 다룬 책을 골랐다.",
    )
    val conversations = (0 until 60).joinToString(",") { i ->
        val (title, summary) = topics[i % topics.size]
        val at = now - hour - i * 9 * hour
        val transcript = """[{\"text\":\"이번 주말에 도서관 앞에서 만날까요?\",\"speaker_id\":0,\"start\":0.0,\"end\":4.0,\"is_user\":false},{\"text\":\"Sounds good. Let's meet at ten.\",\"speaker_id\":1,\"start\":5.0,\"end\":${90 + i * 7}.0,\"is_user\":false}]"""
        """{"id":"demo-$i","created_at":$at,"title":"$title","summary":"$summary","transcript":"$transcript","source":"${listOf("phone_mic", "sdcard", "omi")[i % 3]}"${if (i == 2) ""","fragment":1""" else ""}}"""
    }
    val memories = listOf("견과류보다 과일 간식을 좋아한다.", "Plants tomatoes every spring.", "아침 일찍 만나는 약속을 좋아한다.")
        .withIndex().joinToString(",") { (i, text) ->
            """{"id":"mem-$i","content":"$text","category":"${if (i == 2) "manual" else "general"}","created_at":${now - i * 30 * hour}}"""
        }
    val tasks = listOf(
        Triple("도서관까지 가는 지도 보내기", now - 5 * hour, 0),
        Triple("과일과 물 사기", now + 26 * hour, 0),
        Triple("Order soil for the garden", now + 90 * hour, 0),
        Triple("Return the library book", null, 0),
        Triple("모임 시간 정하기", now - 50 * hour, 1),
    ).withIndex().joinToString(",") { (i, task) ->
        val due = task.second?.toString() ?: "null"
        """{"id":"task-$i","title":"${task.first}","description":null,"due_date":$due,"created_at":${now - i * hour},"is_completed":${task.third},"notification_id":${i + 1}}"""
    }
    return """{"format_version":1,"app_version":"demo","exported_at":$now,"conversations":[$conversations],"memories":[$memories],"tasks":[$tasks],"chat_messages":[]}"""
}
