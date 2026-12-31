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
use weft_core::settings::EgressPolicy;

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
    fn full_catalog_has_38_languages_and_valid_urls() {
        let dir = std::env::temp_dir().join(format!("weft-dl-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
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
}
