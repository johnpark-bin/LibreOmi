//! OS 시스템 인증서 저장소와 선택적 추가 CA 번들(`WEFT_CA_BUNDLE`, `SSL_CERT_FILE`) 기반 공용 TLS 설정.
//!
//! 인증서 검증 비활성화(`disable_verification`, TrustAll 등)는 절대 제공하지 않는다.
//! - 비-Android(macOS, iOS, Linux, Windows): `rustls-platform-verifier` 단일 `Arc<ClientConfig>`를
//!   `ureq`(`SharedRustlsConnector`)와 `tungstenite`(`Connector::Rustls`)가 함께 써서 추가 CA 지정 시에도
//!   OS 검증기(iOS Apple 루트·macOS Keychain·CRL/OCSP)를 유지한다.
//! - Android: JNI 초기화 없이도 동작하도록 시스템 CA 디렉터리(`/apex/com.android.conscrypt/cacerts`,
//!   `/system/etc/security/cacerts`, 보조 `/data/misc/user/0/cacerts-added`)와 플랫폼이
//!   `KeyStore("AndroidCAStore")`로 읽어 FFI(`set_extra_ca_ders`)로 주입한 DER 인증서를 병합한다.
//! - `WEFT_CA_BUNDLE` 또는 `SSL_CERT_FILE`이 지정되면 정규 파일·크기 상한을 검사하고 PEM 인증서를
//!   파싱해 OS 신뢰 저장소와 병합한다(비-`CERTIFICATE` 블록은 건너뛰며, 손상된 `CERTIFICATE` 블록·
//!   누락·비정규 파일·크기 초과·0건은 조용히 검증을 끄지 않고 `BackendError::Permanent`로 실패한다).

use std::{
    collections::HashSet,
    env, fmt,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};

#[cfg(target_os = "android")]
use rustls::RootCertStore;
use rustls::{
    ClientConfig, ClientConnection, StreamOwned,
    crypto::{CryptoProvider, aws_lc_rs},
};
use rustls_pki_types::{CertificateDer, ServerName, pem::PemObject};
use ureq::{
    Agent, Error as UreqError,
    config::Config,
    unversioned::{
        resolver::DefaultResolver,
        transport::{
            Buffers, ConnectProxyConnector, ConnectionDetails, Connector, Either, LazyBuffers,
            NextTimeout, TcpConnector, Transport, TransportAdapter,
        },
    },
};

use super::{BackendError, BackendResult};

/// Weft 전용 추가 CA 번들(PEM) 환경변수. OS 신뢰 저장소와 함께 신뢰한다.
pub const ENV_WEFT_CA_BUNDLE: &str = "WEFT_CA_BUNDLE";
/// OpenSSL 호환 CA 번들(PEM) 환경변수. 지정 시 OS 신뢰 저장소와 함께 신뢰한다.
pub const ENV_SSL_CERT_FILE: &str = "SSL_CERT_FILE";

/// CA PEM 파일 크기 상한(16 MiB). FIFO·거대 파일 읽기 DoS를 막는다.
const MAX_CA_BUNDLE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_REASON_CHARS: usize = 200;

/// TLS 인증서 오류 안내에 붙이는 진단 문구.
pub const TLS_ERROR_HINT: &str = "TLS certificate verification failed; check OS trusted roots, proxy CA, or WEFT_CA_BUNDLE/SSL_CERT_FILE";

/// 안드로이드 등에서 플랫폼이 `KeyStore("AndroidCAStore")`로 읽어 전달한 추가 CA DER 목록.
static PLATFORM_EXTRA_CAS: RwLock<Vec<CertificateDer<'static>>> = RwLock::new(Vec::new());
static PLATFORM_EXTRA_GEN: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
struct BundleCacheEntry {
    label: String,
    path: PathBuf,
    stamp: Option<(u64, Option<SystemTime>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CacheKey {
    bundles: Vec<BundleCacheEntry>,
    platform_gen: u64,
}

static RUSTLS_CACHE: Mutex<Option<(CacheKey, Arc<ClientConfig>)>> = Mutex::new(None);
static LAST_SOCKS_WARNED: Mutex<Option<String>> = Mutex::new(None);

/// 플랫폼 계층(예: Android `AndroidCAStore`)에서 읽은 추가 루트 CA DER 목록을 등록한다.
/// 내용이 동일하면 캐시 세대를 올리지 않고, 빈 목록을 넘기면 기존 추가 목록을 비운다.
pub fn set_platform_extra_ca_ders(certs: Vec<Vec<u8>>) {
    let parsed: Vec<CertificateDer<'static>> = certs
        .into_iter()
        .filter(|b| !b.is_empty())
        .map(CertificateDer::from)
        .collect();
    if let Ok(mut guard) = PLATFORM_EXTRA_CAS.write()
        && *guard != parsed
    {
        *guard = parsed;
        PLATFORM_EXTRA_GEN.fetch_add(1, Ordering::Relaxed);
    }
}

fn platform_extra_ca_ders() -> Vec<CertificateDer<'static>> {
    PLATFORM_EXTRA_CAS
        .read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn crypto_provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

/// 환경변수 조회 함수로부터 `(변수명, 경로)` 목록을 중복 없이 순서대로 추출한다.
pub fn ca_bundle_paths_from(get: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, PathBuf)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for key in [ENV_WEFT_CA_BUNDLE, ENV_SSL_CERT_FILE] {
        if let Some(raw) = get(key) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let path = PathBuf::from(trimmed);
                if seen.insert(path.clone()) {
                    out.push((key, path));
                }
            }
        }
    }
    out
}

