//! macOS 실행 환경 정보 조회(정보 페이지 표시용).

use std::process::Command;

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
