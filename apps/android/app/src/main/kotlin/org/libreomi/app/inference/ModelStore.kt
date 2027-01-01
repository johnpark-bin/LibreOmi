package org.libreomi.app.inference

import android.util.Log
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.security.cert.CertPathBuilderException
import java.security.cert.CertPathValidatorException
import java.security.cert.CertificateException
import java.util.Collections
import java.util.IdentityHashMap
import java.util.concurrent.TimeUnit
import java.util.zip.GZIPInputStream
import javax.net.ssl.SSLException
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLPeerUnverifiedException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.apache.commons.compress.archivers.tar.TarArchiveInputStream
import org.apache.commons.compress.compressors.bzip2.BZip2CompressorInputStream

/**
 * 모델 파일의 내려받기와 설치. 설치된 모델은 `<root>/<id>/`에, 작업 중인 것은 `<root>/.tmp/<id>/`에 있다.
 * 모두 끝난 뒤에 폴더 이름을 바꿔 넣으므로 `<root>/<id>/`에는 온전한 모델만 있다.
 */
class ModelStore(
    private val root: File,
    private val catalog: List<CatalogModel> = CATALOG,
    private val freeBytes: () -> Long = { root.usableSpace },
    private val retryDelayMs: Long = 1_000,
    private val readTimeoutMs: Int = 15_000,
) {
    private class Failure(val reason: ModelFailure) : Exception(reason.name)

    private val locks = catalog.associate { it.id to Mutex() }
    private val mutableStates = MutableStateFlow(catalog.associate { it.id to onDisk(it) })
    val states: StateFlow<Map<String, ModelState>> = mutableStates.asStateFlow()

    private val mutableOrphans = MutableStateFlow(emptyMap<String, Long>())

    /** 목록에서 빠진 모델이 남긴 폴더와 크기. `restore`가 찾는다. */
    val orphans: StateFlow<Map<String, Long>> = mutableOrphans.asStateFlow()

    fun state(id: String): ModelState? = states.value[id]

    /** 내려받기가 곧 시작된다. 이미 설치됐으면 그대로 둔다. */
    fun queued(id: String) {
        val model = find(id)
        if (state(id) != ModelState.Ready) set(id, ModelState.Downloading(received(model), model.downloadBytes))
    }

    /**
     * 받아서 설치하고 마지막 상태를 돌려준다. 취소되면 받은 만큼 남아 다음에 잇는다.
     * 예상한 실패는 던지지 않고 `Failed`로 알린다.
     */
    suspend fun install(id: String): ModelState = locks.getValue(id).withLock {
        withContext(Dispatchers.IO) {
            val model = find(id)
            val end = if (onDisk(model) == ModelState.Ready) {
                ModelState.Ready
            } else {
                try {
                    fetchAndInstall(model)
                    ModelState.Ready
                } catch (e: Failure) {
                    ModelState.Failed(e.reason)
                } catch (_: IOException) {
                    currentCoroutineContext().ensureActive()
                    ModelState.Failed(ModelFailure.STORAGE)
                }
            }
            end.also { set(id, it) }
        }
    }

    /** 받던 것을 버린다. 설치된 모델은 남는다. 진행 중인 `install`은 먼저 취소해야 한다. */
    suspend fun discard(id: String) = cleanUp(id) { temp(id).deleteRecursively() }

    suspend fun delete(id: String) {
        if (id in orphans.value) {
            withContext(Dispatchers.IO) { root.resolve(id).deleteRecursively() }
            return findOrphans()
        }
        cleanUp(id) {
            // 지우다 멈춰도 반쯤 남은 폴더가 모델 자리에 있지 않게 먼저 옮긴다.
            temp(id).deleteRecursively()
            temp(id).mkdirs()
            root.resolve(id).renameTo(temp(id).resolve("deleted"))
            temp(id).deleteRecursively()
        }
    }

    private suspend fun findOrphans() = withContext(Dispatchers.IO) {
        val folders = root.listFiles { file -> file.isDirectory && !file.name.startsWith('.') && file.name !in locks }
        mutableOrphans.value = folders.orEmpty().sortedBy { it.name }
            .associate { folder -> folder.name to folder.walk().filter { it.isFile }.sumOf { it.length() } }
    }

    /** 앱을 다시 켰을 때 부른다. `pending`은 아직 끝나지 않은 내려받기다. */
    suspend fun restore(pending: Set<String>) {
        findOrphans()
        // 목록에서 빠져 이어받을 수 없는 조각.
        root.resolve(".tmp").listFiles { file -> file.name !in locks }?.forEach { it.deleteRecursively() }
        for (model in catalog) {
            if (model.id in pending) {
                if (state(model.id) == ModelState.Missing) queued(model.id)
                continue
            }
            // 하루가 지나도록 잇지 않은 내려받기는 자리만 차지한다.
            val newest = temp(model.id).walk().maxOfOrNull { it.lastModified() } ?: continue
            if (newest in 1..<System.currentTimeMillis() - TimeUnit.DAYS.toMillis(1)) discard(model.id)
        }
    }

    private suspend fun cleanUp(id: String, block: () -> Unit) = locks.getValue(id).withLock {
        withContext(Dispatchers.IO) { block() }
        set(id, onDisk(find(id)))
    }

    private suspend fun fetchAndInstall(model: CatalogModel) {
        val temp = temp(model.id)
        val out = temp.resolve("out")
        // 지난번에 풀다 만 것이 있을 수 있다.
        out.deleteRecursively()
        if (!out.mkdirs()) throw Failure(ModelFailure.STORAGE)
        val unpacked = model.files.filter { it.unpack.isNotEmpty() }.sumOf { it.unpack.values.sum() }
        if (freeBytes() < model.downloadBytes - received(model) + unpacked + RESERVE) {
            throw Failure(ModelFailure.NO_SPACE)
        }

        set(model.id, ModelState.Downloading(received(model), model.downloadBytes))
        for (file in model.files) {
            download(file, part(model, file)) {
                set(model.id, ModelState.Downloading(received(model), model.downloadBytes))
            }
        }

        set(model.id, ModelState.Installing)
        for (file in model.files) {
            val part = part(model, file)
            if (sha256(part) != file.sha256) {
                part.delete()
                throw Failure(ModelFailure.CORRUPT)
            }
        }
        for (file in model.files) {
            val part = part(model, file)
            if (file.unpack.isEmpty()) {
                val rel = file.installs.keys.single()
                val segments = rel.split('/')
                if (rel.isEmpty() || rel.startsWith('/') || '\\' in rel || segments.any { it.isEmpty() || it == "." || it == ".." }) {
                    throw Failure(ModelFailure.CORRUPT)
                }
                val dest = out.resolve(rel)
                if (dest.parentFile?.let { it.exists() || it.mkdirs() } == false) throw Failure(ModelFailure.STORAGE)
                if (!part.renameTo(dest)) throw Failure(ModelFailure.STORAGE)
            } else {
                unpack(part, file, out)
                part.delete()
            }
        }
        // 여기 있다면 파일이 빠진 폴더다. 온전한 모델이면 시작할 때 돌아갔다.
        val target = root.resolve(model.id)
        target.deleteRecursively()
        if (!out.renameTo(target)) throw Failure(ModelFailure.STORAGE)
        temp.deleteRecursively()
    }

    private suspend fun download(file: RemoteFile, part: File, progress: () -> Unit) {
        var failures = 0
        while (part.length() != file.bytes) {
            val before = part.length()
            try {
                fetch(file, part, progress)
            } catch (_: IOException) {
                currentCoroutineContext().ensureActive()
                if (part.length() > before) failures = 0
                if (++failures >= ATTEMPTS) throw Failure(ModelFailure.NETWORK)
                delay(retryDelayMs shl failures)
            }
        }
    }

    /** 한 번 받아 본다. 받은 곳부터 잇고, 서버가 처음부터 주면 처음부터 쓴다. */
    private suspend fun fetch(file: RemoteFile, part: File, progress: () -> Unit) = coroutineScope {
        if (part.length() > file.bytes) part.delete()
        val have = part.length()
        val http = URL(file.url).openConnection() as HttpURLConnection
        http.connectTimeout = 15_000
        http.readTimeout = readTimeoutMs
        // 압축해서 보내면 크기와 이어받을 위치가 어긋난다.
        http.setRequestProperty("Accept-Encoding", "identity")
        if (have > 0) http.setRequestProperty("Range", "bytes=$have-")
        // 읽기는 막힌 채 기다리므로 취소되면 연결을 끊어 깨운다. JDK에서는 깨지 않아 읽기 제한 시간이 상한이다.
        val hangUp = launch {
            try {
                awaitCancellation()
            } finally {
                http.disconnect()
            }
        }
        try {
            val code = http.responseCode
            when {
                // 로그인 화면 같은 엉뚱한 답이 받아 둔 것을 덮지 않게 크기를 먼저 본다.
                code == 200 -> if (http.contentLengthLong != file.bytes) throw IOException("length")
                code == 206 -> if (http.getHeaderField("Content-Range") != "bytes $have-${file.bytes - 1}/${file.bytes}") {
                    part.delete()
                    throw IOException("range")
                }
                code == 416 -> {
                    part.delete()
                    throw IOException("range")
                }
                code in 400..499 && code != 408 && code != 429 -> throw Failure(ModelFailure.NETWORK)
                else -> throw IOException("status $code")
            }
            http.inputStream.use { copy(it, part, append = code == 206, limit = file.bytes, progress) }
            if (part.length() < file.bytes) throw IOException("short")
        } catch (e: IOException) {
            currentCoroutineContext().ensureActive()
            if (isTlsCertificateFailure(e)) {
                logTlsError(e)
                throw Failure(ModelFailure.TLS)
            }
            throw e
        } finally {
            hangUp.cancel()
        }
    }

    /** `limit`보다 많이 오면 `CORRUPT`다. */
    private suspend fun copy(from: InputStream, to: File, append: Boolean, limit: Long, progress: () -> Unit = {}) {
        val buffer = ByteArray(64 * 1024)
        var total = if (append) to.length() else 0
        var shown = total
        storage { FileOutputStream(to, append) }.use { out ->
            while (true) {
                val n = from.read(buffer)
                currentCoroutineContext().ensureActive()
                if (n < 0) break
                total += n
                if (total > limit) throw Failure(ModelFailure.CORRUPT)
                storage { out.write(buffer, 0, n) }
                if (total - shown >= PROGRESS_STEP) {
                    shown = total
                    progress()
                }
            }
            // 이름을 바꾼 뒤 전원이 나가도 빈 파일이 남지 않게 한다.
            storage { out.fd.sync() }
        }
        progress()
    }

    private inline fun <T> storage(block: () -> T): T = try {
        block()
    } catch (_: IOException) {
        throw Failure(if (freeBytes() < RESERVE) ModelFailure.NO_SPACE else ModelFailure.STORAGE)
    }

    /** 목록에 있는 항목만, 목록이 정한 이름으로 꺼낸다. 압축 파일이 주는 경로에는 쓰지 않는다. */
    private suspend fun unpack(archive: File, file: RemoteFile, out: File) {
        if (file.url.endsWith(".gz", ignoreCase = true) && !file.url.endsWith(".tar.gz", ignoreCase = true)) {
            unpackGzip(archive, file, out)
            return
        }
        val left = file.unpack.toMutableMap()
        try {
            TarArchiveInputStream(BZip2CompressorInputStream(archive.inputStream().buffered(), true)).use { tar ->
                while (left.isNotEmpty()) {
                    val entry = tar.nextEntry ?: break
                    if (entry.name.startsWith('/') || ".." in entry.name.split('/', '\\')) {
                        throw Failure(ModelFailure.CORRUPT)
                    }
                    val bytes = left.remove(entry.name) ?: continue
                    if (!entry.isFile || entry.isSymbolicLink || entry.isLink || entry.size != bytes) {
                        throw Failure(ModelFailure.CORRUPT)
                    }
                    val target = out.resolve(entry.name.substringAfterLast('/'))
                    copy(tar, target, append = false, limit = bytes)
                    if (target.length() != bytes) throw Failure(ModelFailure.CORRUPT)
                }
            }
        } catch (_: IOException) {
            // 쓰기 실패는 `storage`가 먼저 바꾼다. 남은 것은 읽을 수 없는 압축이다.
            throw Failure(ModelFailure.CORRUPT)
        }
        if (left.isNotEmpty()) throw Failure(ModelFailure.CORRUPT)
    }

    /** 단일 `.gz` 압축 해제. 대상 이름은 단일 파일명이어야 하며 풀린 크기가 정확히 일치해야 한다. */
    private suspend fun unpackGzip(archive: File, file: RemoteFile, out: File) {
        if (file.unpack.size != 1) throw Failure(ModelFailure.CORRUPT)
        val (name, bytes) = file.unpack.entries.single()
        if (name.isEmpty() || name.startsWith('/') || '/' in name || '\\' in name || name == ".." || name == ".") {
            throw Failure(ModelFailure.CORRUPT)
        }
        val target = out.resolve(name)
        try {
            GZIPInputStream(archive.inputStream().buffered()).use { gz ->
                copy(gz, target, append = false, limit = bytes)
            }
        } catch (_: IOException) {
            throw Failure(ModelFailure.CORRUPT)
        }
        if (target.length() != bytes) throw Failure(ModelFailure.CORRUPT)
    }

    private suspend fun sha256(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        val buffer = ByteArray(1 shl 20)
        file.inputStream().use { input ->
            while (true) {
                currentCoroutineContext().ensureActive()
                val n = input.read(buffer)
                if (n < 0) break
                digest.update(buffer, 0, n)
            }
        }
        return digest.digest().toHex()
    }

    private fun find(id: String) = catalog.first { it.id == id }
    private fun temp(id: String) = root.resolve(".tmp/$id")
    private fun part(model: CatalogModel, file: RemoteFile) =
        temp(model.id).resolve("${model.files.indexOf(file)}.part")
    private fun received(model: CatalogModel) = model.files.sumOf { part(model, it).length() }
    private fun onDisk(model: CatalogModel) =
        if (model.installedIn(root) != null) ModelState.Ready else ModelState.Missing
    private fun set(id: String, state: ModelState) = mutableStates.update { it + (id to state) }

    private fun logTlsError(error: Throwable) {
        // JVM 단위 테스트에는 android.util.Log 목이 없으므로 예외를 삼켜 실패 분류를 유지한다.
        try {
            Log.w(LOG_TAG, "tls_cert_error type=${error.javaClass.simpleName}")
        } catch (_: RuntimeException) {
        }
    }

    private companion object {
        const val LOG_TAG = "WeftModelStore"
        /** 설치한 뒤에도 남겨 둘 자리. LLM의 가중치 캐시(E2B는 호스트에서 약 790 MB)와 녹음이 쓴다. */
        const val RESERVE = 1_000_000_000L
        const val PROGRESS_STEP = 1_000_000L
        /** 조금도 받지 못한 채 이만큼 이어서 실패하면 그만둔다. */
        const val ATTEMPTS = 4
    }
}

