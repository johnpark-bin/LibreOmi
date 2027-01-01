#![allow(dead_code)]
//! `TinyASR` 모델 팩 다운로더(DT-23): SHA-256 검증 + gzip 해제 + 원자적 교체.
//! URL과 SHA-256 정본은 Android `ModelCatalog.kt` 및 `docs/13-model-selection.md` §7.1이다.

use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::Command,
    time::Duration,
};

use sha2::{Digest, Sha256};
use weft_core::{
    backend::{http, tls},
    settings::EgressPolicy,
};

use crate::{i18n::Lang, transcribe::can_download_tinyasr};

pub use super::tinyasr_catalog::{TINYASR_HELPER_PACKS, TINYASR_LANGUAGE_PACKS};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPackSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub label_en: &'static str,
    pub description: &'static str,
    pub description_en: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub gz_file: &'static str,
    pub final_file: &'static str,
    pub search_keywords: &'static str,
    pub key: &'static str,
    pub is_primary: bool,
}

impl ModelPackSpec {
    pub fn localized_label(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ko => self.label,
            Lang::En => self.label_en,
        }
    }

    pub fn localized_description(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ko => self.description,
            Lang::En => self.description_en,
        }
    }

    pub fn matches_query(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        self.id.to_lowercase().contains(&q)
            || self.label.to_lowercase().contains(&q)
            || self.label_en.to_lowercase().contains(&q)
            || self.key.to_lowercase().contains(&q)
            || self.search_keywords.to_lowercase().contains(&q)
    }
}

pub fn pack_installed(models_root: &Path, spec: &ModelPackSpec) -> bool {
    models_root.join(spec.id).join(spec.final_file).is_file()
        || models_root.join("tinyasr").join(spec.final_file).is_file()
}

pub fn verify_sha256_file(path: &Path, expected_hex: &str) -> Result<bool, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("open file: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("read file: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let got: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(got.eq_ignore_ascii_case(expected_hex.trim()))
}

/// 자동 다운로드 시 `DeviceOnly` 모드에서 차단하고, 사용자 명시 요청(`allow_in_device_only = true`)만 허용한다.
pub fn download_pack_verified(
    spec: &ModelPackSpec,
    models_root: &Path,
    policy: EgressPolicy,
    allow_in_device_only: bool,
) -> Result<(), String> {
    if !can_download_tinyasr(policy, allow_in_device_only) {
        return Err("blocked by device-only egress policy".into());
    }
    let agent = http::try_agent(Duration::from_secs(300)).map_err(|e| {
        let raw = e.to_string();
        tls::annotate_transport_error_raw(&raw, &tls::sanitize_error_reason(&raw))
    })?;
    download_pack_with_agent(spec, models_root, &agent)
}

