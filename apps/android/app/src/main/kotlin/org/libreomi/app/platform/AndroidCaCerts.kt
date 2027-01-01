package org.libreomi.app.platform

import java.security.KeyStore
import java.security.cert.X509Certificate

/**
 * Android 신뢰 저장소(`AndroidCAStore`)에서 MDM·사용자가 설치한 `user:*` 루트 CA 및
 * 시스템(`system:*`) 루트 CA의 DER 바이트를 읽어 코어 Rust TLS 검증기에 전달한다.
 * JVM 단위 테스트 등 `AndroidCAStore`가 없는 환경에서는 빈 목록을 돌려준다.
 */
internal fun loadAndroidCaDers(): List<ByteArray> = runCatching {
    val store = KeyStore.getInstance("AndroidCAStore")
    store.load(null)
    buildList {
        val aliases = store.aliases()
        while (aliases.hasMoreElements()) {
            val alias = aliases.nextElement()
            if (!alias.startsWith("user:") && !alias.startsWith("system:")) continue
            val cert = store.getCertificate(alias) as? X509Certificate ?: continue
            add(cert.encoded)
        }
    }
}.getOrDefault(emptyList())
