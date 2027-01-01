# 25 — 폐쇄망·Zscaler 환경 시스템 인증서(TLS) 대응 및 재귀 검수 계획 (TLS-nn)

이 문서는 `f01897e`(2027-01-02) 이후 소유자가 요청한 목표—**(1) Zscaler 등 기업 보안 프록시(TLS Inspection)가 적용된 폐쇄망 환경에서 온디바이스 모델 다운로드 및 HTTPS/WSS 통신 시 발생하는 `invalid peer certificate` 오류를 OS 시스템 인증서 신뢰 저장소 기반으로 해소하는 배선, (2) 구현 완료 후 독립 검수 에이전트를 통해 결과물을 재투입해 Top 3 이상 결함을 반복 개선하는 최소 3회 재귀적 검수·개선 사이클**—을 별도 실행 세션이 이전 대화 없이 끝까지 구현·검증할 수 있도록 정리한 독립 실행 계획서다.

- 기준 커밋: `f01897e` (2027-01-02)
- 상위 기준 문서: [`AGENTS.md`](../AGENTS.md), [`docs/08-dev-workflow.md`](08-dev-workflow.md), [`docs/03-architecture.md`](03-architecture.md), [`docs/10-design-principles.md`](10-design-principles.md), [`docs/specs/processing-backends.md`](specs/processing-backends.md)

---

## 1. 목표와 배경 (실측 원인 분석)

Zscaler 등 기업 보안 프록시는 아웃바운드 HTTPS 연결을 중간에서 재서명(TLS Inspection)하고, 사내 루트 CA 인증서를 OS 신뢰 저장소(macOS Keychain, Linux `/etc/ssl/certs`, Android TrustStore)에 배포한다. 현재 Weft 코드베이스 실측 결과, 아래 지점이 OS 시스템 인증서를 사용하지 않아 `invalid peer certificate: UnknownIssuer` 오류가 발생한다.

| 표면 | 영향 파일 · 설정 | 현재 구현 (원인) | 목표 배선 |
|------|------------------|------------------|-----------|
| **Rust 공용 코어 (`crates/core`)** | `crates/core/Cargo.toml`, `crates/core/src/backend/http.rs` | `ureq = { version = "3.6", features = ["json"] }` — 기본 `webpki-roots`(Mozilla 번들)만 신뢰 | `ureq` `platform-verifier` feature 활성화 + 공용 TLS 설정 빌더(`RootCerts::PlatformVerifier` + 선택적 추가 CA PEM 병합) 제공 |
| **Rust WebSocket (`crates/core`)** | `crates/core/Cargo.toml`, `crates/core/src/backend/live.rs` | `tungstenite = { version = "0.30", features = ["rustls-tls-webpki-roots"] }` — Mozilla 번들만 신뢰 | OS 시스템 인증서(`rustls-platform-verifier` 또는 `rustls-tls-native-roots`) 기반 `Connector::Rustls`로 통일 |
| **macOS 앱 (`apps/macos`)** | `apps/macos/Cargo.toml`, `apps/macos/src/platform/{offline_models.rs,model_download.rs}` | `ureq = "3"` — 온디바이스 모델·런타임·TinyASR 다운로드 시 기본 `webpki-roots`만 사용 | 코어 공용 TLS 빌더(또는 동일 `RootCerts::PlatformVerifier` + 추가 CA 지원)로 일원화해 macOS Keychain 신뢰 |
| **자체 서버 (`crates/server`)** | `crates/server/Cargo.toml`, `crates/server/src/models.rs` | `ureq = { version = "3.6", features = ["json"] }` — 모델·런타임 다운로드 시 기본 `webpki-roots`만 사용 | 코어 공용 TLS 빌더로 일원화해 OS CA 저장소 및 `SSL_CERT_FILE` / `WEFT_CA_BUNDLE` 신뢰 |
| **Android 앱 (`apps/android`)** | `apps/android/app/src/main/AndroidManifest.xml`, `res/xml/network_security_config.xml`(신규), `ModelStore.kt` | `HttpURLConnection` 사용, `networkSecurityConfig` 미지정(API 24+ 기본값은 `system` CA만 신뢰하고 MDM/사용자 설치 `user` CA는 거부) | `network_security_config.xml`에 `system` + `user` CA 신뢰 구성(보안 경계 문서화) 및 TLS 오류 메시지 명확화 |
| **빌드 타임 (Gradle / mise)** | `apps/android/app/build.gradle.kts`, `docs/manual/build.md` | `URI(url).toURL().openStream()`(`sherpa-onnx` AAR 다운로드)이 JVM 기본 `cacerts`만 참조 | 폐쇄망 빌드 시 macOS Keychain(`-Djavax.net.ssl.trustStoreType=KeychainStore`) / 커스텀 trustStore·프록시 안내를 `docs/manual/build.md`에 정리 |

---

## 2. 범위와 제외 대상

### 2.1 포함 범위
- **코어 공용 TLS 빌더 (`crates/core`)**: `ureq 3.6`의 `platform-verifier` feature를 활성화하고, macOS·Server·Core가 함께 쓰는 공용 `ureq::Agent` / `TlsConfig` 빌더를 제공한다.
- **추가 CA 번들 지원 (`SSL_CERT_FILE` / `WEFT_CA_BUNDLE`)**: OS 신뢰 저장소 외에 컨테이너·리눅스·특수 폐쇄망에서 PEM CA 파일 경로를 환경변수로 지정하면 시스템 검증기와 함께(또는 명시적 추가 루트로) 신뢰할 수 있게 배선한다.
- **WebSocket TLS 정합 (`crates/core/src/backend/live.rs`)**: `tungstenite`도 OS 시스템 인증서를 사용하도록 전환한다.
- **macOS · 자체 서버 모델 다운로더 배선**: `apps/macos/src/platform/{offline_models.rs,model_download.rs}`, `crates/server/src/models.rs`의 모든 `ureq::Agent` 생성부를 공용 TLS 빌더로 교체한다(단, `127.0.0.1` loopback 전용 `agent_no_proxy` / `loopback_agent`의 프록시 차단 정책은 유지).
- **Android 시스템/사용자 CA 대응**: `network_security_config.xml` 추가 및 `AndroidManifest.xml` 연결, `ModelStore.kt`의 `SSLHandshakeException` / `CertPathValidatorException` 발생 시 사용자에게 원인(인증서/보안 프록시)이 드러나는 오류 분류·안내 보강.
- **오류 진단·문서화**: `invalid peer certificate` 등 TLS 오류 발생 시 사용자/운영자가 원인을 바로 알 수 있는 로그·UI 안내 및 `docs/manual/{build,macos,server}.md`, `README.md` 문제 해결 안내 보강.
- **재귀적 검수·개선 루프 (`TLS-07`–`TLS-09`)**: 구현 완료 후 독립 검수 에이전트로 최소 3회 사이클(매 사이클 Top 3 + 보완 가치가 있는 추가 항목 + 사소한 즉시 수정)을 수행한다.