/// 현재 프로세스 환경의 `WEFT_CA_BUNDLE`, `SSL_CERT_FILE` 목록을 돌려준다.
pub fn ca_bundle_paths() -> Vec<(&'static str, PathBuf)> {
    ca_bundle_paths_from(|k| env::var(k).ok())
}

fn file_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn cache_key(bundles: &[(&str, PathBuf)]) -> CacheKey {
    CacheKey {
        bundles: bundles
            .iter()
            .map(|(k, p)| BundleCacheEntry {
                label: (*k).to_owned(),
                path: p.clone(),
                stamp: file_stamp(p),
            })
            .collect(),
        platform_gen: PLATFORM_EXTRA_GEN.load(Ordering::Relaxed),
    }
}

/// 정규 파일(심볼릭 링크 대상 포함)의 PEM에서 모든 `CERTIFICATE` 블록을 읽는다.
/// Unix에서 `open_nonblocking_regular`(`O_NONBLOCK`)로 연 핸들에서 메타데이터·크기 상한을 검사해 FIFO 블로킹과 TOCTOU를 막는다.
/// 비-`CERTIFICATE` 블록은 건너뛰며, 누락·비정규 파일·크기 초과·손상된 `CERTIFICATE` 블록·0건은 실패한다.
/// 오류 메시지에는 파일 경로 원문을 넣지 않는다.
pub fn load_pem_certs(label: &str, path: &Path) -> BackendResult<Vec<CertificateDer<'static>>> {
    let file = open_nonblocking_regular(path).map_err(|e| {
        BackendError::Permanent(format!(
            "invalid CA bundle {label}: cannot open ({})",
            short_reason(&e.to_string())
        ))
    })?;
    let meta = file.metadata().map_err(|e| {
        BackendError::Permanent(format!(
            "invalid CA bundle {label}: cannot stat ({})",
            short_reason(&e.to_string())
        ))
    })?;
    if !meta.is_file() {
        return Err(BackendError::Permanent(format!(
            "invalid CA bundle {label}: not a regular file"
        )));
    }
    if meta.len() > MAX_CA_BUNDLE_BYTES {
        return Err(BackendError::Permanent(format!(
            "invalid CA bundle {label}: file too large"
        )));
    }
    let mut bytes = Vec::new();
    file.take(MAX_CA_BUNDLE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| {
            BackendError::Permanent(format!(
                "invalid CA bundle {label}: cannot read ({})",
                short_reason(&e.to_string())
            ))
        })?;
    if bytes.len() as u64 > MAX_CA_BUNDLE_BYTES {
        return Err(BackendError::Permanent(format!(
            "invalid CA bundle {label}: file too large"
        )));
    }
    let mut certs = Vec::new();
    for item in CertificateDer::pem_slice_iter(&bytes) {
        let cert = item.map_err(|e| {
            BackendError::Permanent(format!(
                "invalid CA bundle {label}: parse error ({})",
                short_reason(&e.to_string())
            ))
        })?;
        certs.push(cert);
    }
    if certs.is_empty() {
        return Err(BackendError::Permanent(format!(
            "invalid CA bundle {label}: no CERTIFICATE entries found"
        )));
    }
    Ok(certs)
}

fn load_extra_certs(bundles: &[(&str, PathBuf)]) -> BackendResult<Vec<CertificateDer<'static>>> {
    let mut certs = Vec::new();
    for (label, path) in bundles {
        certs.extend(load_pem_certs(label, path)?);
    }
    certs.extend(platform_extra_ca_ders());
    Ok(dedup_certs(certs))
}

fn dedup_certs(certs: Vec<CertificateDer<'static>>) -> Vec<CertificateDer<'static>> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(certs.len());
    for cert in certs {
        if seen.insert(cert.as_ref().to_vec()) {
            out.push(cert);
        }
    }
    out
}

/// Unix에서 FIFO 경로가 `open()`에서 무한 블로킹되지 않도록 `O_NONBLOCK`으로 연다.
fn open_nonblocking_regular(path: &Path) -> std::io::Result<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
            .open(path)
    }
    #[cfg(not(unix))]
    {
        File::open(path)
    }
}

fn short_reason(text: &str) -> String {
    text.chars().take(120).collect()
}

#[cfg(target_os = "android")]
fn load_android_system_certs() -> Vec<CertificateDer<'static>> {
    const DIRS: &[&str] = &[
        "/apex/com.android.conscrypt/cacerts",
        "/system/etc/security/cacerts",
        "/data/misc/user/0/cacerts-added",
    ];
    let mut certs = Vec::new();
    for dir in DIRS {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            for cert in CertificateDer::pem_slice_iter(&bytes).flatten() {
                certs.push(cert);
            }
        }
    }
    dedup_certs(certs)
}

