package org.libreomi.app.device

import kotlin.math.min
import kotlin.random.Random

/** 저장한 기기를 다시 기다리기까지의 간격. */
class Backoff(private val random: Random = Random) {
    private var failures = 0

    /** [heldMs]는 방금 끝난 연결이 이어진 시간. 제대로 이어졌던 연결이면 바로 다시 기다린다. */
    fun next(heldMs: Long): Long {
        if (heldMs >= STABLE_MS) {
            failures = 0
            return 0
        }
        val base = min(FIRST_MS shl min(failures, 10), MAX_MS)
        failures++
        return (base * random.nextDouble(0.9, 1.1)).toLong()
    }

    private companion object {
        const val FIRST_MS = 5_000L
        const val MAX_MS = 60_000L
        const val STABLE_MS = 30_000L
    }
}

/** 사용자가 건 연결이 [attempt]번째(1부터)로 실패한 뒤 기다릴 시간. null이면 그만둔다. */
fun connectRetryDelay(status: Int, attempt: Int): Long? =
    if (attempt < 3 && status in TRANSIENT) attempt * 1_000L else null

/** Android가 잠깐의 연결 실패에 주는 상태. */
private val TRANSIENT = setOf(133, 257)

/** 서비스를 광고하지 않는 펌웨어는 이름으로 찾는다. `Xiaomi`처럼 가운데에 든 것은 받지 않는다. */
fun looksLikeOmi(name: String, advertisesOmi: Boolean) =
    advertisesOmi || Regex("\\bomi", RegexOption.IGNORE_CASE).containsMatchIn(name)

/** 단계마다 한 번만 알린다. 그 위로 충전되면 다시 알릴 수 있다. */
class BatteryAlert {
    enum class Level { LOW, CRITICAL }

    private var told: Level? = null

    fun next(percent: Int): Level? {
        val level = when {
            percent <= 20 -> Level.CRITICAL
            percent <= 50 -> Level.LOW
            else -> null
        }
        val news = level?.takeIf { it > (told ?: return@takeIf true) }
        told = level
        return news
    }
}
