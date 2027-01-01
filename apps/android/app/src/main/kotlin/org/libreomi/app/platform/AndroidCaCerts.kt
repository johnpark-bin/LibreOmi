package org.libreomi.app.platform

import android.util.Log
import java.security.KeyStore
import java.security.cert.X509Certificate

/**
 * Android 신뢰 저장소(`AndroidCAStore`)에서 MDM·사용자가 설치한 `user:*` 루트 CA 및
 * 시스템(`system:*`) 루트 CA의 DER 바이트를 읽어 코어 Rust TLS 검증기에 전달한다.
 * 단일 손상 엔트리가 전체 목록을 폐기하지 않도록 별칭 단위로 예외를 격리한다.
 * JVM 단위 테스트 등 `AndroidCAStore`가 없는 환경에서는 빈 목록을 돌려준다.
 */
internal fun loadAndroidCaDers(): List<ByteArray> {
    val store = runCatching {
        KeyStore.getInstance("AndroidCAStore").apply { load(null) }
    }.getOrNull() ?: return emptyList()
    var skipped = 0
    var consecutiveAliasErrors = 0
    val certs = buildList {
        val aliases = runCatching { store.aliases() }.getOrNull() ?: return@buildList
        while (consecutiveAliasErrors < 16 && runCatching { aliases.hasMoreElements() }.getOrDefault(false)) {
            val alias = runCatching { aliases.nextElement() }.getOrNull() ?: run {
                skipped++
                consecutiveAliasErrors++
                continue
            }
            consecutiveAliasErrors = 0
            if (!alias.startsWith("user:") && !alias.startsWith("system:")) continue
            val encoded = runCatching {
                (store.getCertificate(alias) as? X509Certificate)?.encoded
            }.getOrNull()
            if (encoded != null && encoded.isNotEmpty()) {
                add(encoded)
            } else {
                skipped++
            }
        }
    }
    if (skipped > 0) {
        try {
            Log.w("WeftCaCerts", "skipped_ca_entries=$skipped")
        } catch (_: RuntimeException) {
        }
    }
    return certs
}
