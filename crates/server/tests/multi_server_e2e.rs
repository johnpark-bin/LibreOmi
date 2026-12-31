//! OP-35 종단 간 통합 테스트: 실제 `libreomi-server` HTTP 인스턴스 2대와
//! 실제 `libreomi_core::{engine::Engine, backend::server::Server}` 클라이언트를 연결해
//! 1순위 과부하(`503 overloaded`)·중지/연결 불가 시 2순위 자동 전환, `DELETE` 정리,
//! `/v1/info`의 `queue` 상태 조회를 검증한다.

mod speech;

use std::{
    collections::HashMap,
    fs,
    net::{SocketAddr, TcpStream},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

use libreomi_core::{
    backend::{
        BackendError, BackendResult, Cancel, LlmBackend, SttBackend,
        server::{QueueInfo, Server as CoreServer},
    },
    engine::{Engine, Platform, now_ms},
    model::{Backend, Source},
    platform::{OnDevice, PlatformResult, SecretStore, VaultFolder},
    recording::RecordingWriter,
    settings::{ServerProfile, Settings},
    store::Recording,
};
use libreomi_server::{
    MAX_UPLOAD, Service, api,
    config::Store as ServerStore,
    infer::{InferError, Inference, RoleStatus},
    models::Role,
    queue::Status,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::oneshot;

const AT: i64 = 1_790_000_000_000;
const HOLD_ID: &str = "aaaaaaaa-1111-4111-8111-000000000001";
const QUEUED_ID: &str = "aaaaaaaa-1111-4111-8111-000000000002";
const E2E_REC_1: &str = "bbbbbbbb-2222-4222-8222-000000000001";
const E2E_CONV_1: &str = "conv-e2e-overload-1";
const E2E_REC_2: &str = "bbbbbbbb-2222-4222-8222-000000000002";
const E2E_CONV_2: &str = "conv-e2e-down-2";

struct FakeInfer {
    label: &'static str,
    hold: AtomicBool,
    calls: AtomicU32,
}

impl FakeInfer {
    fn new(label: &'static str) -> Self {
        Self {
            label,
            hold: AtomicBool::new(false),
            calls: AtomicU32::new(0),
        }
    }
}

impl Inference for FakeInfer {
    fn status(&self, role: Role) -> RoleStatus {
        let model = match role {
            Role::Stt => Some(format!("stt-{}", self.label)),
            Role::Llm => Some(format!("llm-{}", self.label)),
        };
        RoleStatus {
            model,
            ready: true,
            detail: "준비됨".into(),
        }
    }

    fn transcribe(&self, pcm: &[i16], language: &str) -> Result<String, InferError> {
        assert!(!pcm.is_empty());
        let call = self.calls.fetch_add(1, SeqCst) + 1;
        while self.hold.load(SeqCst) {
            thread::sleep(Duration::from_millis(5));
        }
        Ok(format!("{} {call} {language}", self.label))
    }

    fn complete(&self, _body: &Value) -> Result<Value, InferError> {
        Ok(json!({
            "choices": [{"message": {"content": self.label}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 2, "completion_tokens": 2},
        }))
    }
}

struct RealServer {
    _dir: TempDir,
    infer: Arc<FakeInfer>,
    service: Arc<Service>,
    addr: SocketAddr,
    token: String,
    shutdown: Option<oneshot::Sender<()>>,
    runtime: Option<tokio::runtime::Runtime>,
}

impl RealServer {
    fn start(label: &'static str, max_queued_jobs: Option<u32>) -> Self {
        let dir = TempDir::new().unwrap();
        let store = Arc::new(ServerStore::open(dir.path().to_path_buf()).unwrap());
        if let Some(limit) = max_queued_jobs {
            store
                .update(|cfg| cfg.max_queued_jobs = Some(limit))
                .unwrap();
        }
        let token = store.issue_token("e2e").unwrap();
        let infer = Arc::new(FakeInfer::new(label));
        let service = Service::open(store, infer.clone(), MAX_UPLOAD).unwrap();

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel::<()>();
        let router = api::router(service.clone());
        runtime.spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = rx.await;
                })
                .await;
        });

        Self {
            _dir: dir,
            infer,
            service,
            addr,
            token,
            shutdown: Some(tx),
            runtime: Some(runtime),
        }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn put_raw(&self, id: &str, body: &[u8]) -> (u16, Value) {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into();
        let mut resp = agent
            .put(format!(
                "http://{}/v1/recordings/{id}?codec=pcm16&started_at={AT}&language=ko",
                self.addr
            ))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("X-LibreOmi-Protocol", "1")
            .header("Content-Type", "application/octet-stream")
            .send(body)
            .unwrap();
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        let json = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap()
        };
        (status, json)
    }

    fn get_status(&self, id: &str) -> u16 {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        let resp = agent
            .get(format!("http://{}/v1/recordings/{id}", self.addr))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("X-LibreOmi-Protocol", "1")
            .call()
            .unwrap();
        resp.status().as_u16()
    }

    fn job_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .service
            .queue
            .list()
            .into_iter()
            .map(|j| j.id)
            .collect();
        ids.sort();
        ids
    }

    fn queue_files_for(&self, id: &str) -> Vec<String> {
        fs::read_dir(&self.service.queue.dir)
            .unwrap()
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().into_string().ok()?;
                name.starts_with(id).then_some(name)
            })
            .collect()
    }

    fn stop(&mut self) {
        self.infer.hold.store(false, SeqCst);
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_secs(3));
        }
        let addr = self.addr;
        until("1순위 서버 포트가 닫힌다", || {
            TcpStream::connect_timeout(&addr, Duration::from_millis(50)).is_err()
        });
    }
}

