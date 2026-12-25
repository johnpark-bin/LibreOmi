//! 자체 호스팅 서버. 스펙: docs/specs/server.md, 프로토콜: docs/specs/server-protocol.md.

pub mod acp;
pub mod admin;
pub mod api;
pub mod config;
pub mod infer;
mod live;
pub mod logs;
pub mod models;
pub mod queue;
pub mod tui;
mod vad;
mod web;

use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{Arc, Mutex, atomic::AtomicUsize},
    thread,
    time::Duration,
};

use config::Store;
use infer::Inference;
use models::Downloads;
use queue::Queue;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// `커밋, 날짜`. git 없이 빌드하면 비어 있다(`build.rs`).
pub const BUILD: &str = env!("LIBREOMI_BUILD");

/// 본문 상한. docs/specs/server-protocol.md의 2 GiB.
pub const MAX_UPLOAD: u64 = 2 * 1024 * 1024 * 1024;

pub struct Service {
    pub store: Arc<Store>,
    pub queue: Queue,
    pub infer: Arc<dyn Inference>,
    pub downloads: Downloads,
    max_upload: u64,
    live: AtomicUsize,
    /// 토큰 해시마다 마지막으로 요청한 시각. 재시작하면 잊는다.
    last_seen: Mutex<HashMap<String, i64>>,
    listen_error: Mutex<Option<String>>,
}

impl Service {
    /// 저장된 상태를 읽고 전사 스레드를 띄운다. 같은 폴더를 두 번 열지 않는 것은 부르는 쪽이 지킨다.
    pub fn open(
        store: Arc<Store>,
        infer: Arc<dyn Inference>,
        max_upload: u64,
    ) -> io::Result<Arc<Self>> {
        let service = Arc::new(Self {
            queue: Queue::open(&store.dir.join("recordings"))?,
            downloads: Downloads::default(),
            store,
            infer,
            max_upload,
            live: AtomicUsize::new(0),
            last_seen: Mutex::default(),
            listen_error: Mutex::default(),
        });
        let worker = service.clone();
        thread::spawn(move || worker.queue.run(&*worker.infer));
        Ok(service)
    }

    /// 설정된 주소로 HTTP를 연다. 주소가 바뀌면 다시 열고, 열지 못하면 계속 다시 해 본다.
    /// 사설망 주소는 부팅 직후에 아직 없을 수 있다.
    pub async fn listen_forever(self: Arc<Self>) {
        loop {
            let addr = self.store.get().listen;
            match tokio::net::TcpListener::bind(addr).await {
                Ok(listener) => {
                    *self.listen_error.lock().unwrap() = None;
                    log::info!("event=listen addr={addr}");
                    let service = self.clone();
                    let moved = async move {
                        while service.store.get().listen == addr {
                            tokio::time::sleep(Duration::from_millis(300)).await;
                        }
                    };
                    let (closed_tx, closed_rx) = tokio::sync::oneshot::channel();
                    let server = axum::serve(listener, api::router(self.clone()))
                        .with_graceful_shutdown(async move {
                            moved.await;
                            let _ = closed_tx.send(());
                        });
                    // 남은 요청은 따로 끝나게 두고 새 주소를 바로 연다.
                    tokio::spawn(server.into_future());
                    let _ = closed_rx.await;
                }
                Err(e) => {
                    log::warn!("event=listen_failed addr={addr} error=\"{e}\"");
                    *self.listen_error.lock().unwrap() = Some(e.to_string());
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            }
        }
    }
}

pub fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// 임시 파일에 다 쓴 뒤 바꿔치기한다. 임시 파일의 권한이 0600이라 결과도 0600이다.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}
