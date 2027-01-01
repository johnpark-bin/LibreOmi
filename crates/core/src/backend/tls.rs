//! OS 시스템 인증서 저장소와 선택적 추가 CA 번들(`WEFT_CA_BUNDLE`, `SSL_CERT_FILE`) 기반 공용 TLS 설정.
//!
//! 인증서 검증 비활성화(`disable_verification`, TrustAll 등)는 절대 제공하지 않는다.
//! - 비-Android(macOS, iOS, Linux, Windows): 기본은 `rustls-platform-verifier`로 OS 신뢰 저장소를 사용한다.
//! - Android: JNI 초기화 없이도 동작하도록 시스템 CA 디렉터리(`/apex/com.android.conscrypt/cacerts`,
//!   `/system/etc/security/cacerts`)와 플랫폼이 주입한 추가 DER 인증서(`set_platform_extra_ca_ders`)를 읽는다.
//! - `WEFT_CA_BUNDLE` 또는 `SSL_CERT_FILE`이 지정되면 PEM 인증서를 엄격히 파싱해 OS 신뢰 저장소와 병합한다.
//!   파일이 없거나 손상됐거나 비어 있으면 조용히 검증을 끄지 않고 오류(`BackendError::Permanent`)를 돌려준다.

use std::{
    collections::HashSet,
    env,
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
    ClientConfig,
    crypto::{CryptoProvider, aws_lc_rs},
};
use rustls_pki_types::{CertificateDer, pem::PemObject};
use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};

use super::{BackendError, BackendResult};

/// Weft 전용 추가 CA 번들(PEM) 환경변수. OS 신뢰 저장소와 함께 신뢰한다.
pub const ENV_WEFT_CA_BUNDLE: &str = "WEFT_CA_BUNDLE";
/// OpenSSL 호환 CA 번들(PEM) 환경변수. 지정 시 OS 신뢰 저장소와 함께 신뢰한다.
pub const ENV_SSL_CERT_FILE: &str = "SSL_CERT_FILE";

/// TLS 인증서 오류 안내에 붙이는 진단 문구.
pub const TLS_ERROR_HINT: &str = "TLS certificate verification failed; check OS trusted roots, proxy CA, or WEFT_CA_BUNDLE/SSL_CERT_FILE";

/// 안드로이드 등에서 플랫폼이 `KeyStore("AndroidCAStore")` 등으로 읽어 전달한 추가 CA DER 목록.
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

static UREQ_CACHE: Mutex<Option<(CacheKey, TlsConfig)>> = Mutex::new(None);
static RUSTLS_CACHE: Mutex<Option<(CacheKey, Arc<ClientConfig>)>> = Mutex::new(None);