/// 현재 환경변수(`WEFT_CA_BUNDLE`, `SSL_CERT_FILE`)를 반영한 `rustls::ClientConfig`(HTTP·WebSocket 공용)를 반환한다.
pub fn rustls_client_config() -> BackendResult<Arc<ClientConfig>> {
    let bundles = ca_bundle_paths();
    let key = cache_key(&bundles);
    if let Ok(guard) = RUSTLS_CACHE.lock()
        && let Some((cached_key, cached_cfg)) = guard.as_ref()
        && *cached_key == key
    {
        return Ok(cached_cfg.clone());
    }
    let cfg = rustls_client_config_with_bundles(&bundles)?;
    if let Ok(mut guard) = RUSTLS_CACHE.lock() {
        *guard = Some((key, cfg.clone()));
    }
    Ok(cfg)
}

/// 명시된 추가 CA 번들 경로 목록을 OS 검증기와 병합한 `rustls::ClientConfig`를 만든다.
pub fn rustls_client_config_with_bundles(
    bundles: &[(&str, PathBuf)],
) -> BackendResult<Arc<ClientConfig>> {
    let provider = crypto_provider();
    let extra = load_extra_certs(bundles)?;

    #[cfg(not(target_os = "android"))]
    {
        let verifier = if extra.is_empty() {
            rustls_platform_verifier::Verifier::new(provider.clone())
        } else {
            rustls_platform_verifier::Verifier::new_with_extra_roots(extra, provider.clone())
        }
        .map_err(|e| {
            BackendError::Retryable(format!(
                "TLS verifier init failed: {}",
                short_reason(&e.to_string())
            ))
        })?;
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| {
                BackendError::Retryable(format!(
                    "TLS config error: {}",
                    short_reason(&e.to_string())
                ))
            })?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        Ok(Arc::new(config))
    }

    #[cfg(target_os = "android")]
    {
        let mut merged = load_android_system_certs();
        merged.extend(extra);
        let merged = dedup_certs(merged);
        if merged.is_empty() {
            return Err(BackendError::Retryable(
                "no native root CA certificates found".into(),
            ));
        }
        let mut store = RootCertStore::empty();
        let (added, _) = store.add_parsable_certificates(merged);
        if added == 0 {
            return Err(BackendError::Retryable(
                "no valid root CA certificates found".into(),
            ));
        }
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| {
                BackendError::Retryable(format!(
                    "TLS config error: {}",
                    short_reason(&e.to_string())
                ))
            })?
            .with_root_certificates(store)
            .with_no_client_auth();
        Ok(Arc::new(config))
    }
}

/// `ureq` 커넥터에 공용 `Arc<ClientConfig>`를 직접 주입하는 래퍼.
/// `RootCerts::Specific` 강등 없이 OS 검증기와 추가 CA 병합 결과를 HTTP에서도 그대로 쓴다.
struct SharedRustlsConnector(Arc<ClientConfig>);

impl fmt::Debug for SharedRustlsConnector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedRustlsConnector").finish()
    }
}

impl<In: Transport> Connector<In> for SharedRustlsConnector {
    type Out = Either<In, SharedRustlsTransport>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, UreqError> {
        let Some(transport) = chained else {
            return Err(UreqError::Io(std::io::Error::other(
                "TLS connector requires a chained transport",
            )));
        };
        if !details.needs_tls() || transport.is_tls() {
            return Ok(Some(Either::A(transport)));
        }
        let host = details
            .uri
            .host()
            .ok_or_else(|| UreqError::BadUri("missing host for TLS".into()))?
            .trim_start_matches('[')
            .trim_end_matches(']');
        let server_name: ServerName<'_> = ServerName::try_from(host)
            .map_err(|_| UreqError::Tls("Rustls invalid dns name error"))?
            .to_owned();
        let mut conn = ClientConnection::new(self.0.clone(), server_name)?;
        let mut sock = TransportAdapter::new(transport.boxed(), details.current_time.clone());
        let mut timeout = details.timeout;
        if let (
            ureq::unversioned::transport::time::Instant::Exact(started),
            ureq::unversioned::transport::time::Duration::Exact(budget),
        ) = (details.now, timeout.after)
        {
            timeout.after = ureq::unversioned::transport::time::Duration::Exact(
                budget.saturating_sub(started.elapsed()),
            );
        }
        sock.set_timeout(timeout);
        conn.complete_io(&mut sock)?;
        let stream = StreamOwned { conn, sock };
        let buffers = LazyBuffers::new(
            details.config.input_buffer_size(),
            details.config.output_buffer_size(),
        );
        Ok(Some(Either::B(SharedRustlsTransport { buffers, stream })))
    }
}

struct SharedRustlsTransport {
    buffers: LazyBuffers,
    stream: StreamOwned<ClientConnection, TransportAdapter>,
}

