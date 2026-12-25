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

const USAGE: &str = "\
사용법: libreomi-server [serve] [--dir <폴더>]

  (명령 없음)     관리 화면. 서비스가 떠 있으면 거기에 붙고, 없으면 서버를 함께 띄운다
  serve           화면 없이 서버만 띄운다 (launchd용). 로그는 stderr에 쓴다
  --dir <폴더>    설정, 모델, 대기열을 둘 폴더
                  (기본 ~/Library/Application Support/libreomi-server)
  --version       버전과 빌드를 보인다";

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
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            Some("-V" | "--version") => {
                println!("libreomi-server {VERSION} ({BUILD})");
                return ExitCode::SUCCESS;
            }
            _ => return usage_error(),
        }
    }
    let Some(dir) = dir.or_else(|| {
        std::env::home_dir().map(|h| h.join("Library/Application Support/libreomi-server"))
    }) else {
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
    eprintln!("{USAGE}");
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