impl Drop for RealServer {
    fn drop(&mut self) {
        self.infer.hold.store(false, SeqCst);
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_secs(2));
        }
    }
}

#[derive(Default)]
struct MemorySecrets(Mutex<HashMap<String, String>>);

impl SecretStore for MemorySecrets {
    fn get(&self, key: &str) -> PlatformResult<Option<String>> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> PlatformResult<()> {
        let mut map = self.0.lock().unwrap();
        if value.is_empty() {
            map.remove(key);
        } else {
            map.insert(key.to_owned(), value.to_owned());
        }
        Ok(())
    }
}

struct NoopVault;

impl VaultFolder for NoopVault {
    fn read(&self, _path: &str) -> PlatformResult<Option<Vec<u8>>> {
        Ok(None)
    }

    fn write(&self, _path: &str, _bytes: &[u8]) -> PlatformResult<()> {
        Ok(())
    }

    fn delete(&self, _path: &str) -> PlatformResult<()> {
        Ok(())
    }
}

struct NoopOnDevice;

impl OnDevice for NoopOnDevice {
    fn stt(&self, _model: &str) -> BackendResult<Box<dyn SttBackend>> {
        Err(BackendError::NotConfigured("on-device stt"))
    }

    fn llm(&self, _model: &str) -> BackendResult<Box<dyn LlmBackend>> {
        Err(BackendError::NotConfigured("on-device llm"))
    }
}

fn open_engine(dir: &Path, primary: &RealServer, secondary: &RealServer) -> Engine {
    let app_dir = dir.join("app");
    let engine = Engine::open(
        &app_dir,
        Platform {
            secrets: Box::new(MemorySecrets::default()),
            vault: Box::new(NoopVault),
            on_device: Box::new(NoopOnDevice),
            listener: Box::new(|_| {}),
        },
    )
    .unwrap();
    engine
        .secrets()
        .set("server_token:primary", &primary.token)
        .unwrap();
    engine
        .secrets()
        .set("server_token:secondary", &secondary.token)
        .unwrap();
    engine
        .save_settings(&Settings {
            stt: Backend::Server,
            llm: Backend::OnDevice,
            speech_language: "ko".into(),
            servers: vec![
                ServerProfile {
                    id: "primary".into(),
                    name: "Mac mini".into(),
                    url: primary.url(),
                    enabled: true,
                },
                ServerProfile {
                    id: "secondary".into(),
                    name: "Linux".into(),
                    url: secondary.url(),
                    enabled: true,
                },
            ],
            ..Settings::default()
        })
        .unwrap();
    engine
}