impl fmt::Debug for SharedRustlsTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedRustlsTransport").finish()
    }
}

impl Transport for SharedRustlsTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), UreqError> {
        self.stream.get_mut().set_timeout(timeout);
        let output = &self.buffers.output()[..amount];
        self.stream.write_all(output)?;
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, UreqError> {
        self.stream.get_mut().set_timeout(timeout);
        let input = self.buffers.input_append_buf();
        let amount = self.stream.read(input)?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        self.stream.get_mut().get_mut().is_open()
    }

    fn is_tls(&self) -> bool {
        true
    }
}

/// 지정한 `ureq::config::Config`와 공용 `rustls::ClientConfig`로 `ureq::Agent`를 조립한다.
pub fn build_ureq_agent(config: Config, client_config: Arc<ClientConfig>) -> Agent {
    if config.proxy().is_some() {
        warn_if_socks_proxy_configured();
    }
    let connector = ConnectProxyConnector::default()
        .chain(TcpConnector::default())
        .chain(SharedRustlsConnector(client_config));
    Agent::with_parts(config, connector, DefaultResolver::default())
}

fn warn_if_socks_proxy_configured() {
    let found = [
        "ALL_PROXY",
        "all_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ]
    .into_iter()
    .find_map(|key| {
        let val = env::var(key).ok()?;
        let lower = val.trim().to_ascii_lowercase();
        lower.starts_with("socks").then_some((key, lower))
    });
    let signature = found.as_ref().map(|(k, v)| format!("{k}={v}"));
    if let Ok(mut guard) = LAST_SOCKS_WARNED.lock() {
        if *guard == signature {
            return;
        }
        *guard = signature;
    }
    if let Some((key, _)) = found {
        log::warn!("proxy=unsupported_scheme var={key} hint=socks-proxy_disabled");
    }
}

/// `WEFT_CA_BUNDLE` 오류로 `rustls_client_config()`가 실패했을 때 검증을 끄지 않고 쓰는 OS 기본 설정.
/// 호출자가 `BackendResult`를 반환할 수 없는 레거시 경로(`http::agent`, `http::agent_no_proxy`)에서만 쓴다.
#[cfg(not(target_os = "android"))]
pub(crate) fn fallback_os_client_config() -> Arc<ClientConfig> {
    let provider = crypto_provider();
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("default TLS versions");
    let config = match rustls_platform_verifier::Verifier::new(provider) {
        Ok(verifier) => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth(),
        Err(_) => builder
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth(),
    };
    Arc::new(config)
}

#[cfg(target_os = "android")]
pub(crate) fn fallback_os_client_config() -> Arc<ClientConfig> {
    let mut store = RootCertStore::empty();
    store.add_parsable_certificates(load_android_system_certs());
    let config = ClientConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .expect("default TLS versions")
        .with_root_certificates(store)
        .with_no_client_auth();
    Arc::new(config)
}

/// 오류 메시지가 TLS 인증서 검증 실패(사내 프록시 CA 미등록·호스트 불일치·만료 등)에 해당하는지 판별한다.
/// 일반 연결 끊김이나 비-TLS 문맥("certificate"·"invalid dns name" 단독 단어 등) 오탐을 줄이기 위해 구체적인 검증 실패 토큰만 본다.
pub fn is_tls_certificate_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "invalid peer certificate",
        "unknownissuer",
        "unknown issuer",
        "notvalidforname",
        "notvalidyet",
        "invalidcertificate",
        "invalid certificate",
        "badcertificate",
        "unknownca",
        "certificateunknown",
        "certificateexpired",
        "certificatenotvalidyet",
        "unsupportedcertificate",
        "certificate verify failed",
        "certificate verification failed",
        "certificate has expired",
        "certificate expired",
        "certificate is not valid",
        "certificate revoked",
        "certificaterevoked",
        "certpathvalidator",
        "certpathbuilder",
        "trust anchor",
        "unknown ca",
        "unknown_ca",
        "bad_certificate",
        "certificate_unknown",
        "self-signed",
        "self signed",
        "badsignature",
        "bad signature",
        "sectrust",
        "trust evaluation",
        "no native root ca",
        "no valid root ca",
        "invalid ca bundle",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// `BackendError::Permanent` 중 TLS 인증서 검증 실패·잘못된 CA 번들 오류인지 판별한다.
/// 일반 401/403·오디오 거부(`rejected_by_model`)와 분리해 Fallback과 오류 분류를 정확히 유지한다.
pub fn is_tls_permanent_error(error: &BackendError) -> bool {
    matches!(error, BackendError::Permanent(msg) if is_tls_certificate_error(msg))
}

/// 원본 오류 문자열(`raw`)로 TLS 인증서 오류 여부를 판별하고, 표시용 문자열(`display`)에 진단 힌트를 덧붙인다.
/// 앞쪽 URL·래퍼가 길어 200자 절단 뒤에 `UnknownIssuer`가 밀려나는 경우에도 힌트가 누락되지 않게 한다.
pub fn annotate_transport_error_raw(raw: &str, display: &str) -> String {
    let lower_raw = raw.to_ascii_lowercase();
    let already_hinted = lower_raw.contains("weft_ca_bundle")
        || lower_raw.contains("ssl_cert_file")
        || lower_raw.contains("invalid ca bundle");
    if is_tls_certificate_error(raw) && !already_hinted {
        format!("{display} ({TLS_ERROR_HINT})")
    } else {
        display.to_owned()
    }
}

/// 단일 문자열을 검사해 인증서 검증 오류라면 원인·조치 힌트를 덧붙인다.
pub fn annotate_transport_error(message: &str) -> String {
    annotate_transport_error_raw(message, message)
}

/// 로그와 UI 오류 메시지에 넣기 전 URL·인증 정보·비밀 파라미터·헤더 값·로컬 파일 경로·제어 문자를 가리고 200자로 자른다.
pub fn sanitize_error_reason(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_control() {
                if c.is_whitespace() { ' ' } else { '\0' }
            } else {
                c
            }
        })
        .filter(|&c| c != '\0')
        .collect();
    let mut redact_next = false;
    let mut out = Vec::new();
    for raw_token in cleaned.split_whitespace() {
        let core_raw = raw_token
            .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '"' | '\'' | ',' | ';'));
        let lower = core_raw.to_ascii_lowercase();
        if redact_next {
            redact_next = false;
            if lower == "bearer" || lower == "basic" {
                out.push(core_raw.to_owned());
                redact_next = true;
            } else {
                out.push("[redacted]".to_owned());
            }
            continue;
        }
        if matches!(
            lower.as_str(),
            "bearer"
                | "basic"
                | "authorization:"
                | "proxy-authorization:"
                | "x-api-key:"
                | "x-goog-api-key:"
                | "x-auth-token:"
                | "x-access-token:"
                | "api-key:"
                | "cookie:"
                | "set-cookie:"
        ) {
            out.push(core_raw.to_owned());
            redact_next = true;
            continue;
        }
        let (replacement, mask_following) = redact_inline_token(raw_token);
        if mask_following {
            redact_next = true;
        }
        out.push(replacement.unwrap_or_else(|| raw_token.to_owned()));
    }
    out.join(" ").chars().take(MAX_REASON_CHARS).collect()
}