### 2.2 제외 대상
- **TLS 인증서 검증 비활성화(`disable_verification(true)` / `TrustAll` / `insecure` 플래그)**: 보안상 절대 도입하지 않는다. 반드시 OS 신뢰 저장소 또는 명시적 PEM CA를 통한 정상 검증만 허용한다.
- **`sherpa-onnx` Android 버전 변경**: `2.0.4` 유지(`AGENTS.md` §2 엄수).
- **온디바이스 모델 카탈로그 URL/SHA-256 변경**: 기존 정본(`docs/13-model-selection.md`) 유지.
- **무단 `v*` 태그, GitHub Release, Play 게시, `git push`**: 소유자 별도 요청 시에만 수행.

---

## 3. 제약, 확정 사항, 가정 및 미결 사항

### 3.1 절대 제약 (`AGENTS.md` 승계)
- 인증서 검증 우회(검증 비활성화) 금지. `DeviceOnly` 전송 차단 모드에서 외부 네트워크 요청 0회 원칙 유지(사용자가 명시 클릭한 공개 모델 다운로드 예외만 기존 정책 그대로 유지).
- `crates/server`의 `unsafe_code = "forbid"`, `apps/macos`의 `unsafe_code = "deny"` 유지.
- 의존성 버전은 `Cargo.lock` 및 Gradle 정확 버전으로 고정(`docs/08-dev-workflow.md` §3).
- Android 문자열 추가 시 `values/strings.xml`과 `values-ko/strings.xml` 동시 반영.
- 브랜치별 [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4 4단계 `--no-ff` 병합 준수, 테스트 삭제·약화 금지.

### 3.2 확정 사항 (2027-01-02 소유자 요청 반영)

| ID | 확정 내용 | 근거 |
|----|-----------|------|
| TLSD-1 | Zscaler 등 보안 툴이 적용된 폐쇄망 환경에서 `invalid peer certificate` 오류 없이 온디바이스 모델 다운로드 및 HTTPS/WSS 통신이 동작하도록 OS 시스템 인증서 기반 TLS를 배선한다 | 2027-01-02 소유자 요청 |
| TLSD-2 | 구현 완료 후 독립 검수 에이전트에 결과물을 재투입해 가장 어색하거나 고쳐야 할 점 Top 3(+보완 가치 있는 추가 항목, 사소한 수정은 가지수 미산입)를 선정·재구현하는 **최소 3회 재귀적 개선 사이클**을 수행한다 | 2027-01-02 소유자 요청 |
| TLSD-3 | 보안상 TLS 인증서 검증 비활성화(`insecure` 우회)는 도입하지 않고, 시스템 인증서 저장소와 명시적 CA 번들(PEM) 검증만 사용한다 | 프로젝트 보안 원칙 |
| TLSD-4 | 작업 완료 후 소유자가 직접 플레이하며 판단할 수 있도록 로컬 `main` `--no-ff` 병합 및 로컬 검증·설치(macOS/Android/Server 가능 범위)까지 마친다(`push`는 별도 요청 시) | 2027-01-02 소유자 요청 |

### 3.3 가정

| ID | 가정 내용 | 근거 / 위험 완화 |
|----|-----------|------------------|
| TLSA-1 | `ureq 3.6.0`의 `platform-verifier` feature(`rustls-platform-verifier`)가 macOS(Security.framework / Keychain), Linux(OpenSSL/시스템 CA 경로), Android(JVM/네이티브 환경)에서 `Cargo.lock` 충돌 없이 빌드된다 | `TLS-01`에서 `cargo check` / 크로스컴파일(`cargo-ndk` Android `arm64-v8a`, iOS 셸 포함)로 즉시 검증. Android Rust 타깃에서 `rustls-platform-verifier`가 JNI 초기화를 요구하면 타깃별 조건부 컴파일(`cfg(not(target_os = "android"))` 등) 또는 `rustls-native-certs` 폴백을 `TLS-01`에서 확정 |
| TLSA-2 | `SSL_CERT_FILE` 또는 `WEFT_CA_BUNDLE` 환경변수가 지정된 경우, 해당 PEM 파일의 인증서를 `RootCerts`에 추가(또는 시스템 저장소와 병합)해 리눅스/컨테이너/폐쇄망 서버에서도 즉시 동작하게 한다 | `rustls-platform-verifier`는 플랫폼별 동작이 다르므로 명시적 PEM 로드 경로를 단위 테스트로 고정 |
| TLSA-3 | Android에서는 Zscaler 등 기업 보안 앱이 사용자 인증서 저장소(`user` CA)에 루트 CA를 설치하는 경우가 많으므로, `network_security_config.xml`에 `<certificates src="system" />`와 `<certificates src="user" />`를 함께 두되 평문(cleartext)은 기존 정책대로 차단한다 | 사용자/MDM이 기기에 명시 설치한 CA만 신뢰하며 임의의 미신뢰 인증서는 계속 거부 |
| TLSA-4 | 기업 프록시 환경에서 `HTTP_PROXY` / `HTTPS_PROXY` / `ALL_PROXY` 환경변수가 설정될 수 있으므로, 외부 다운로드용 `ureq::Agent`는 시스템/환경 프록시를 존중하고, `127.0.0.1` loopback 전용 에이전트(`agent_no_proxy`, `loopback_agent`)만 계속 `proxy(None)`을 유지한다 | 로컬 추론 요청의 외부 유출 방지 + 외부 모델 다운로드의 프록시 통과 양립 |

### 3.4 미결 사항 (실행 세션 시작 시 확인 가능, 기본안 확정)

| ID | 질문 / 쟁점 | 기본안 (별도 지시 없으면 채택) |
|----|-------------|-------------------------------|
| TLSO-1 | Android 릴리스 빌드에서 `network_security_config.xml`의 `<certificates src="user" />` 허용을 기본 활성화할지, 아니면 향후 별도 플래그/설정으로 제한할지 | **기본안**: `base-config`에 `system` + `user` CA 허용(Zscaler 등 기업 MDM/사용자 CA 즉시 호환, 평문 HTTP는 기존과 동일하게 차단). 단, 앱 내 보안 문서에 명시한다 |
| TLSO-2 | 사내 CA PEM 파일 경로를 UI 설정 화면에도 노출할지, 아니면 OS 시스템 인증서 자동 신뢰 + 환경변수(`SSL_CERT_FILE` / `WEFT_CA_BUNDLE`)만으로 충분할지 | **기본안**: OS 시스템 인증서 자동 신뢰 + 환경변수(`SSL_CERT_FILE` / `WEFT_CA_BUNDLE`) 지원으로 우선 완결하고, UI 설정 추가는 검수 사이클에서 필요성이 확인될 때만 검토한다 |

---

## 4. 읽을 문서와 영향받는 코드

| 순서 | 문서 | 목적 |
|------|------|------|
| 1 | [`AGENTS.md`](../AGENTS.md), [`docs/08-dev-workflow.md`](08-dev-workflow.md) | 전역 규칙, `sherpa-onnx` 고정, 4단계 `--no-ff` 병합 |
| 2 | [`docs/25-corporate-tls-system-certs-plan.md`](25-corporate-tls-system-certs-plan.md) (본 문서) | 원인 분석, 범위·제약·확정·가정, 작업 순서와 상태 |
| 3 | [`docs/03-architecture.md`](03-architecture.md), [`docs/10-design-principles.md`](10-design-principles.md) | 코어-플랫폼 경계, 오류 분류·검증 계층 |
| 4 | [`docs/specs/processing-backends.md`](specs/processing-backends.md), [`docs/manual/build.md`](manual/build.md), [`docs/manual/macos.md`](manual/macos.md), [`docs/manual/server.md`](manual/server.md) | 백엔드·다운로드 계약 및 폐쇄망/프록시 문제 해결 안내 |

**주요 영향 코드**:
- **Core**: `crates/core/Cargo.toml`, `crates/core/src/backend/http.rs`, `crates/core/src/backend/live.rs`
- **macOS**: `apps/macos/Cargo.toml`, `apps/macos/src/platform/offline_models.rs`, `apps/macos/src/platform/model_download.rs`, `apps/macos/src/platform/local_runtime.rs`
- **Server**: `crates/server/Cargo.toml`, `crates/server/src/models.rs`
- **Android**: `apps/android/app/src/main/AndroidManifest.xml`, `apps/android/app/src/main/res/xml/network_security_config.xml`(신규), `apps/android/app/src/main/kotlin/org/libreomi/app/inference/ModelStore.kt`, `apps/android/app/src/main/res/values{,-ko}/strings.xml`
- **Docs**: `docs/manual/{build,macos,server}.md`, `docs/specs/processing-backends.md`, `README.md`(≤150줄 유지)

---

## 5. 수용 기준 (`TLSAC-1`–`TLSAC-8`)

| ID | 수용 기준 | 확인 방법 |
|----|-----------|-----------|
| TLSAC-1 | `crates/core`의 공용 HTTP 클라이언트(`backend/http.rs`)가 OS 시스템 인증서 검증기(`RootCerts::PlatformVerifier` 또는 플랫폼 검증기)와 선택적 `WEFT_CA_BUNDLE`/`SSL_CERT_FILE` PEM 추가 CA를 사용하며, 검증 비활성화 코드가 없다 | 단위 테스트 + 로컬 사설 CA HTTPS 테스트 서버 검증 |
| TLSAC-2 | `apps/macos`의 모든 온디바이스 모델·런타임·TinyASR 다운로드(`offline_models.rs`, `model_download.rs`)가 공용 시스템 인증서 TLS 빌더를 사용하며, `127.0.0.1` loopback 에이전트는 `proxy(None)`을 유지한다 | 코드 검증 + 로컬 사설 CA HTTPS 다운로드 회귀 테스트 + `./build.sh test --target app --platform macos` |
| TLSAC-3 | `crates/server`의 모델·런타임 다운로드(`models.rs`)가 공용 시스템 인증서 TLS 빌더와 `WEFT_CA_BUNDLE`/`SSL_CERT_FILE`을 사용한다 | 로컬 사설 CA HTTPS 다운로드 회귀 테스트 + `./build.sh test --target server` |
| TLSAC-4 | `crates/core/src/backend/live.rs`의 `tungstenite` WebSocket TLS 연결이 `webpki-roots` 단독이 아닌 OS 시스템 인증서(및 추가 CA)를 사용한다 | 단위/통합 테스트 + `./build.sh test --target core` |
| TLSAC-5 | Android 앱이 `network_security_config.xml`을 통해 `system` + `user` CA를 신뢰하며, `ModelStore.kt`가 TLS 인증서 오류를 명확한 오류 사유로 표면화하고 한/영 `strings.xml`이 일치한다 | `./build.sh test --target app --platform android` (`lintDebug` 포함) + `./build.sh build` APK 빌드 |
| TLSAC-6 | TLS 인증서 오류 발생 시 로그·UI에 원인(인증서 검증 실패 / 시스템 인증서·보안 프록시 확인 안내)이 드러나고, 매뉴얼(`build.md`, `macos.md`, `server.md`)에 폐쇄망/Zscaler 대응 절차가 문서화된다 | 문서·테스트 확인 + 깨진 링크 0건 |
| TLSAC-7 | iOS 셸(`--platform ios`)과 Android `arm64-v8a` 크로스컴파일에서 `platform-verifier` 등 신규 TLS 의존성 링크·빌드가 깨지지 않는다 | `./build.sh build` + `./build.sh build --platform ios` |
| TLSAC-8 | 최소 3회 독립 검수·개선 사이클(`TLS-07`–`TLS-09`)을 완료하고 최종 검수에서 치명 결함 0건을 확인하며, 모든 브랜치가 `--no-ff`로 `main`에 병합된다 | §8.2 검수 기록 + `git log --merges` + 전체 테스트 통과 |

---

## 6. 회귀 검증 방법

모든 코드 변경 브랜치와 최종 `main` 통합 시 아래 검증을 실행하고 결과를 §7·§8.3에 기록한다.

1. **사설 CA 통합 테스트 (핵심 재현·회귀 검증)**:
   - 테스트 내에서 임시 자체 서명 루트 CA + 서버 인증서를 생성하고 로컬 HTTPS(및 가능하면 WSS) 테스트 서버를 띄운다.
   - ① 미신뢰 CA로 접속 시 실패(`invalid peer certificate` 계열)함을 확인(검증 우회 없음 증명).
   - ② `WEFT_CA_BUNDLE` / `SSL_CERT_FILE`로 해당 사설 CA PEM을 주입했을 때 정상 다운로드·SHA-256 검증·응답 수신이 성공함을 확인.
   - ③ 잘못된/손상된 PEM 경로 지정 시 조용히 검증을 끄지 않고 안전하게 오류를 반환하거나 시스템 검증기로 안전 폴백함을 확인.
2. **전체 자동 테스트 및 린트**:
   - `cargo fmt --all -- --check`
   - `./build.sh test` (Rust core, server, Android 단위 테스트 + `lintDebug`)
   - `./build.sh test --target app --platform macos`
3. **크로스컴파일 · 패키징 검증**:
   - `./build.sh build` (Android APK)
   - `./build.sh build --platform ios` (iOS 셸)
   - `./build.sh build --platform macos` (macOS 앱)
4. **보안 가드 검증**:
   - `rg -n "disable_verification|danger_accept_invalid|TrustAll|X509TrustManager" crates/ apps/` 결과에 프로덕션 인증서 검증 우회 코드가 0건인지 확인.

---

## 7. 구현 순서, 의존 관계 및 작업 상태

### 의존 관계 요약
```text
TLS-01 (의존성·크로스컴파일 실측 & 공용 TLS 빌더 설계/구현)
  ├──▶ TLS-02 (crates/core HTTP + WebSocket TLS 전환)
  ├──▶ TLS-03 (apps/macos 모델 다운로더 TLS 전환)
  ├──▶ TLS-04 (crates/server 모델 다운로더 TLS 전환)
  └──▶ TLS-05 (Android network_security_config + TLS 오류 안내)
         ▼
TLS-06 (전 표면 통합 테스트 · 문서/매뉴얼 갱신)
  ▼
TLS-07 (Cycle 1 독립 검수 → Top 3+ 개선 → 병합)
  ▼
TLS-08 (Cycle 2 독립 검수 → Top 3+ 개선 → 병합)
  ▼
TLS-09 (Cycle 3 독립 검수 → 치명 결함 0건 확인 → 병합)
  ▼
TLS-10 (최종 전체 검증 · 로컬 설치 및 소유자 플레이 준비)
```

### Phase 0 — 구현 및 1차 통합

#### TLS-01 — TLS 의존성 크로스컴파일 실측 및 `crates/core` 공용 TLS 빌더 구현
- **선행**: 없음
- **상태**: `완료`
- **범위**: `ureq 3.6` `platform-verifier` feature(및 필요 시 `rustls-native-certs` / `rustls-pemfile`)가 macOS·Linux·Android `arm64-v8a`·iOS 셸 타깃에서 모두 빌드되는지 실측하고, `crates/core/src/backend/tls.rs`(또는 `http.rs` 내 공용 모듈)에 OS 시스템 인증서 + `WEFT_CA_BUNDLE`/`SSL_CERT_FILE` 추가 CA 병합 빌더와 사설 CA 단위 테스트를 구현한다.
- **완료 조건**: `TLSAC-1`, `TLSAC-7` 기반 충족, 사설 CA 미신뢰 실패 + PEM 주입 성공 테스트 통과, `cargo test -p weft-core` 통과.
- **검증 근거**: `crates/core/src/backend/tls.rs` 구현(비-Android `rustls-platform-verifier 0.7.1` + macOS `security-framework 3.7`, Android `/apex/com.android.conscrypt/cacerts`·`/system/etc/security/cacerts`·`set_platform_extra_ca_ders`, `WEFT_CA_BUNDLE`/`SSL_CERT_FILE` 엄격 PEM 파싱·OS 병합·fail-closed, `unsafe` 0건). `cargo test -p weft-core --lib backend::tls::tests` 5/5 통과(0.23s), `cargo ndk -t arm64-v8a check -p weft-core` 통과(0 오류), `cargo check --target aarch64-apple-ios -p weft-core` 통과(0 오류).
- **남은 쟁점**: Android에서 MDM/사용자 설치(`user`) CA는 앱이 `/data/misc/user/0/`를 직접 읽지 못할 수 있어 `TLS-05`에서 `AndroidCAStore` 전달 여부를 확인한다.

#### TLS-02 — `crates/core` HTTP(`http.rs`) 및 WebSocket(`live.rs`) 시스템 인증서 배선
- **선행**: `TLS-01`
- **상태**: `완료`
- **범위**: `crates/core/src/backend/http.rs`의 `agent()`(외부 통신)에 공용 TLS 빌더를 연결하고(`agent_no_proxy()`의 `proxy(None)` 유지), `crates/core/src/backend/live.rs`의 `tungstenite`를 `rustls-tls-webpki-roots` 단독에서 OS 시스템 인증서 + 추가 CA 기반 `Connector::Rustls`로 전환한다. `transport_error()`에서 인증서 오류 시 원인이 명확히 드러나게 보강한다.
- **완료 조건**: `TLSAC-1`, `TLSAC-4` 충족, `./build.sh test --target core` 통과.
- **검증 근거**: `http.rs`에 `try_agent`·`try_agent_recv_timeout`·`try_agent_no_proxy` 추가 및 `agent`·`agent_no_proxy` OS TLS 연결(`proxy(None)` 유지), `openai.rs`·`anthropic.rs`·`deepgram.rs`·`gemini.rs`·`server.rs` 전 호출부 `try_agent` 전환, `live.rs` `Connector::Rustls(tls::rustls_client_config_with_bundles(...))` 전환 및 `wss://`·HTTPS 미신뢰 CA 거부/번들 허용·오류 힌트 회귀 테스트 추가. `./build.sh test --target core` 통과(`weft-core` 387 passed/1 ignored, `mcp` 11, `replay` 3, `weft-ffi` 7, clippy 무경고).
- **남은 쟁점**: 없음.

#### TLS-03 — `apps/macos` 모델·런타임·TinyASR 다운로더 시스템 인증서 배선
- **선행**: `TLS-01` (`TLS-02`·`TLS-04`·`TLS-05`와 병렬 가능)
- **상태**: `완료`
- **범위**: `apps/macos/Cargo.toml`과 `apps/macos/src/platform/{offline_models.rs,model_download.rs}`의 `ureq::Agent` 생성부를 `crates/core` 공용 TLS 빌더로 교체한다(`local_runtime.rs`의 `loopback_agent` `proxy(None)` 유지). 인증서 검증 실패 시 UI 오류 메시지에 시스템 인증서/보안 프록시 확인 안내를 노출한다.
- **완료 조건**: `TLSAC-2` 충족, 사설 CA HTTPS 다운로드 테스트 및 `./build.sh test --target app --platform macos` 통과.
- **검증 근거**: `model_download.rs`(`http::try_agent(300s)` + `(200..300)` 명시 검사 + `annotate_transport_error`), `offline_models.rs`(`http::try_agent_recv_timeout(60s)` + `annotate_transport_error`), `local_runtime.rs`(`http::agent_no_proxy(timeout)`로 `proxy(None)` 유지), 자체 서명 CA 거부/번들 허용/Range(206)/404 회귀 테스트 추가. `cargo fmt --check -p weft-macos`, `cargo clippy -p weft-macos --all-targets -- -D warnings`, `cargo test -p weft-macos --quiet`(116 passed, 0 failed) 통과.
- **남은 쟁점**: 없음.

#### TLS-04 — `crates/server` 모델·런타임 다운로더 시스템 인증서 배선
- **선행**: `TLS-01` (`TLS-02`·`TLS-03`·`TLS-05`와 병렬 가능)
- **상태**: `완료`
- **범위**: `crates/server/Cargo.toml`과 `crates/server/src/models.rs`의 `ureq::Agent` 생성부를 공용 TLS 빌더로 교체한다(`unsafe_code = "forbid"` 유지). TUI/Web 다운로드 실패 상세에 인증서 오류 원인을 명확히 표시한다.
- **완료 조건**: `TLSAC-3` 충족, 사설 CA HTTPS 다운로드 테스트 및 `./build.sh test --target server` 통과.
- **검증 근거**: `models.rs`(`try_agent` 전환, CA 번들/TLS 인증서 오류 재시도 없이 즉시 한국어 안내 + `sanitize_tls_reason` 경고 로그), `infer.rs` loopback 2곳 `agent_no_proxy` 전환, 자체 서명 CA HTTPS 서버 즉시 실패/번들 다운로드·SHA-256·정제 단위 테스트 추가. `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test -p weft-server`(104 passed) 및 rebase 후 `models::tests`(14 passed) 통과.
- **남은 쟁점**: 없음.

#### TLS-05 — Android `network_security_config.xml` 및 `ModelStore.kt` TLS 오류 안내
- **선행**: `TLS-01` (`TLS-02`·`TLS-03`·`TLS-04`와 병렬 가능)
- **상태**: `완료`
- **범위**: `apps/android/app/src/main/res/xml/network_security_config.xml`을 추가해 `system` + `user` CA 신뢰(평문 차단 유지)를 구성하고 `AndroidManifest.xml`에 연결한다. `ModelStore.kt`에서 `SSLException`/`CertPathValidatorException` 등 인증서 오류를 일반 네트워크 오류와 구분해 로깅·안내하고, `values/strings.xml`과 `values-ko/strings.xml`을 동시 갱신한다.
- **완료 조건**: `TLSAC-5` 충족, `./build.sh test --target app --platform android` (`lintDebug` 포함) 및 `./build.sh build` 통과.
- **검증 근거**: `network_security_config.xml`(`cleartextTrafficPermitted="false"`, `system`+`user` CA)·`AndroidManifest.xml` 연결, `ModelFailure.TLS`·`isTlsCertificateFailure`(순환 cause 방어)·즉시 실패·`models_error_tls`(한/영) 반영 및 `ModelStoreTest` 회귀 테스트(SSLServerSocket 재시도 0회 포함). `./build.sh test --target app --platform android`(201 passed, 2 skipped opt-in `NativeInferenceTest`, `lintDebug` 통과), `./build.sh build`(APK) 통과.
- **남은 쟁점**: Android `crates/core` HTTP/WSS 경로는 `AndroidCAStore`의 `user:*` CA를 아직 FFI(`set_platform_extra_ca_ders`)로 전달받지 않음(`TLS-07` Cycle 1 검수 후보). `lintDebug`의 `AcceptsUserCertificates`는 `TLSO-1` 기본안에 따른 의도된 안내 항목.

#### TLS-06 — 전 표면 통합 검증 및 매뉴얼·스펙 문서 정합
- **선행**: `TLS-02`, `TLS-03`, `TLS-04`, `TLS-05`
- **상태**: `완료`
- **범위**: `docs/manual/{build,macos,server}.md`, `docs/specs/processing-backends.md`, `README.md`(≤150줄 유지)에 폐쇄망·Zscaler 환경 시스템 인증서 자동 신뢰, `WEFT_CA_BUNDLE`/`SSL_CERT_FILE`, Gradle 빌드 타임 `KeychainStore` 안내를 반영하고, §6 전체 회귀 검증(Android APK·iOS 셸·macOS 앱 포함)을 통과시킨다.
- **완료 조건**: `TLSAC-1`–`TLSAC-7` 모두 충족, 깨진 링크 0건, 사이클 1 검수 입력본 준비.
- **검증 근거**: `README.md`(147줄)·`docs/manual/{build,macos,server}.md`·`docs/specs/processing-backends.md` 갱신. `cargo fmt --check -p weft-core -p weft-ffi -p weft-server -p weft-macos` 통과(`--all`은 외부 `vendor/tinyasr` 포함이라 워크스페이스 4종 기준 확인), `./build.sh test`·`./build.sh test --target app --platform macos`·`./build.sh build`(Android APK)·`./build.sh build --platform ios`(`Weft.app`)·`./build.sh build --platform macos`(`Weft.app` + `WeftWidget.appex`) 전부 통과(보안 가드 프로덕션 우회 0건).
- **남은 쟁점**: Cycle 1 독립 검수(`TLS-07`) 투입 준비 완료.

### Phase 1–3 — 재귀적 검수·개선 루프 (최소 3사이클)

매 사이클마다 구현 문맥 없는 새 `research` 읽기 전용 독립 검수 에이전트에 현재 `main` 병합본의 코드 diff, 테스트 출력, 보안/경계 점검 결과를 투입해 **가장 어색하거나 고쳐야 할 점 Top 3**(+ 보완 가치가 있는 추가 항목, 사소한 수정은 가지수 미산입)를 도출하고, 요건으로 재구현·검증·`--no-ff` 병합한다. 3회차에서도 치명 결함이 남아 있으면 `Cycle 4`를 추가한다.

#### TLS-07 — Cycle 1: 독립 검수 → Top 3(+추가/사소) → 재구현·검증·병합
- **선행**: `TLS-06`
- **상태**: `완료`
- **완료 조건**: 증거 수집 → 독립 검수 → §8.2 기록 → 수정 구현·검증 → `main` `--no-ff` 병합.
- **검증 근거**: 독립 검수(높음 3·중간 3·사소 5) 전량 반영. `weft-core`·`weft-ffi`·`weft-server` 테스트(`./build.sh test`: Android 201 passed/2 skipped·`lintDebug` 포함), `./build.sh test --target app --platform macos`(116 passed), `./build.sh build --platform ios`, `cargo ndk -t arm64-v8a check -p weft-core -p weft-ffi` 전부 무경고 통과.
- **남은 쟁점**: Cycle 2 독립 검수(`TLS-08`) 재투입.

#### TLS-08 — Cycle 2: Cycle 1 산출물 재투입 검수 → Top 3(+추가/사소) → 재구현·검증·병합
- **선행**: `TLS-07`
- **상태**: `완료`
- **완료 조건**: Cycle 1 병합본 재투입 → 독립 검수 → §8.2 기록 → 수정 구현·검증 → `main` `--no-ff` 병합.
- **검증 근거**: Cycle 2 독립 검수(높음 3·중간 3·사소 4) 전량 반영. `./build.sh test`(core 397·ffi 7·server 104·Android 201+`lintDebug`), `./build.sh test --target app --platform macos`(116 passed), `./build.sh build --platform ios`, `cargo ndk -t arm64-v8a check -p weft-core -p weft-ffi` 전부 무경고 통과.
- **남은 쟁점**: Cycle 3 독립 검수(`TLS-09`) 최종 판정 대기.

#### TLS-09 — Cycle 3: Cycle 2 산출물 재투입 검수 → 치명 결함 0건 확인 → 재구현·검증·병합
- **선행**: `TLS-08`
- **상태**: `완료`
- **완료 조건**: Cycle 2 병합본 재투입 → 치명 결함 0건 판정(잔존 시 Cycle 4 추가) → §8.2·§8.3 갱신 → `main` `--no-ff` 병합.
- **검증 근거**: Cycle 3(높음 1·중간 2·추가 3·사소 5) → `fix/2027-01-02-tls-cycle3` 병합(`b7a1c37`), Cycle 4(높음 1·중간 2·사소 6) → `fix/2027-01-02-tls-cycle4` 병합(`1e2a47e`), Cycle 5 최종 확인 검수 **`치명/높음 결함 0건 (통과)`** (중간 0건, 보안 경계 프로덕션 우회 0건).
- **남은 쟁점**: 낮음·사소 4건(IPv4-mapped IPv6 CIDR `prefix - 96` 보정, `foo=open(/tmp/a.pem)` 및 다중 토큰 `Cookie:`, `ip_in_cidr`/`saw_retryable` 전용 단위 테스트, `out_tmp` 정리)은 비차단 후속 항목으로 기록.

#### TLS-10 — 최종 전체 검증·로컬 설치 및 소유자 플레이 준비
- **선행**: `TLS-09`
- **상태**: `완료`
- **범위**: §6 전체 검증, macOS 앱 설치(`./build.sh install --platform macos --mode release` 등 가능 범위), 연결 Android 기기 설치, 소유자 폐쇄망/Zscaler 실기기 플레이 체크리스트 제공(`push`는 별도 요청 시).
- **완료 조건**: `TLSAC-8` 충족, `git status` 클린, `main` 병합 완료.
- **검증 근거**: `cargo fmt --check -p weft-core -p weft-ffi -p weft-server -p weft-macos` 통과, 보안 가드(`disable_verification`/`danger_accept_invalid`/`TrustAll`/`X509TrustManager`) 프로덕션 0건, 직전 `./build.sh test`·`./build.sh test --target app --platform macos` 전부 통과, `./build.sh build`(Android APK)·`./build.sh build --platform ios`(`Weft.app`)·`./build.sh build --target server --mode release`(`target/release/weft-server`)·`./build.sh install --platform macos --mode release`(`~/Applications/Weft.app` 원자적 설치·서명 검증) 통과, 연결 Android 기기 3종(`SM_F966N`, `2412DPC0AG`, `TB322FC`) debug APK 설치 완료(`push` 미수행).
- **남은 쟁점**: 실제 Zscaler/기업 프록시 실기기 검증과 비차단 낮음·사소 4건은 소유자 확인 및 후속 작업으로 이관.

---

## 8. 인계 방법 및 진행 기록

### 8.1 세션 인계 규칙
1. 실행 세션 시작 시 §3(제약·확정·가정·미결), §4(읽을 문서), §7(작업 상태)을 먼저 읽는다.
2. 각 작업을 마칠 때마다 본 문서의 **상태(`대기`/`진행`/`차단`/`완료`), 검증 근거, 남은 쟁점**과 §8.3 진행 기록을 같은 브랜치에서 갱신한다.
3. 독립 검수 사이클(`TLS-07`–`TLS-09`)마다 검수 입력본, 선정 Top 3(+추가 항목), 사소한 즉시 수정, 반영 브랜치·검증 결과를 §8.2에 기록한다.
4. `main` 병합은 반드시 [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4의 4단계(`B` 기록 → rebase·검증 `T` → 조상/단일 작업 확인 → `--no-ff` 후 `HEAD^1`/`HEAD^2` 확인)를 브랜치마다 반복한다. `push`는 소유자 요청 전까지 하지 않는다.

### 8.2 사이클별 독립 검수 기록
| 사이클 | 검수 입력본 | 선정 Top 3 (+추가 항목) | 사소한 즉시 수정 (미산입) | 반영 브랜치 / 검증 결과 |
|--------|-------------|-------------------------|---------------------------|-------------------------|
| Cycle 1 (`TLS-07`) | `a46c366..HEAD` (`TLS-01`–`TLS-06` 병합본) | **Top 3(높음)**: (1) Android `ModelStore.isTlsCertificateFailure` 일반 `SSLException` 과분류 → `CertPath*`/`CertificateException`/`SSLPeerUnverifiedException` 및 인증서 검증 실패 `SSLHandshakeException`으로 축소 + 실제 `keytool` `SSLContext`·드롭 재시도 테스트 교체 (2) Android `crates/core` `user:*` CA 미주입 → `weft-ffi` `set_extra_ca_ders` 노출 + `AndroidCaCerts.kt`·`AppGraph.kt` `AndroidCAStore` 주입 (3) `live.rs` `wss://` 프록시 미지원·`RUSTLS_CACHE` 미사용·인증서 오류 무한 재시도 → `HTTPS_PROXY`/`ALL_PROXY`/`HTTP_PROXY`/`NO_PROXY` `CONNECT` 터널(loopback 제외·Basic 인증)·캐시 사용·`Permanent` 즉시 종료 + 회귀 테스트. **추가(중간 3)**: (1) `SharedRustlsConnector`로 HTTP/WSS 단일 `Arc<ClientConfig>` 공유(iOS/macOS `PlatformVerifier` 강등·`Unspecified` 해소, `weft-core` 미사용 `security-framework`/`rustls-native-certs` 제거) (2) `annotate_transport_error_raw`(원본 판별 후 절단)·`is_tls_certificate_error` 축소·`models.rs` `body.read` TLS 오류 감지 (3) `tls::sanitize_error_reason` 공용화·우회 차단 + 환경변수 서브프로세스 E2E 테스트 | `load_pem_certs` 정규 파일·16 MiB 상한·문서 표현 정정, `annotate_transport_error` 중복 힌트 방지, macOS 다운로더 오류 정제 통일, `docs/manual/build.md`·`processing-backends.md` Android 경로·FFI 기재 보강 | `fix/2027-01-02-tls-cycle1` / core·ffi·server·Android(201)·macOS(116)·iOS·NDK 전부 통과 |
| Cycle 2 (`TLS-08`) | `a46c366..f048e0b` (Cycle 1 병합본 중점) | **Top 3(높음)**: (1) Android `setExtraCaDers` 콜드 스타트 레이스·단일 엔트리 예외 전체 폐기 → `Core.open()` 이전 이동·복귀 시 재동기화(빈 목록 포함)·`AndroidCaCerts.kt` 별칭 단위 `runCatching` 격리 (2) `live.rs` HTTP `CONNECT` 경계 결함 → `tunnel_via_connect` 단일 데드라인(slowloris 방지), `NO_PROXY` `*.`/CIDR/trailing dot/`IpAddr::is_loopback()`, `parse_http_proxy` 대소문자 무시·`?`/`#`/제어문자 거부, `ureq` 우선순위(`ALL_PROXY→HTTPS_PROXY→HTTP_PROXY`) 정합, 롤오버 중 `Permanent` 경고 로그 (3) `tls::sanitize_error_reason` 우회(`Authorization:Bearer <tok>` 등) 및 `http::transport_error`/`live::classify` 정제·재시도 분류 불일치 → 스킴 무공백·`X-Goog-Api-Key:`/`Cookie:`/`file:`/`data:`/제어문자 차단 강화, 양쪽 정제 통일, `http::transport_error` TLS 인증서 오류 `Permanent` 통일. **추가(중간 3)**: (1) `SharedRustlsConnector` 남은 타임아웃 차감·SOCKS 미지원 경고 로그 (2) `try_agent_recv_timeout` `timeout_recv_body` 적용·macOS `206 Content-Range` 검증·`model_download.rs` 512 MiB 상한·Android 중첩 `SSLHandshakeException` 누적 판별 (3) `load_pem_certs` `File::open` 기반 TOCTOU 해소·`is_tls_certificate_error` `"invalid dns name"` 제거 및 camelCase alert 추가 | `tls.rs` 주석(`CustomRustlsConnector`→`SharedRustlsConnector`, `agent_no_proxy`), `docs/manual/macos.md` `rustls-platform-verifier`·6대/3대 문구 정합, `docs/specs/processing-backends.md` 단계 범위·계약 정합 | `fix/2027-01-02-tls-cycle2` / core·ffi·server·Android(201)·macOS(116)·iOS·NDK 전부 통과 |
| Cycle 3 (`TLS-09`) | `a46c366..a764e0c` (Cycle 2 병합본 중점) | **Top 3**: (1) **높음** — `http::transport_error` `Permanent`가 코어 Fallback을 차단하고 `weft-server`에서 TLS 실패를 `rejected_by_model`/`bad_request`로 오분류 → `tls::is_tls_permanent_error` 도입으로 코어 `should_fallback` 전환 복구(`401/403` 분리) 및 `server/{queue,live,cloud}.rs` `tls_error` 분리 (2) **중간** — `live.rs` `CONNECT` `remaining == 0` 경계 및 후속 TLS `SO_RCVTIMEO` 미복원 → `is_zero()` 즉시 타임아웃 + 터널 후 `CONNECT_TIMEOUT` 복원 (3) **중간** — `sanitize_error_reason` 잔여 우회(`Authorization:"Bearer ..."`, `Bearer:`, `Basic:`, `X-Auth-Token:`, `authorization=`/`token_id=`/하이픈) 차단. **추가(3)**: (1) 공용 `http::is_valid_content_range_206`(서버+macOS 통일 및 `.part` 초기화) (2) `parse_http_proxy` `[::1]garbage`·`NO_PROXY` 잘못된 포트·`::ffff:127.0.0.1` loopback·`ws://` `CONNECT` 제외 (3) SOCKS 경고 중복 억제(`no_proxy` 생략)·`set_platform_extra_ca_ders` 동일 목록 캐시 유지 | Unix `O_NONBLOCK` FIFO 방어(`rustix/fs` 추가), `model_download.rs` 스트림 실패 시 `gz_tmp` 삭제, `AppGraph.kt` `init {}` 및 `AndroidCaCerts.kt` 반복자 예외 격리, `docs/manual/build.md`·`processing-backends.md` §4 OA-9 정합 | `fix/2027-01-02-tls-cycle3` / core·ffi·server·Android(201+APK)·macOS(116+앱)·iOS·NDK 전부 통과 |
| Cycle 4 (`TLS-09` 확인) | `a46c366..b7a1c37` (Cycle 3 병합본 중점) | **잔존 결함 해소**: (1) **높음** — `sanitize_error_reason` `x-api-key=` 등 대입식 누락 + 200자 절단 공허 테스트(실측 `err='/var/x.pem'` 포함) → `SECRET_KEYS` 확장(`x_api_key` 등 6종), `authorization=Bearer ...` 공백 스킴 마스킹, `looks_like_path_wrapped` `=` 추가, `tls.rs`·`models.rs` 테스트를 <200자 그룹별 단언으로 분리 (2) **중간** — 200자 초과 원본 시 `is_tls_permanent_error` `false` → `"certificate verification failed"` 토큰 추가 + 회귀 단언 (3) **중간** — `server/queue.rs` `saw_tls_error`가 `Retryable`/미준비 `Local`을 덮는 우선순위 역전·문구 불일치 → `saw_retryable` 우선 + `"tls_error"` 문구 정합 | `model_download.rs` `write_all`/`flush`/`gunzip spawn` 실패 시 `gz_tmp` 정리, `is_valid_content_range_206` 대소문자 무관·ASCII 숫자만 허용(`+` 차단), `ip_in_cidr` `to_canonical()`, `AndroidCaCerts.kt` 연속 예외 16회 상한, `load_pem_certs` 주석 정정 | `fix/2027-01-02-tls-cycle4` / core·ffi·server·Android(201+`lintDebug`)·macOS(116) 전부 통과 |
| Cycle 5 (`TLS-09` 최종) | `b7a1c37..1e2a47e` (전체 `a46c366..1e2a47e` 보안 경계) | **`치명/높음 결함 0건 (통과)`** — 중간 0건, `tls.rs`·`models.rs` 비공허 `<200자` 테스트 길이 실측 통과, `certificate verification failed`·`queue.rs` `saw_retryable` 우선순위·`model_download.rs` 정리·`Content-Range`·`AndroidCaCerts` 상한·보안 경계 0건 전부 PASS | (비차단 낮음·사소 4건 기록: IPv4-mapped IPv6 CIDR `prefix`, `foo=open(/path)`/다중 토큰 `Set-Cookie`, `ip_in_cidr`/`saw_retryable` 전용 테스트, `out_tmp` 정리) | 통과 (`main` `1e2a47e` 기준) |

### 8.3 진행 기록
| 날짜 | 작업 | 요약 및 검증 근거 | 브랜치 |
|------|------|-------------------|--------|
| 2027-01-02 | 계획 수립 | `f01897e` 기준 `ureq 3.6`(`webpki-roots`), `tungstenite 0.30`(`rustls-tls-webpki-roots`), Android `network_security_config` 부재 실측을 바탕으로 폐쇄망·Zscaler 시스템 인증서 TLS 대응 및 3회 재귀 검수 계획(`TLS-01`–`TLS-10`) 작성 및 지침·목차 연결 | `docs/2027-01-02-corporate-tls-system-certs-plan` |
| 2027-01-02 | `TLS-01` | `crates/core/src/backend/tls.rs` 공용 TLS 빌더 구현(`rustls-platform-verifier 0.7`, `rustls-native-certs 0.8`, `rustls-pki-types 1`, macOS `security-framework 3.7`, `tungstenite` `rustls-tls-native-roots` 전환). Android `arm64-v8a`는 `rustls-platform-verifier` JNI 의존성을 피해 시스템 CA 디렉터리 + `set_platform_extra_ca_ders` 경로로 실측·확정. 사설 CA 단위 테스트 5건, Android NDK·iOS `check` 통과 | `feat/2027-01-02-core-tls-builder` |
| 2027-01-02 | `TLS-02` | `http.rs`(`try_agent`/`try_agent_recv_timeout`/`try_agent_no_proxy`, `agent` 폴백 안전성, `transport_error` TLS 힌트)·`live.rs`(`Connector::Rustls` 전환)·5대 백엔드 배선 및 `wss://`/HTTPS 회귀 테스트. `./build.sh test --target core` 통과 | `feat/2027-01-02-core-http-wss-tls` |
| 2027-01-02 | `TLS-03` | `apps/macos` `model_download.rs`·`offline_models.rs` 공용 TLS 빌더 전환, `local_runtime.rs` `agent_no_proxy` 일원화, TLS 오류 힌트·회귀 테스트 추가. `cargo clippy`/`cargo test -p weft-macos`(116 passed) 통과 | `feat/2027-01-02-macos-tls` |
| 2027-01-02 | `TLS-04` | `crates/server` `models.rs` TLS 오류 무음 삼킴 제거·즉시 실패·로그 정제, `infer.rs` loopback `agent_no_proxy` 전환, 사설 CA 회귀 테스트 추가. `cargo clippy`/`cargo test -p weft-server`(104 passed) 통과 | `feat/2027-01-02-server-tls` |
| 2027-01-02 | `TLS-05` | Android `network_security_config.xml`(`system`+`user` CA, 평문 차단)·`ModelFailure.TLS`·`isTlsCertificateFailure`·한/영 안내 및 회귀 테스트 추가. Android 테스트(201 passed, 2 skipped)·`lintDebug`·APK 빌드 통과 | `feat/2027-01-02-android-tls` |
| 2027-01-02 | `TLS-06` | `README.md`(147줄)·`docs/manual/{build,macos,server}.md`·`docs/specs/processing-backends.md` 폐쇄망/Zscaler TLS 안내 반영. 전체 테스트·Android/iOS/macOS 빌드 전부 통과 | `docs/2027-01-02-tls-docs-and-integration` |
| 2027-01-02 | `TLS-07` | Cycle 1 독립 검수(높음 3·중간 3·사소 5) 전량 수정: Android 인증서 오류 축소·`AndroidCAStore` FFI 주입, `live.rs` `CONNECT` 프록시·캐시·즉시 실패, `SharedRustlsConnector` 단일화, `sanitize_error_reason` 공용·강화, 환경변수 E2E 테스트. 전 플랫폼 검증 통과 | `fix/2027-01-02-tls-cycle1` |
| 2027-01-02 | `TLS-08` | Cycle 2 독립 검수(높음 3·중간 3·사소 4) 전량 수정: Android `Core.open()` 이전 CA 주입·복귀 재동기화·별칭 격리, `live.rs` slowloris 데드라인·CIDR/`*.` `NO_PROXY`·롤오버 로그, `sanitize_error_reason` 스킴 무공백 우회 차단·`http::transport_error` `Permanent` 통일, TOCTOU·`timeout_recv_body`·`Content-Range` 검증. 전 플랫폼 검증 통과 | `fix/2027-01-02-tls-cycle2` |
| 2027-01-02 | `TLS-09` | Cycle 3 독립 검수(높음 1·중간 2·추가 3·사소 5) 전량 수정: `is_tls_permanent_error` Fallback/서버 `tls_error` 분리, `live.rs` `SO_RCVTIMEO` 복원·프록시 경계, `sanitize_error_reason` 잔여 우회 차단, 공용 `Content-Range` 206 검증, `rustix/fs` 단독 빌드 결함 수정. 전 플랫폼 검증 통과(Cycle 4 최종 확인 예정) | `fix/2027-01-02-tls-cycle3` |
| 2027-01-02 | `TLS-09` (Cycle 4) | Cycle 4 확인 검수(높음 1·중간 2·사소 6) 전량 수정: `SECRET_KEYS` 확장·`err=` 경로 마스킹·<200자 비공허 테스트 분리, `"certificate verification failed"` 추가, `server/queue.rs` `saw_retryable` 우선순위·문구 정합, `gz_tmp` 정리·`Content-Range` ASCII 숫자·`ip_in_cidr` canonical·`AndroidCaCerts` 루프 상한. 전체 테스트 통과 | `fix/2027-01-02-tls-cycle4` |
| 2027-01-02 | `TLS-09` (Cycle 5) | 최종 확인 검수 **`치명/높음 결함 0건 (통과)`**(중간 0건, 보안 경계 프로덕션 우회 0건). `TLS-09` 완료 | `docs/2027-01-02-tls-09-complete` |
| 2027-01-02 | `TLS-10` | 최종 fmt·보안 가드·Android APK·iOS `.app`·`weft-server` release 빌드, `~/Applications/Weft.app` release 설치·서명 검증, 연결 Android 기기 3종(`SM_F966N`, `2412DPC0AG`, `TB322FC`) debug APK 설치 완료(`push` 미수행) | `docs/2027-01-02-tls-10-complete` |
