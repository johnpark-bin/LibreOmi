#![allow(dead_code)]
//! macOS 실행 환경 정보, 화면 공유 숨김(`NSWindow.sharingType`), 네이티브 파일 다이얼로그, 로컬 알림.

use std::{path::PathBuf, process::Command};

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSWindowSharingType};

use crate::i18n::{self, Lang};

pub fn macos_version() -> String {
    Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

pub fn cpu_arch() -> &'static str {
    std::env::consts::ARCH
}

/// 화면 공유에서 모든 Weft 창을 숨기거나 다시 보이게 한다(`NSWindow.sharingType`, DT-32).
pub fn set_screen_share_hidden(hidden: bool) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    let windows = app.windows();
    let sharing = if hidden {
        NSWindowSharingType::None
    } else {
        NSWindowSharingType::ReadOnly
    };
    for i in 0..windows.count() {
        let win = windows.objectAtIndex(i);
        win.setSharingType(sharing);
    }
    true
}

fn run_osascript(script: &str) -> Option<String> {
    let out = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// 네이티브 macOS 오디오/영상 파일 선택 창(`Cmd+O`).
pub fn choose_audio_file(lang: Lang) -> Option<PathBuf> {
    let prompt = i18n::tr(
        lang,
        "가져올 오디오/영상 파일을 선택하세요",
        "Select an audio or video file to import",
    );
    let script = format!(
        r#"POSIX path of (choose file with prompt "{prompt}" of type {{"wav","m4a","mp3","mp4","mov","aac","flac","caf"}})"#
    );
    run_osascript(&script).map(PathBuf::from)
}

/// 네이티브 macOS 폴더 선택 창(Obsidian Markdown Vault 등).
pub fn choose_folder(prompt: &str) -> Option<PathBuf> {
    let escaped = prompt.replace('"', "\\\"");
    let script = format!(r#"POSIX path of (choose folder with prompt "{escaped}")"#);
    run_osascript(&script).map(PathBuf::from)
}

/// JSON 백업 파일 열기 창.
pub fn choose_open_json(lang: Lang) -> Option<PathBuf> {
    let prompt = i18n::tr(
        lang,
        "가져올 Weft 백업(JSON) 파일을 선택하세요",
        "Select a Weft backup (JSON) file to import",
    );
    let script =
        format!(r#"POSIX path of (choose file with prompt "{prompt}" of type {{"json"}})"#);
    run_osascript(&script).map(PathBuf::from)
}

/// JSON 백업 파일 저장 창.
pub fn choose_save_json(default_name: &str, lang: Lang) -> Option<PathBuf> {
    let escaped = default_name.replace('"', "\\\"");
    let prompt = i18n::tr(lang, "Weft 백업(JSON) 저장 위치", "Save Weft backup (JSON)");
    let script = format!(
        r#"POSIX path of (choose file name with prompt "{prompt}" default name "{escaped}")"#
    );
    run_osascript(&script).map(PathBuf::from)
}

/// macOS 로컬 알림 발송(장시간 무음 잊음 방지, 백업 완료 등). UI 스레드를 막지 않도록 백그라운드 실행.
pub fn send_local_notification(title: &str, body: &str) {
    let t = title.replace('"', "\\\"");
    let b = body.replace('"', "\\\"");
    let script = format!(r#"display notification "{b}" with title "{t}""#);
    std::thread::spawn(move || {
        let _ = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(script)
            .output();
    });
}