pub(crate) fn download_pack_with_agent(
    spec: &ModelPackSpec,
    models_root: &Path,
    agent: &ureq::Agent,
) -> Result<(), String> {
    let response = agent.get(spec.url).call().map_err(|e| {
        let raw = e.to_string();
        format!(
            "download failed: {}",
            tls::annotate_transport_error_raw(&raw, &tls::sanitize_error_reason(&raw))
        )
    })?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("server rejected download ({status})"));
    }

    let pack_dir = models_root.join(spec.id);
    fs::create_dir_all(&pack_dir).map_err(|e| format!("mkdir: {e}"))?;
    let gz_tmp = pack_dir.join(format!("{}.tmp", spec.gz_file));
    let out_tmp = pack_dir.join(format!("{}.tmp", spec.final_file));
    let final_path = pack_dir.join(spec.final_file);

    let mut reader = response.into_body().into_reader();
    let mut out = fs::File::create(&gz_tmp).map_err(|e| format!("create tmp: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut received: u64 = 0;
    const MAX_PACK_GZ_BYTES: u64 = 512 * 1024 * 1024;
    loop {
        let n = reader.read(&mut buf).map_err(|e| {
            let _ = fs::remove_file(&gz_tmp);
            let raw = e.to_string();
            format!(
                "stream: {}",
                tls::annotate_transport_error_raw(&raw, &tls::sanitize_error_reason(&raw))
            )
        })?;
        if n == 0 {
            break;
        }
        received = received.saturating_add(n as u64);
        if received > MAX_PACK_GZ_BYTES {
            drop(out);
            let _ = fs::remove_file(&gz_tmp);
            return Err("download exceeded size limit".into());
        }
        hasher.update(&buf[..n]);
        if let Err(e) = out.write_all(&buf[..n]) {
            drop(out);
            let _ = fs::remove_file(&gz_tmp);
            return Err(format!("write: {e}"));
        }
    }
    if let Err(e) = out.flush() {
        drop(out);
        let _ = fs::remove_file(&gz_tmp);
        return Err(format!("flush: {e}"));
    }
    drop(out);

    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !digest.eq_ignore_ascii_case(spec.sha256.trim()) {
        let _ = fs::remove_file(&gz_tmp);
        return Err("sha256 mismatch".into());
    }

    let extracted = Command::new("/usr/bin/gunzip")
        .args(["-c"])
        .arg(&gz_tmp)
        .output()
        .map_err(|e| {
            let _ = fs::remove_file(&gz_tmp);
            format!("gunzip spawn: {e}")
        })?;
    let _ = fs::remove_file(&gz_tmp);
    if !extracted.status.success() {
        return Err("gunzip failed".into());
    }
    fs::write(&out_tmp, &extracted.stdout).map_err(|e| format!("write final tmp: {e}"))?;
    fs::rename(&out_tmp, &final_path).map_err(|e| format!("rename: {e}"))
}

#[cfg(test)]
pub(crate) mod tls_test_support {
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        path::PathBuf,
        process::{Command, Stdio},
        sync::{
            Arc,
            atomic::{AtomicU64, Ordering},
        },
        thread,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    use rustls::{ServerConfig, ServerConnection, StreamOwned, crypto::aws_lc_rs};
    use rustls_pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};

    static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    pub(crate) fn unique_temp_dir(prefix: &str) -> PathBuf {
        let seq = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("{prefix}-{}-{nonce}-{seq}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) struct TestCa {
        dir: PathBuf,
        pub(crate) ca_cert_pem: PathBuf,
        server_cert_pem: PathBuf,
        server_key_pem: PathBuf,
    }

    impl Drop for TestCa {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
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
                ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_no_client_auth()
                    .with_single_cert(certs, key)
                    .unwrap(),
            )
        }
    }

    /// PATH의 `openssl`로 테스트용 자체 서명 루트 CA와 `127.0.0.1` 서버 인증서를 만든다.
    pub(crate) fn make_test_ca() -> TestCa {
        let dir = unique_temp_dir("weft-macos-tls-ca");
        let ca_key = dir.join("ca.key");
        let ca_cert = dir.join("ca.pem");
        let srv_key = dir.join("srv.key");
        let srv_csr = dir.join("srv.csr");
        let srv_cert = dir.join("srv.pem");
        let ext = dir.join("srv.ext");

        let run = |args: &[&str]| {
            let status = Command::new("openssl")
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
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
            "/CN=Weft macOS Test Corporate CA",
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
        fs::write(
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
            dir,
            ca_cert_pem: ca_cert,
            server_cert_pem: srv_cert,
            server_key_pem: srv_key,
        }
    }

    /// 1회 HTTPS 요청(Range 206 포함)에 응답하는 로컬 테스트 서버를 연다.
    pub(crate) fn spawn_https_once(
        ca: &TestCa,
        status_override: Option<u16>,
        data: Vec<u8>,
    ) -> String {
        let server_cfg = ca.server_config();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            if let Ok((tcp, _)) = listener.accept() {
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));
                let Ok(conn) = ServerConnection::new(server_cfg) else {
                    return;
                };
                let mut stream = StreamOwned::new(conn, tcp);
                let mut from = 0usize;
                let mut reader = BufReader::new(&mut stream);
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {
                            if line == "\r\n" || line == "\n" {
                                break;
                            }
                            if let Some(start) = line
                                .trim_end()
                                .to_ascii_lowercase()
                                .strip_prefix("range: bytes=")
                                .and_then(|v| v.trim_end_matches('-').parse::<usize>().ok())
                            {
                                from = start.min(data.len());
                            }
                        }
                    }
                }
                let (status_line, extra_hdr, body) = match status_override {
                    Some(code) => (format!("{code} Error"), String::new(), &data[..]),
                    None if from > 0 => (
                        "206 Partial Content".to_owned(),
                        format!(
                            "Content-Range: bytes {from}-{}/{}\r\n",
                            data.len().saturating_sub(1),
                            data.len()
                        ),
                        &data[from..],
                    ),
                    None => ("200 OK".to_owned(), String::new(), &data[..]),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\n{extra_hdr}Connection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(body);
                let _ = stream.flush();
            }
        });
        format!("https://127.0.0.1:{}/pack.bin", addr.port())
    }

    pub(crate) fn agent_with_client_config(
        client_config: std::sync::Arc<rustls::ClientConfig>,
    ) -> ureq::Agent {
        let config = ureq::config::Config::builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(10)))
            .user_agent("Weft")
            .build();
        weft_core::backend::tls::build_ureq_agent(config, client_config)
    }
}

#[cfg(test)]
mod tests {
    use super::{tls_test_support::*, *};