fn redact_inline_token(token: &str) -> (Option<String>, bool) {
    let core =
        token.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '"' | '\'' | ',' | ';'));
    let core_lower = core.to_ascii_lowercase();

    for header in [
        "authorization:",
        "proxy-authorization:",
        "x-api-key:",
        "x-goog-api-key:",
        "x-auth-token:",
        "x-access-token:",
        "api-key:",
        "cookie:",
        "set-cookie:",
        "bearer:",
        "basic:",
    ] {
        if let Some(after) = core_lower.strip_prefix(header)
            && !after.is_empty()
        {
            let scheme = after.trim_matches(|c: char| matches!(c, '(' | ')' | '"' | '\''));
            let mask_next = matches!(scheme, "bearer" | "basic");
            return (Some(format!("{header}[redacted]")), mask_next);
        }
    }
    if core_lower.contains("://")
        || core_lower.starts_with("file:")
        || core_lower.starts_with("data:")
    {
        return (Some("[url]".to_owned()), false);
    }
    if looks_like_userinfo_host(&core_lower) {
        return (Some("[redacted-host]".to_owned()), false);
    }
    if core.contains('?') || core.contains('&') {
        return (Some("[query]".to_owned()), false);
    }
    if let Some(after) = looks_like_secret_assignment(&core_lower) {
        let rhs = after.trim_matches(|c: char| matches!(c, '(' | ')' | '"' | '\''));
        let mask_next = matches!(rhs, "bearer" | "basic");
        return (Some("[redacted]".to_owned()), mask_next);
    }
    if core_lower.starts_with("path=")
        || looks_like_path_wrapped(&core_lower)
        || core_lower.starts_with('/')
        || core_lower.starts_with("./")
        || core_lower.starts_with("../")
        || core_lower.starts_with("~/")
        || is_windows_abs_path(core)
    {
        return (Some("[path]".to_owned()), false);
    }
    (None, false)
}

fn looks_like_userinfo_host(s: &str) -> bool {
    if let Some((before_at, after_at)) = s.split_once('@') {
        return before_at.contains(':') && !after_at.is_empty();
    }
    false
}

fn looks_like_secret_assignment(s: &str) -> Option<&str> {
    const SECRET_KEYS: &[&str] = &[
        "token",
        "token_id",
        "access_token",
        "id_token",
        "refresh_token",
        "api_key",
        "apikey",
        "x_api_key",
        "x_goog_api_key",
        "x_auth_token",
        "x_access_token",
        "password",
        "passwd",
        "secret",
        "client_secret",
        "key",
        "auth",
        "authorization",
        "proxy_authorization",
        "bearer",
        "signature",
        "sig",
        "session",
        "cookie",
        "set_cookie",
    ];
    let (lhs, rhs) = s.split_once('=')?;
    let lhs_key = lhs
        .rsplit(['/', '.', ':', '(', '\'', '"'])
        .next()
        .unwrap_or(lhs)
        .replace('-', "_");
    SECRET_KEYS.contains(&lhs_key.as_str()).then_some(rhs)
}

