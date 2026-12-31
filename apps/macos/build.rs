//! 빌드 메타데이터(`WEFT_VERSION`, `WEFT_BUILD_CODE`, `WEFT_BUILD_COMMIT`, `WEFT_BUILD_DATE`, `WEFT_BUILD_KIND`) 주입.
//! 버전·빌드 코드 정본은 `apps/android/app/build.gradle.kts`다(docs/08-dev-workflow.md §7.1).

use std::{fs, path::Path, process::Command};

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    (out.status.success() && !text.trim().is_empty()).then(|| text.trim().to_owned())
}

fn read_gradle_value(key: &str) -> Option<String> {
    let content = fs::read_to_string("../android/app/build.gradle.kts").ok()?;
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(key) {
            let value = rest.trim().strip_prefix('=')?.trim().trim_matches('"');
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

fn main() {
    let version = read_gradle_value("versionName")
        .or_else(|| std::env::var("CARGO_PKG_VERSION").ok())
        .unwrap_or_else(|| "0.1.0".into());
    let build_code = read_gradle_value("versionCode").unwrap_or_else(|| "1".into());
    let commit = git(&[
        "describe",
        "--always",
        "--dirty",
        "--abbrev=8",
        "--exclude=*",
    ])
    .unwrap_or_default();
    let date = git(&["log", "-1", "--format=%cs"])
        .or_else(|| {
            Command::new("date")
                .args(["+%Y-%m-%d"])
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_owned())
        })
        .unwrap_or_default();
    let profile = std::env::var("PROFILE").unwrap_or_else(|_| "debug".into());
    let kind = if profile == "release" {
        "release"
    } else {
        "dev"
    };

    println!("cargo::rustc-env=WEFT_VERSION={version}");
    println!("cargo::rustc-env=WEFT_BUILD_CODE={build_code}");
    println!("cargo::rustc-env=WEFT_BUILD_COMMIT={commit}");
    println!("cargo::rustc-env=WEFT_BUILD_DATE={date}");
    println!("cargo::rustc-env=WEFT_BUILD_KIND={kind}");

    println!("cargo::rerun-if-changed=../android/app/build.gradle.kts");
    println!("cargo::rerun-if-changed=build.rs");
    if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"])
        && Path::new(&log).exists()
    {
        println!("cargo::rerun-if-changed={log}");
    }
}