fn speech_frames() -> Vec<Vec<u8>> {
    let mut pcm = speech::fake_speech(1_500);
    pcm.resize(pcm.len() + 16_000, 0);
    pcm.chunks(320)
        .map(|chunk| {
            let mut frame = Vec::with_capacity(chunk.len() * 2);
            for sample in chunk {
                frame.extend_from_slice(&sample.to_le_bytes());
            }
            frame
        })
        .collect()
}

fn speech_recording_bytes() -> Vec<u8> {
    let mut out = Vec::new();
    for frame in speech_frames() {
        out.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        out.extend_from_slice(&frame);
    }
    out
}

fn queue_recording(engine: &Engine, app_dir: &Path, id: &str, conv_id: &str) {
    let name = format!("{id}.rec");
    let rec_path = app_dir.join("recordings").join(&name);
    let mut writer = RecordingWriter::create(&rec_path).unwrap();
    for frame in speech_frames() {
        writer.write(&frame).unwrap();
    }
    writer.finish().unwrap();

    engine
        .with_store(|s| {
            s.save_recording(&Recording {
                id: id.into(),
                conversation_id: conv_id.into(),
                path: name,
                codec: "pcm16".into(),
                source: Source::Omi,
                started_at: AT,
            })?;
            s.put_job("transcribe", id, "", now_ms())
        })
        .unwrap();
    engine.network_available().unwrap();
}