/// 플랫폼 계층(예: Android `AndroidCAStore`)에서 읽은 추가 루트 CA DER 목록을 등록한다.
/// 빈 목록을 넘기면 기존 추가 목록을 비운다.
pub fn set_platform_extra_ca_ders(certs: Vec<Vec<u8>>) {
    let parsed: Vec<CertificateDer<'static>> = certs
        .into_iter()
        .filter(|b| !b.is_empty())
        .map(CertificateDer::from)
        .collect();
    if let Ok(mut guard) = PLATFORM_EXTRA_CAS.write() {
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

/// PEM 파일에서 모든 `CERTIFICATE` 블록을 엄격히 읽는다.
/// 파일이 없거나, 손상된 블록이 있거나, 인증서가 0건이면 실패한다(경로 원문은 메시지에 넣지 않는다).
pub fn load_pem_certs(label: &str, path: &Path) -> BackendResult<Vec<CertificateDer<'static>>> {
    let iter = CertificateDer::pem_file_iter(path).map_err(|e| {
        BackendError::Permanent(format!(
            "invalid CA bundle {label}: cannot open ({})",
            short_reason(&e.to_string())
        ))
    })?;
    let mut certs = Vec::new();
    for item in iter {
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

fn short_reason(text: &str) -> String {
    text.chars().take(120).collect()
}

/// OS 시스템 신뢰 저장소의 루트 인증서를 읽는다(`SSL_CERT_FILE` 지정 여부와 무관하게 가능한 한 유지).
#[cfg(not(target_os = "android"))]
fn load_os_root_certs() -> Vec<CertificateDer<'static>> {
    #[cfg(target_os = "macos")]
    {
        load_macos_keychain_certs()
    }
    #[cfg(not(target_os = "macos"))]
    {
        load_generic_os_certs()
    }
}

#[cfg(target_os = "macos")]
fn load_macos_keychain_certs() -> Vec<CertificateDer<'static>> {
    use std::collections::HashMap;

    use security_framework::trust_settings::{Domain, TrustSettings, TrustSettingsForCertificate};

    // 사용자 -> 관리자 -> 시스템 순으로 신뢰 설정을 합치고, 명시 거부된 인증서는 제외한다.
    let mut trust_by_der: HashMap<Vec<u8>, TrustSettingsForCertificate> = HashMap::new();
    for domain in [Domain::User, Domain::Admin, Domain::System] {
        let ts = TrustSettings::new(domain);
        let Ok(iter) = ts.iter() else {
            continue;
        };
        for cert in iter {
            let der = cert.to_der();
            let Ok(setting) = ts.tls_trust_settings_for_certificate(&cert) else {
                continue;
            };
            let effective = setting.unwrap_or(TrustSettingsForCertificate::TrustRoot);
            trust_by_der.entry(der).or_insert(effective);
        }
    }
    let mut certs = Vec::new();
    for (der, setting) in trust_by_der {
        if matches!(
            setting,
            TrustSettingsForCertificate::TrustRoot | TrustSettingsForCertificate::TrustAsRoot
        ) {
            certs.push(CertificateDer::from(der));
        }
    }
    certs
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

#[cfg(not(any(target_os = "macos", target_os = "android")))]
fn load_generic_os_certs() -> Vec<CertificateDer<'static>> {
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut certs = rustls_native_certs::load_native_certs().certs;
    // Linux에서 SSL_CERT_FILE이 사내 루트 1개만 가리키면 rustls-native-certs가 기본 번들을 건너뛰므로
    // 표준 시스템 CA 번들도 함께 읽어 병합한다.
    #[cfg(target_os = "linux")]
    {
        const SYSTEM_BUNDLES: &[&str] = &[
            "/etc/ssl/certs/ca-certificates.crt",
            "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
            "/etc/pki/tls/certs/ca-bundle.crt",
            "/etc/ssl/ca-bundle.pem",
            "/etc/ssl/cert.pem",
        ];
        for path in SYSTEM_BUNDLES {
            if let Ok(iter) = CertificateDer::pem_file_iter(path) {
                for cert in iter.flatten() {
                    certs.push(cert);
                }
            }
        }
    }
    dedup_certs(certs)
}

/// 현재 환경변수(`WEFT_CA_BUNDLE`, `SSL_CERT_FILE`)를 반영한 `ureq::tls::TlsConfig`를 반환한다.
pub fn ureq_tls_config() -> BackendResult<TlsConfig> {
    let bundles = ca_bundle_paths();
    let key = cache_key(&bundles);
    if let Ok(guard) = UREQ_CACHE.lock()
        && let Some((cached_key, cached_cfg)) = guard.as_ref()
        && *cached_key == key
    {
        return Ok(cached_cfg.clone());
    }
    let cfg = ureq_tls_config_with_bundles(&bundles)?;
    if let Ok(mut guard) = UREQ_CACHE.lock() {
        *guard = Some((key, cfg.clone()));
    }
    Ok(cfg)
}

/// 명시된 추가 CA 번들 경로 목록을 OS 신뢰 저장소와 병합한 `ureq::tls::TlsConfig`를 만든다.
pub fn ureq_tls_config_with_bundles(bundles: &[(&str, PathBuf)]) -> BackendResult<TlsConfig> {
    let provider = crypto_provider();
    let extra = load_extra_certs(bundles)?;

    #[cfg(not(target_os = "android"))]
    {
        if extra.is_empty() {
            return Ok(TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .root_certs(RootCerts::PlatformVerifier)
                .unversioned_rustls_crypto_provider(provider)
                .build());
        }
        let mut merged = load_os_root_certs();
        merged.extend(extra);
        let merged = dedup_certs(merged);
        let ureq_certs: Vec<Certificate<'static>> = merged
            .into_iter()
            .map(|c| Certificate::from_der(c.as_ref()).to_owned())
            .collect();
        Ok(TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::Specific(Arc::new(ureq_certs)))
            .unversioned_rustls_crypto_provider(provider)
            .build())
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
        let ureq_certs: Vec<Certificate<'static>> = merged
            .into_iter()
            .map(|c| Certificate::from_der(c.as_ref()).to_owned())
            .collect();
        Ok(TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::Specific(Arc::new(ureq_certs)))
            .unversioned_rustls_crypto_provider(provider)
            .build())
    }
}

/// `WEFT_CA_BUNDLE` 등 오류로 `ureq_tls_config()`가 실패했을 때 검증을 끄지 않고 사용하는 OS 기본 검증 설정.
/// 호출자가 `BackendResult`를 반환할 수 없는 레거시 경로에서만 제한적으로 쓴다.
#[cfg(not(target_os = "android"))]
pub(crate) fn fallback_os_tls_config() -> TlsConfig {
    TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(crypto_provider())
        .build()
}

#[cfg(target_os = "android")]
pub(crate) fn fallback_os_tls_config() -> TlsConfig {
    let certs: Vec<Certificate<'static>> = load_android_system_certs()
        .into_iter()
        .map(|c| Certificate::from_der(c.as_ref()).to_owned())
        .collect();
    // 빈 RootCerts::Specific도 검증을 끄지 않고 fail-closed 된다.
    TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::Specific(Arc::new(certs)))
        .unversioned_rustls_crypto_provider(crypto_provider())
        .build()
}