/**
 * 예외 `cause` 체인을 순회하며 **인증서 검증 실패** 여부만 판별한다.
 * 단순 연결 끊김·리셋·EOF 같은 일시 `SSLException`은 `false`로 남겨 이어받기 재시도를 유지한다.
 */
internal fun isTlsCertificateFailure(error: Throwable): Boolean {
    val seen = Collections.newSetFromMap(IdentityHashMap<Throwable, Boolean>())
    var current: Throwable? = error
    var sawHandshake = false
    var handshakeMessage: String? = null
    while (current != null && seen.add(current)) {
        if (current is CertPathValidatorException ||
            current is CertPathBuilderException ||
            current is CertificateException ||
            current is SSLPeerUnverifiedException
        ) {
            return true
        }
        if (current is SSLHandshakeException) {
            sawHandshake = true
            handshakeMessage = current.message?.lowercase().orEmpty()
        }
        current = current.cause
    }
    if (!sawHandshake) return false
    val msg = handshakeMessage.orEmpty()
    val certMarkers = listOf(
        "cert",
        "trust anchor",
        "untrusted",
        "pkix",
        "hostname",
        "not verified",
        "chain validation",
        "expired",
        "not yet valid",
        "revoked",
        "self-signed",
        "self signed",
        "invalid_certificate",
        "certificate_unknown",
        "bad_certificate",
        "unknown_ca",
    )
    return certMarkers.any { msg.contains(it) }
}

internal fun ByteArray.toHex() = joinToString("") { "%02x".format(it) }
