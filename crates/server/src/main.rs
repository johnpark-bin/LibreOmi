use std::{
    fs::{File, TryLockError},
    io,
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
};

use libreomi_server::{
    BUILD, MAX_UPLOAD, Service, VERSION, config::Store, infer::Llama, logs, tui,
};

#[cfg(target_os = "macos")]
const DEFAULT_DIR_HELP: &str = "~/Library/Application Support/libreomi-server";
#[cfg(not(target_os = "macos"))]
const DEFAULT_DIR_HELP: &str = "~/.local/share/libreomi-server";

fn usage() -> String {
    format!(
        "\
사용법: libreomi-server [serve] [--dir <폴더>]

  (명령 없음)     관리 화면. 서비스가 떠 있으면 거기에 붙고, 없으면 서버를 함께 띄운다
  serve           화면 없이 서버만 띄운다 (launchd/systemd용). 로그는 stderr에 쓴다
  --dir <폴더>    설정, 모델, 대기열을 둘 폴더
                  (기본 {DEFAULT_DIR_HELP})
  --version       버전과 빌드를 보인다"
    )
}

fn default_dir() -> Option<PathBuf> {
    default_dir_from(std::env::var_os("XDG_DATA_HOME"), std::env::home_dir())
}

fn default_dir_from(
    xdg_data_home: Option<std::ffi::OsString>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let _ = xdg_data_home;
        home.map(|h| h.join("Library/Application Support/libreomi-server"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(xdg) = xdg_data_home {
            let path = PathBuf::from(xdg);
            if path.is_absolute() {
                return Some(path.join("libreomi-server"));
            }
        }
        home.map(|h| h.join(".local/share/libreomi-server"))
    }
}

fn main() -> ExitCode {
    let mut serve = false;
    let mut dir = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("serve") => serve = true,
            Some("--dir") if dir.is_none() => match args.next() {
                Some(value) => dir = Some(PathBuf::from(value)),
                None => return usage_error(),
            },
            Some("-h" | "--help") => {
                println!("{}", usage());
                return ExitCode::SUCCESS;
            }
            Some("-V" | "--version") => {
                println!("libreomi-server {VERSION} ({BUILD})");
                return ExitCode::SUCCESS;
            }
            _ => return usage_error(),
        }
    }
    let Some(dir) = dir.or_else(default_dir) else {
        return usage_error();
    };
    match run(dir, serve) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("오류: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage_error() -> ExitCode {
    eprintln!("{}", usage());
    ExitCode::from(2)
}

fn run(dir: PathBuf, serve: bool) -> io::Result<()> {
    logs::init(serve);
    let store = Arc::new(Store::open(dir)?);
    let dir = store.dir.clone();
    // 프로세스가 끝나면 어떤 이유로든 잠금이 풀린다.
    let lock = File::create(dir.join("lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) if serve => {
            return Err(io::Error::other("같은 폴더를 쓰는 서버가 이미 떠 있습니다"));
        }
        Err(TryLockError::WouldBlock) => return tui::run(&dir, false),
        Err(TryLockError::Error(e)) => return Err(e),
    }

    let service = Service::open(store.clone(), Llama::start(store), MAX_UPLOAD)?;
    service.open_admin()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    // 신호를 따로 받지 않는다. 대기열은 언제 끝나도 이어지고 추론 자식은 stdin이 닫히면 끝난다.
    if serve {
        runtime.block_on(service.listen_forever());
        Ok(())
    } else {
        runtime.spawn(service.listen_forever());
        tui::run(&dir, true)
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    #[test]
    fn default_dir_follows_platform_conventions() {
        let home = Some(PathBuf::from("/home/alice"));
        #[cfg(target_os = "macos")]
        {
            assert_eq!(
                default_dir_from(Some(OsString::from("/data")), home),
                Some(PathBuf::from(
                    "/home/alice/Library/Application Support/libreomi-server"
                ))
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(
                default_dir_from(Some(OsString::from("/data/xdg")), home.clone()),
                Some(PathBuf::from("/data/xdg/libreomi-server"))
            );
            assert_eq!(
                default_dir_from(Some(OsString::from("relative/path")), home.clone()),
                Some(PathBuf::from("/home/alice/.local/share/libreomi-server"))
            );
            assert_eq!(
                default_dir_from(None, home),
                Some(PathBuf::from("/home/alice/.local/share/libreomi-server"))
            );
        }
    }
}
