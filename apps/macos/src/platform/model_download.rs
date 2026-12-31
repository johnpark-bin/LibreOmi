#![allow(dead_code)]
//! `TinyASR` 모델 팩 다운로더(DT-23): SHA-256 검증 + 원자적 교체 + `DeviceOnly` 차단 가드(DA-7).

use std::{
    fs,
    io::{Read, Write},
    path::Path,
    time::Duration,
};

use sha2::{Digest, Sha256};
use weft_core::settings::EgressPolicy;

use crate::transcribe::can_download_tinyasr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPackSpec {
    pub id: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub file_name: &'static str,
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

/// `DeviceOnly` 모드에서는 별도 일시 허용 없이 네트워크 요청 0회로 즉시 차단한다.
pub fn download_pack_verified(
    spec: &ModelPackSpec,
    dest_dir: &Path,
    policy: EgressPolicy,
    allow_in_device_only: bool,
) -> Result<(), String> {
    if !can_download_tinyasr(policy, allow_in_device_only) {
        return Err("blocked by device-only egress policy".into());
    }
    fs::create_dir_all(dest_dir).map_err(|e| format!("mkdir: {e}"))?;
    let tmp_path = dest_dir.join(format!("{}.tmp", spec.file_name));
    let final_path = dest_dir.join(spec.file_name);

    let agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .new_agent();
    let response = agent
        .get(spec.url)
        .call()
        .map_err(|e| format!("download failed: {e}"))?;
    let mut reader = response.into_body().into_reader();
    let mut out = fs::File::create(&tmp_path).map_err(|e| format!("create tmp: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("stream: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|e| format!("write: {e}"))?;
    }
    out.flush().map_err(|e| format!("flush: {e}"))?;
    drop(out);

    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !digest.eq_ignore_ascii_case(spec.sha256.trim()) {
        let _ = fs::remove_file(&tmp_path);
        return Err("sha256 mismatch".into());
    }
    fs::rename(&tmp_path, &final_path).map_err(|e| format!("rename: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_download_in_device_only_and_verifies_sha256() {
        let dir = std::env::temp_dir().join(format!("weft-dl-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let spec = ModelPackSpec {
            id: "test",
            url: "http://127.0.0.1:1/never-called",
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            file_name: "empty.bin",
        };
        let err = download_pack_verified(&spec, &dir, EgressPolicy::DeviceOnly, false).unwrap_err();
        assert!(err.contains("blocked"));

        let empty = dir.join("empty.bin");
        fs::write(&empty, b"").unwrap();
        assert!(verify_sha256_file(&empty, spec.sha256).unwrap());
        assert!(!verify_sha256_file(&empty, "deadbeef").unwrap());
        let _ = fs::remove_dir_all(&dir);
    }
}