fn looks_like_path_wrapped(s: &str) -> bool {
    if let Some((_, inside)) = s.split_once(['(', '=']) {
        let trimmed = inside.trim_start_matches(['"', '\'']);
        return trimmed.starts_with('/')
            || trimmed.starts_with("./")
            || trimmed.starts_with("../")
            || trimmed.starts_with("~/")
            || is_windows_abs_path(trimmed);
    }
    false
}

fn is_windows_abs_path(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::{path::PathBuf, process::Command, sync::Arc};

    use rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    };

    use super::crypto_provider;

    pub(crate) struct TestCa {
        _dir: tempfile::TempDir,
        pub(crate) ca_cert_pem: PathBuf,
        pub(crate) server_cert_pem: PathBuf,
        pub(crate) server_key_pem: PathBuf,
    }

    impl TestCa {
        pub(crate) fn server_config(&self) -> Arc<ServerConfig> {
            let certs: Vec<CertificateDer<'static>> =
                CertificateDer::pem_file_iter(&self.server_cert_pem)
                    .unwrap()
                    .map(|r| r.unwrap())
                    .collect();
            let key = PrivateKeyDer::from_pem_file(&self.server_key_pem).unwrap();
            Arc::new(
                ServerConfig::builder_with_provider(crypto_provider())
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_no_client_auth()
                    .with_single_cert(certs, key)
                    .unwrap(),
            )
        }
    }

    /// PATH의 `openssl`로 테스트용 자체 서명 루트 CA와 localhost 서버 인증서를 만든다.
    pub(crate) fn make_test_ca() -> TestCa {
        let dir = tempfile::tempdir().unwrap();
        let ca_key = dir.path().join("ca.key");
        let ca_cert = dir.path().join("ca.pem");
        let srv_key = dir.path().join("srv.key");
        let srv_csr = dir.path().join("srv.csr");
        let srv_cert = dir.path().join("srv.pem");
        let ext = dir.path().join("srv.ext");

        let run = |args: &[&str]| {
            let status = Command::new("openssl")
                .args(args)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .expect("openssl must be installed for TLS tests");
            assert!(status.success(), "openssl failed: {args:?}");
        };

        run(&[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-keyout",
            ca_key.to_str().unwrap(),
            "-out",
            ca_cert.to_str().unwrap(),
            "-days",
            "2",
            "-subj",
            "/CN=Weft Test Corporate CA",
        ]);
        run(&[
            "req",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-keyout",
            srv_key.to_str().unwrap(),
            "-out",
            srv_csr.to_str().unwrap(),
            "-subj",
            "/CN=127.0.0.1",
        ]);
        std::fs::write(
            &ext,
            "basicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1,DNS:localhost\n",
        )
        .unwrap();
        run(&[
            "x509",
            "-req",
            "-in",
            srv_csr.to_str().unwrap(),
            "-CA",
            ca_cert.to_str().unwrap(),
            "-CAkey",
            ca_key.to_str().unwrap(),
            "-CAcreateserial",
            "-out",
            srv_cert.to_str().unwrap(),
            "-days",
            "2",
            "-extfile",
            ext.to_str().unwrap(),
        ]);

        TestCa {
            _dir: dir,
            ca_cert_pem: ca_cert,
            server_cert_pem: srv_cert,
            server_key_pem: srv_key,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        process::Command,
        thread,
        time::Duration,
    };

    use rustls::{ServerConnection, StreamOwned};

    use super::{test_support::*, *};

    fn spawn_https_once(ca: &TestCa, body: &'static str) -> String {
        let server_cfg = ca.server_config();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            if let Ok((tcp, _)) = listener.accept() {
                let conn = ServerConnection::new(server_cfg).unwrap();
                let mut stream = StreamOwned::new(conn, tcp);
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        format!("https://127.0.0.1:{}", addr.port())
    }

    #[test]
    fn env_bundle_resolution_deduplicates_and_trims() {
        let got = ca_bundle_paths_from(|k| match k {
            ENV_WEFT_CA_BUNDLE => Some(" /tmp/a.pem ".into()),
            ENV_SSL_CERT_FILE => Some("/tmp/b.pem".into()),
            _ => None,
        });
        assert_eq!(
            got,
            vec![
                (ENV_WEFT_CA_BUNDLE, PathBuf::from("/tmp/a.pem")),
                (ENV_SSL_CERT_FILE, PathBuf::from("/tmp/b.pem")),
            ]
        );

        let dup = ca_bundle_paths_from(|_| Some("/tmp/same.pem".into()));
        assert_eq!(dup.len(), 1);
        assert_eq!(dup[0].0, ENV_WEFT_CA_BUNDLE);

        let blank = ca_bundle_paths_from(|_| Some("   ".into()));
        assert!(blank.is_empty());
    }

    #[test]
    fn invalid_missing_empty_or_non_file_ca_bundles_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.pem");
        let err = load_pem_certs(ENV_WEFT_CA_BUNDLE, &missing).unwrap_err();
        assert!(matches!(err, BackendError::Permanent(_)));
        assert!(!err.to_string().contains(missing.to_str().unwrap()));

        let err_dir = load_pem_certs(ENV_SSL_CERT_FILE, dir.path()).unwrap_err();
        assert!(matches!(err_dir, BackendError::Permanent(_)));
        assert!(err_dir.to_string().contains("not a regular file"));

        let empty = dir.path().join("empty.pem");
        std::fs::write(&empty, "# no certs here\n").unwrap();
        assert!(matches!(
            load_pem_certs(ENV_SSL_CERT_FILE, &empty),
            Err(BackendError::Permanent(_))
        ));

        let corrupt = dir.path().join("corrupt.pem");
        std::fs::write(
            &corrupt,
            "-----BEGIN CERTIFICATE-----\nnot-valid-base64!!!\n-----END CERTIFICATE-----\n",
        )
        .unwrap();
        assert!(matches!(
            load_pem_certs(ENV_WEFT_CA_BUNDLE, &corrupt),
            Err(BackendError::Permanent(_))
        ));
    }

    #[test]
    fn ureq_shared_connector_rejects_untrusted_ca_and_accepts_explicit_bundle() {
        let ca = make_test_ca();
        let config = Config::builder()
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(5)))
            .build();

        // 1) 미신뢰 자체 서명 CA -> 반드시 실패해야 한다(검증 우회 없음).
        let url1 = spawn_https_once(&ca, "secret-ok");
        let untrusted = build_ureq_agent(
            config.clone(),
            rustls_client_config_with_bundles(&[]).unwrap(),
        );
        let err = untrusted.get(&url1).call().unwrap_err();
        assert!(
            is_tls_certificate_error(&err.to_string()),
            "expected TLS certificate error, got: {err}"
        );

        // 2) WEFT_CA_BUNDLE로 사설 CA PEM을 주입 -> 공용 커넥터로 성공해야 한다.
        let url2 = spawn_https_once(&ca, "corp-ok");
        let trusted = build_ureq_agent(
            config,
            rustls_client_config_with_bundles(&[(ENV_WEFT_CA_BUNDLE, ca.ca_cert_pem.clone())])
                .unwrap(),
        );
        let mut resp = trusted.get(&url2).call().unwrap();
        assert_eq!(resp.body_mut().read_to_string().unwrap(), "corp-ok");
    }

    #[test]
    fn rustls_websocket_config_rejects_untrusted_ca_and_accepts_bundle() {
        let ca = make_test_ca();
        let server_cfg = ca.server_config();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server_cfg_clone = server_cfg.clone();
        thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let Ok(tcp) = stream else { break };
                let cfg = server_cfg_clone.clone();
                thread::spawn(move || {
                    let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));
                    let conn = ServerConnection::new(cfg).unwrap();
                    let mut stream = StreamOwned::new(conn, tcp);
                    let mut buf = [0u8; 64];
                    if stream.read(&mut buf).is_ok() {
                        let _ = stream.write_all(b"pong");
                        let _ = stream.flush();
                    }
                });
            }
        });

        let server_name = rustls_pki_types::ServerName::try_from("127.0.0.1").unwrap();

        let untrusted = rustls_client_config_with_bundles(&[]).unwrap();
        let tcp1 = std::net::TcpStream::connect(addr).unwrap();
        tcp1.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let conn1 = rustls::ClientConnection::new(untrusted, server_name.clone()).unwrap();
        let mut s1 = StreamOwned::new(conn1, tcp1);
        let err = s1.write_all(b"ping").and_then(|_| s1.flush()).unwrap_err();
        drop(s1);
        assert!(
            is_tls_certificate_error(&err.to_string()),
            "expected TLS certificate error, got: {err}"
        );

        let trusted =
            rustls_client_config_with_bundles(&[(ENV_SSL_CERT_FILE, ca.ca_cert_pem.clone())])
                .unwrap();
        let tcp2 = std::net::TcpStream::connect(addr).unwrap();
        tcp2.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let conn2 = rustls::ClientConnection::new(trusted, server_name).unwrap();
        let mut s2 = StreamOwned::new(conn2, tcp2);
        s2.write_all(b"ping").unwrap();
        s2.flush().unwrap();
        let mut out = [0u8; 4];
        s2.read_exact(&mut out).unwrap();
        assert_eq!(&out, b"pong");
    }

    #[test]
    fn env_var_subprocess_loads_weft_ca_bundle_and_ssl_cert_file() {
        if let Ok(url) = env::var("WEFT_TEST_TLS_CHILD_URL") {
            let config = Config::builder()
                .timeout_connect(Some(Duration::from_secs(5)))
                .timeout_global(Some(Duration::from_secs(5)))
                .build();
            let agent = build_ureq_agent(config, rustls_client_config().unwrap());
            let mut resp = agent.get(&url).call().unwrap();
            assert_eq!(resp.body_mut().read_to_string().unwrap(), "env-ok");
            return;
        }
        let ca = make_test_ca();
        let exe = env::current_exe().unwrap();
        for env_key in [ENV_WEFT_CA_BUNDLE, ENV_SSL_CERT_FILE] {
            let url = spawn_https_once(&ca, "env-ok");
            let status = Command::new(&exe)
                .args([
                    "--exact",
                    "backend::tls::tests::env_var_subprocess_loads_weft_ca_bundle_and_ssl_cert_file",
                    "--nocapture",
                ])
                .env("WEFT_TEST_TLS_CHILD_URL", &url)
                .env(env_key, &ca.ca_cert_pem)
                .status()
                .unwrap();
            assert!(status.success(), "env E2E failed for {env_key}");
        }
    }

    #[test]
    fn tls_error_detection_annotation_and_sanitization() {
        assert!(is_tls_certificate_error(
            "tls: invalid peer certificate: UnknownIssuer"
        ));
        assert!(is_tls_certificate_error(
            "rustls: invalid certificate NotValidForName"
        ));
        assert!(is_tls_certificate_error(
            "invalid CA bundle WEFT_CA_BUNDLE: cannot open"
        ));
        // 일반 단어 "certificate" 단독 포함은 오탐하지 않는다.
        assert!(!is_tls_certificate_error("gift certificate service 503"));
        assert!(!is_tls_certificate_error("connection refused"));
        assert!(!is_tls_certificate_error("operation timed out"));

        // 원본이 200자를 넘어도 앞쪽 절단본에 힌트가 붙는다.
        let long_raw = format!(
            "{} invalid peer certificate: UnknownIssuer",
            "x".repeat(250)
        );
        let display: String = long_raw.chars().take(200).collect();
        let annotated = annotate_transport_error_raw(&long_raw, &display);
        assert!(annotated.contains("WEFT_CA_BUNDLE"));

        // 이미 SSL_CERT_FILE / invalid CA bundle 안내가 있으면 중복 부착하지 않는다.
        let already = "invalid CA bundle SSL_CERT_FILE: no CERTIFICATE entries found";
        assert_eq!(annotate_transport_error(already), already);

        // 민감 값 정제 검증: 200자 절단으로 인한 공허 통과를 막기 위해 그룹별로 200자 미만에서 단언한다.
        let cases: &[(&str, &[&str])] = &[
            (
                "failed\x1b[31m\nhttps://u:p@example.com/a?x=1 alice:bob@proxy:8080",
                &["\x1b", "\n", "u:p@example.com", "alice:bob"],
            ),
            (
                "Authorization:Basic123 Authorization:Bearer supersec Authorization:\"Bearer qsec\" Bearer:btok Basic:batok",
                &["Basic123", "supersec", "qsec", "btok", "batok"],
            ),
            (
                "Proxy-Authorization:Basic psec X-Api-Key: sk-1 X-Goog-Api-Key: gkey X-Auth-Token: atok X-Access-Token: actok Cookie: sid=99",
                &["psec", "sk-1", "gkey", "atok", "actok", "sid=99"],
            ),
            (
                "access_token=abc password=pw client_secret=cs authorization=eqa bearer=eqb authorization=Bearer eqtok",
                &["abc", "pw", "cs", "eqa", "eqb", "eqtok"],
            ),
            (
                "x-api-key=eqxk x-goog-api-key=eqgk x-auth-token=eqat x-access-token=eqac proxy-authorization=eqpa set-cookie=eqsc token_id=tid1",
                &["eqxk", "eqgk", "eqat", "eqac", "eqpa", "eqsc", "tid1"],
            ),
            (
                "(Bearer wrapped) signature=sig1 file:/tmp/f.pem data:text/plain,hi err='/var/x.pem' open(/tmp/ca.pem) path=/etc/ca.pem C:\\certs\\ca.pem",
                &[
                    "wrapped",
                    "sig1",
                    "/tmp/f.pem",
                    "text/plain",
                    "/var/x.pem",
                    "/tmp/ca.pem",
                    "/etc/ca.pem",
                    "C:\\certs\\ca.pem",
                ],
            ),
        ];
        for (input, leaks) in cases {
            let scrubbed = sanitize_error_reason(input);
            assert!(
                scrubbed.chars().count() < MAX_REASON_CHARS,
                "test case hit truncation limit: {scrubbed}"
            );
            for leak in *leaks {
                assert!(!scrubbed.contains(leak), "leaked {leak} in: {scrubbed}");
            }
        }
        // 200자 초과 원본에 TLS 키워드가 있어도 힌트 부착 결과가 is_tls_permanent_error=true여야 한다.
        let long_annotated = annotate_transport_error_raw(&long_raw, &display);
        assert!(is_tls_permanent_error(&BackendError::Permanent(
            long_annotated
        )));
        assert!(!is_tls_certificate_error("invalid dns name"));
        assert!(is_tls_certificate_error("BadCertificate"));
        assert!(is_tls_certificate_error("UnknownCA"));
    }
}