/// 현재 환경변수(`WEFT_CA_BUNDLE`, `SSL_CERT_FILE`)를 반영한 `rustls::ClientConfig`(WebSocket용)를 반환한다.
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

/// 오류 메시지가 TLS 인증서 검증 실패(사내 프록시 CA 미등록 등)에 해당하는지 판별한다.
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
        "certificate",
        "self-signed",
        "self signed",
        "badsignature",
        "bad signature",
        "invalid dns name",
        "sectrust",
        "no native root ca",
        "no valid root ca",
        "invalid ca bundle",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// 인증서 검증 오류라면 원인·조치 힌트를 덧붙인다.
pub fn annotate_transport_error(message: &str) -> String {
    if is_tls_certificate_error(message) && !message.contains("WEFT_CA_BUNDLE") {
        format!("{message} ({TLS_ERROR_HINT})")
    } else {
        message.to_owned()
    }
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
        thread,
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
    fn invalid_missing_or_empty_ca_bundles_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.pem");
        let err = load_pem_certs(ENV_WEFT_CA_BUNDLE, &missing).unwrap_err();
        assert!(matches!(err, BackendError::Permanent(_)));
        assert!(!err.to_string().contains(missing.to_str().unwrap()));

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
    fn ureq_rejects_untrusted_ca_and_accepts_explicit_bundle() {
        let ca = make_test_ca();

        // 1) 미신뢰 자체 서명 CA -> 반드시 실패해야 한다(검증 우회 없음).
        let url1 = spawn_https_once(&ca, "secret-ok");
        let untrusted_agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(ureq_tls_config_with_bundles(&[]).unwrap())
            .build()
            .into();
        let err = untrusted_agent.get(&url1).call().unwrap_err();
        assert!(
            is_tls_certificate_error(&err.to_string()),
            "expected TLS certificate error, got: {err}"
        );

        // 2) WEFT_CA_BUNDLE로 사설 CA PEM을 주입 -> 성공해야 한다.
        let url2 = spawn_https_once(&ca, "corp-ok");
        let trusted_agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(
                ureq_tls_config_with_bundles(&[(ENV_WEFT_CA_BUNDLE, ca.ca_cert_pem.clone())])
                    .unwrap(),
            )
            .build()
            .into();
        let mut resp = trusted_agent.get(&url2).call().unwrap();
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
                    let _ = tcp.set_read_timeout(Some(std::time::Duration::from_secs(5)));
                    let _ = tcp.set_write_timeout(Some(std::time::Duration::from_secs(5)));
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

        // 1) 미신뢰 CA 거부
        let untrusted = rustls_client_config_with_bundles(&[]).unwrap();
        let tcp1 = std::net::TcpStream::connect(addr).unwrap();
        tcp1.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let conn1 = rustls::ClientConnection::new(untrusted, server_name.clone()).unwrap();
        let mut s1 = StreamOwned::new(conn1, tcp1);
        let err = s1.write_all(b"ping").and_then(|_| s1.flush()).unwrap_err();
        drop(s1);
        assert!(
            is_tls_certificate_error(&err.to_string()),
            "expected TLS certificate error, got: {err}"
        );

        // 2) 사설 CA 주입 시 성공
        let trusted =
            rustls_client_config_with_bundles(&[(ENV_SSL_CERT_FILE, ca.ca_cert_pem.clone())])
                .unwrap();
        let tcp2 = std::net::TcpStream::connect(addr).unwrap();
        tcp2.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let conn2 = rustls::ClientConnection::new(trusted, server_name).unwrap();
        let mut s2 = StreamOwned::new(conn2, tcp2);
        s2.write_all(b"ping").unwrap();
        s2.flush().unwrap();
        let mut out = [0u8; 4];
        s2.read_exact(&mut out).unwrap();
        assert_eq!(&out, b"pong");
    }

    #[test]
    fn tls_error_detection_avoids_false_positives() {
        assert!(is_tls_certificate_error(
            "tls: invalid peer certificate: UnknownIssuer"
        ));
        assert!(is_tls_certificate_error(
            "rustls: invalid certificate NotValidForName"
        ));
        assert!(is_tls_certificate_error(
            "invalid CA bundle WEFT_CA_BUNDLE: cannot open"
        ));
        assert!(!is_tls_certificate_error("connection refused"));
        assert!(!is_tls_certificate_error("operation timed out"));
        assert!(!is_tls_certificate_error("uncertain response"));

        let annotated = annotate_transport_error("invalid peer certificate: UnknownIssuer");
        assert!(annotated.contains("WEFT_CA_BUNDLE"));
        assert_eq!(annotate_transport_error("timed out"), "timed out");
    }
}
