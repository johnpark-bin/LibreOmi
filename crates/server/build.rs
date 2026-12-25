//! 어느 커밋으로 만들었는지를 `LIBREOMI_BUILD`에 넣는다. git이 없으면 빈 글이다.

use std::{path::Path, process::Command};

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    (out.status.success() && !text.trim().is_empty()).then(|| text.trim().to_owned())
}

fn main() {
    let commit = git(&[
        "describe",
        "--always",
        "--dirty",
        "--abbrev=8",
        "--exclude=*",
    ]);
    let date = git(&["log", "-1", "--format=%cs"]);
    let build = commit
        .zip(date)
        .map(|(commit, date)| format!("{commit}, {date}"));
    println!(
        "cargo::rustc-env=LIBREOMI_BUILD={}",
        build.unwrap_or_default()
    );

    // 커밋하거나 옮겨 가면 이 파일이 바뀐다. 없는 파일을 적으면 늘 다시 빌드하므로 확인한다.
    println!("cargo::rerun-if-changed=..");
    if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"])
        && Path::new(&log).exists()
    {
        println!("cargo::rerun-if-changed={log}");
    }
}
