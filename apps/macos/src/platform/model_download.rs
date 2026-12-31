#![allow(dead_code)]
//! `TinyASR` 모델 팩 다운로더(DT-23): SHA-256 검증 + gzip 해제 + 원자적 교체 + `DeviceOnly` 차단 가드(DA-7).
//! URL과 SHA-256 정본은 `docs/13-model-selection.md` §7.1이다.

use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::Command,
    time::Duration,
};

use sha2::{Digest, Sha256};
use weft_core::settings::EgressPolicy;

use crate::transcribe::can_download_tinyasr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPackSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub gz_file: &'static str,
    pub final_file: &'static str,
}

/// `weft_core::backend::tinyasr::PACKS` 및 `docs/13-model-selection.md` §7.1 정본.
pub const TINYASR_CORE_PACKS: &[ModelPackSpec] = &[
    ModelPackSpec {
        id: "tinyasr-ko",
        label: "한국어 (ko.tzf, 36 MiB)",
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/ko.tzf.gz",
        sha256: "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0",
        gz_file: "ko.tzf.gz",
        final_file: "ko.tzf",
    },
    ModelPackSpec {
        id: "tinyasr-en",
        label: "영어 (en-ru-uk.tzf, 32 MiB)",
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/en-ru-uk.tzf.gz",
        sha256: "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
        gz_file: "en-ru-uk.tzf.gz",
        final_file: "en-ru-uk.tzf",
    },
    ModelPackSpec {
        id: "tinyasr-ja",
        label: "일본어 (ja.tzf, 37 MiB)",
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/ja.tzf.gz",
        sha256: "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7",
        gz_file: "ja.tzf.gz",
        final_file: "ja.tzf",
    },
    ModelPackSpec {
        id: "tinyasr-zh",
        label: "중국어 (zh.tzf, 36 MiB)",
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/zh.tzf.gz",
        sha256: "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59",
        gz_file: "zh.tzf.gz",
        final_file: "zh.tzf",
    },
    ModelPackSpec {
        id: "tinyasr-lid",
        label: "언어 감지 (tinylid.bin, 3.7 MiB)",
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/tinylid.bin.gz",
        sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
        gz_file: "tinylid.bin.gz",
        final_file: "tinylid.bin",
    },
    ModelPackSpec {
        id: "tinyasr-vad",
        label: "VAD (silero_vad.onnx, 1.8 MiB)",
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/silero_vad.onnx.gz",
        sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
        gz_file: "silero_vad.onnx.gz",
        final_file: "silero_vad.onnx",
    },
];

pub fn pack_installed(models_root: &Path, spec: &ModelPackSpec) -> bool {
    models_root.join(spec.id).join(spec.final_file).is_file()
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
    models_root: &Path,
    policy: EgressPolicy,
    allow_in_device_only: bool,
) -> Result<(), String> {
    if !can_download_tinyasr(policy, allow_in_device_only) {
        return Err("blocked by device-only egress policy".into());
    }
    let pack_dir = models_root.join(spec.id);
    fs::create_dir_all(&pack_dir).map_err(|e| format!("mkdir: {e}"))?;
    let gz_tmp = pack_dir.join(format!("{}.tmp", spec.gz_file));
    let out_tmp = pack_dir.join(format!("{}.tmp", spec.final_file));
    let final_path = pack_dir.join(spec.final_file);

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
    let mut out = fs::File::create(&gz_tmp).map_err(|e| format!("create tmp: {e}"))?;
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
        let _ = fs::remove_file(&gz_tmp);
        return Err("sha256 mismatch".into());
    }

    let extracted = Command::new("/usr/bin/gunzip")
        .args(["-c"])
        .arg(&gz_tmp)
        .output()
        .map_err(|e| format!("gunzip spawn: {e}"))?;
    let _ = fs::remove_file(&gz_tmp);
    if !extracted.status.success() {
        return Err("gunzip failed".into());
    }
    fs::write(&out_tmp, &extracted.stdout).map_err(|e| format!("write final tmp: {e}"))?;
    fs::rename(&out_tmp, &final_path).map_err(|e| format!("rename: {e}"))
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
            label: "test",
            url: "http://127.0.0.1:1/never-called",
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            gz_file: "empty.bin.gz",
            final_file: "empty.bin",
        };
        let err = download_pack_verified(&spec, &dir, EgressPolicy::DeviceOnly, false).unwrap_err();
        assert!(err.contains("blocked"));
        assert!(can_download_tinyasr(EgressPolicy::DeviceOnly, true));
        for pack in TINYASR_CORE_PACKS {
            assert!(
                pack.url
                    .contains("0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/"),
                "invalid commit hash in {}",
                pack.url
            );
        }

        let empty = dir.join("empty.bin");
        fs::write(&empty, b"").unwrap();
        assert!(verify_sha256_file(&empty, spec.sha256).unwrap());
        assert!(!verify_sha256_file(&empty, "deadbeef").unwrap());
        assert_eq!(TINYASR_CORE_PACKS.len(), 6);
        let _ = fs::remove_dir_all(&dir);
    }
}