    #[test]
    fn full_catalog_has_38_languages_and_valid_urls() {
        let dir = unique_temp_dir("weft-dl");
        let spec = ModelPackSpec {
            id: "test",
            label: "test",
            label_en: "test",
            description: "test",
            description_en: "test",
            url: "http://127.0.0.1:1/never-called",
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            gz_file: "empty.bin.gz",
            final_file: "empty.bin",
            search_keywords: "test",
            key: "test",
            is_primary: false,
        };
        let err = download_pack_verified(&spec, &dir, EgressPolicy::DeviceOnly, false).unwrap_err();
        assert!(err.contains("blocked"));
        assert!(can_download_tinyasr(EgressPolicy::DeviceOnly, true));

        assert_eq!(TINYASR_HELPER_PACKS.len(), 2);
        assert_eq!(TINYASR_LANGUAGE_PACKS.len(), 38);
        for pack in TINYASR_HELPER_PACKS.iter().chain(TINYASR_LANGUAGE_PACKS) {
            assert!(
                pack.url
                    .contains("0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/"),
                "invalid commit hash in {}",
                pack.url
            );
            assert_eq!(pack.sha256.len(), 64);
            assert!(!pack.label.trim().is_empty());
            assert!(!pack.label_en.trim().is_empty());
            assert!(!pack.description.trim().is_empty());
            assert!(!pack.description_en.trim().is_empty());
            let has_hangul = |s: &str| {
                s.chars().any(|c| {
                    ('\u{ac00}'..='\u{d7a3}').contains(&c) || ('\u{3130}'..='\u{318f}').contains(&c)
                })
            };
            assert!(
                !has_hangul(pack.label_en),
                "hangul in label_en for {}: {}",
                pack.id,
                pack.label_en
            );
            assert!(
                !has_hangul(pack.description_en),
                "hangul in description_en for {}: {}",
                pack.id,
                pack.description_en
            );
        }

        let ko = TINYASR_LANGUAGE_PACKS
            .iter()
            .find(|p| p.key == "ko")
            .unwrap();
        assert!(ko.matches_query("한국어"));
        assert!(ko.matches_query("ko"));
        assert!(!ko.matches_query("arabic"));

        let empty = dir.join("empty.bin");
        fs::write(&empty, b"").unwrap();
        assert!(verify_sha256_file(&empty, spec.sha256).unwrap());
        assert!(!verify_sha256_file(&empty, "deadbeef").unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn https_download_rejects_untrusted_ca_accepts_bundle_and_checks_status() {
        let dir = unique_temp_dir("weft-dl-tls");
        let ca = make_test_ca();
        let raw = b"tinyasr-pack-payload-ok";
        let gz = Command::new("/usr/bin/gzip")
            .args(["-c", "-n"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                child.stdin.take().unwrap().write_all(raw)?;
                child.wait_with_output()
            })
            .unwrap();
        assert!(gz.status.success());
        let gz_bytes = gz.stdout;
        let sha: String = Sha256::digest(&gz_bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();

        // 1) 미신뢰 자체 서명 CA는 반드시 거부하고 TLS 진단 안내를 노출한다.
        let url_untrusted = spawn_https_once(&ca, None, gz_bytes.clone());
        let spec_untrusted = ModelPackSpec {
            id: "tls-untrusted",
            label: "test",
            label_en: "test",
            description: "test",
            description_en: "test",
            url: Box::leak(url_untrusted.into_boxed_str()),
            sha256: Box::leak(sha.clone().into_boxed_str()),
            gz_file: "pack.bin.gz",
            final_file: "pack.bin",
            search_keywords: "test",
            key: "test",
            is_primary: false,
        };
        let untrusted =
            agent_with_client_config(tls::rustls_client_config_with_bundles(&[]).unwrap());
        let err = download_pack_with_agent(&spec_untrusted, &dir, &untrusted).unwrap_err();
        assert!(
            tls::is_tls_certificate_error(&err) && err.contains("WEFT_CA_BUNDLE"),
            "expected annotated TLS certificate error, got: {err}"
        );
        assert!(!dir.join("tls-untrusted/pack.bin").exists());

        // 2) 사설 CA 번들 주입 시 다운로드·SHA-256 검증·압축 해제가 성공한다.
        let url_trusted = spawn_https_once(&ca, None, gz_bytes);
        let spec_trusted = ModelPackSpec {
            id: "tls-trusted",
            url: Box::leak(url_trusted.into_boxed_str()),
            ..spec_untrusted.clone()
        };
        let trusted = agent_with_client_config(
            tls::rustls_client_config_with_bundles(&[(
                tls::ENV_WEFT_CA_BUNDLE,
                ca.ca_cert_pem.clone(),
            )])
            .unwrap(),
        );
        download_pack_with_agent(&spec_trusted, &dir, &trusted).unwrap();
        assert_eq!(fs::read(dir.join("tls-trusted/pack.bin")).unwrap(), raw);

        // 3) http_status_as_error(false)에서도 비-2xx 응답을 명시적으로 거부한다.
        let url_404 = spawn_https_once(&ca, Some(404), b"not found".to_vec());
        let spec_404 = ModelPackSpec {
            id: "tls-404",
            url: Box::leak(url_404.into_boxed_str()),
            ..spec_untrusted
        };
        let err_404 = download_pack_with_agent(&spec_404, &dir, &trusted).unwrap_err();
        assert!(
            err_404.contains("404"),
            "expected HTTP 404 error, got: {err_404}"
        );
        assert!(!dir.join("tls-404/pack.bin").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