fn until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !check() {
        assert!(Instant::now() < deadline, "timeout: {what}");
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn overloaded_primary_fails_over_to_secondary_and_cleans_only_secondary() {
    let primary = RealServer::start("primary", Some(1));
    let secondary = RealServer::start("secondary", None);

    // 1순위 서버에 실행 중 작업 1건 + 대기 작업 1건을 채워 max_queued_jobs=1 과부하 상태로 만든다.
    primary.infer.hold.store(true, SeqCst);
    let filler = speech_recording_bytes();
    assert_eq!(primary.put_raw(HOLD_ID, &filler).0, 202);
    until("1순위 작업이 실행 중 상태가 된다", || {
        primary
            .service
            .queue
            .list()
            .iter()
            .any(|j| j.id == HOLD_ID && j.status == Status::Running)
    });
    assert_eq!(primary.put_raw(QUEUED_ID, &filler).0, 202);
    assert_eq!(
        primary.put_raw("cccccccc-3333-4333-8333-000000000001", &filler),
        (
            503,
            json!({
                "error": {
                    "code": "overloaded",
                    "message": "the transcription queue is full"
                }
            }),
        )
    );

    let client_dir = TempDir::new().unwrap();
    let engine = open_engine(client_dir.path(), &primary, &secondary);

    let p_info = engine.test_server_profile("primary").unwrap();
    let p_queue = p_info.queue.expect("primary /v1/info queue 필드");
    assert_eq!(p_queue.running, 1);
    assert_eq!(p_queue.queued, 1);
    assert!(p_queue.pending_audio_ms > 0);
    assert!(p_queue.overloaded);

    let s_info = engine.test_server_profile("secondary").unwrap();
    assert_eq!(
        s_info.queue,
        Some(QueueInfo {
            queued: 0,
            running: 0,
            pending_audio_ms: 0,
            overloaded: false,
        })
    );

    let app_dir = client_dir.path().join("app");
    queue_recording(&engine, &app_dir, E2E_REC_1, E2E_CONV_1);

    until(
        "2순위 서버가 전사를 완료해 대화를 저장한다",
        || {
            engine
                .with_store(|s| s.conversation(E2E_CONV_1))
                .unwrap()
                .is_some()
        },
    );
    let conv = engine
        .with_store(|s| s.conversation(E2E_CONV_1))
        .unwrap()
        .unwrap();
    assert_eq!(conv.stt_backend, Some(Backend::Server));
    assert!(!conv.segments.is_empty());
    assert!(
        conv.segments[0].text.starts_with("secondary "),
        "예상과 다른 전사 결과: {}",
        conv.segments[0].text
    );

    until("2순위 서버에서 DELETE 정리된다", || {
        secondary.job_ids().is_empty() && secondary.queue_files_for(E2E_REC_1).is_empty()
    });
    assert_eq!(secondary.get_status(E2E_REC_1), 404);
    assert!(secondary.infer.calls.load(SeqCst) >= 1);

    // 1순위 서버는 기존 과부하 작업 외에 E2E_REC_1로 오염되지 않아야 한다.
    assert_eq!(
        primary.job_ids(),
        vec![HOLD_ID.to_owned(), QUEUED_ID.to_owned()]
    );
    assert!(primary.queue_files_for(E2E_REC_1).is_empty());

    engine.shutdown();
}

#[test]
fn stopped_primary_fails_over_to_secondary_and_reports_queue_info() {
    let mut primary = RealServer::start("primary", Some(2));
    let secondary = RealServer::start("secondary", Some(3));

    let client_dir = TempDir::new().unwrap();
    let engine = open_engine(client_dir.path(), &primary, &secondary);

    // Core Server 클라이언트 직접 호출로도 /v1/info의 queue 필드를 읽는지 확인한다.
    let direct = CoreServer::new(&secondary.url(), &secondary.token);
    let direct_info = direct.info(&Cancel::default()).unwrap();
    assert_eq!(
        direct_info.queue,
        Some(QueueInfo {
            queued: 0,
            running: 0,
            pending_audio_ms: 0,
            overloaded: false,
        })
    );

    let p_before = engine.test_server_profile("primary").unwrap();
    assert_eq!(
        p_before.queue,
        Some(QueueInfo {
            queued: 0,
            running: 0,
            pending_audio_ms: 0,
            overloaded: false,
        })
    );

    primary.stop();
    assert!(engine.test_server_profile("primary").is_err());

    let s_info = engine.test_server_profile("secondary").unwrap();
    assert_eq!(
        s_info.queue,
        Some(QueueInfo {
            queued: 0,
            running: 0,
            pending_audio_ms: 0,
            overloaded: false,
        })
    );

    let app_dir = client_dir.path().join("app");
    queue_recording(&engine, &app_dir, E2E_REC_2, E2E_CONV_2);

    until(
        "2순위 서버가 전사를 완료해 대화를 저장한다",
        || {
            engine
                .with_store(|s| s.conversation(E2E_CONV_2))
                .unwrap()
                .is_some()
        },
    );
    let conv = engine
        .with_store(|s| s.conversation(E2E_CONV_2))
        .unwrap()
        .unwrap();
    assert_eq!(conv.stt_backend, Some(Backend::Server));
    assert!(!conv.segments.is_empty());
    assert!(
        conv.segments[0].text.starts_with("secondary "),
        "예상과 다른 전사 결과: {}",
        conv.segments[0].text
    );

    until("2순위 서버에서 DELETE 정리된다", || {
        secondary.job_ids().is_empty() && secondary.queue_files_for(E2E_REC_2).is_empty()
    });
    assert_eq!(secondary.get_status(E2E_REC_2), 404);
    assert!(secondary.infer.calls.load(SeqCst) >= 1);
    assert_eq!(primary.infer.calls.load(SeqCst), 0);

    engine.shutdown();
}
