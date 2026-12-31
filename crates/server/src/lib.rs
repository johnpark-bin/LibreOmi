//! 자체 호스팅 서버. 스펙: docs/specs/server.md, 프로토콜: docs/specs/server-protocol.md.

pub mod acp;
pub mod admin;
pub mod api;
pub mod cloud;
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
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{Arc, Mutex, atomic::AtomicUsize},
    thread,
    time::Duration,
};

use serde_json::{Value, json};

use cloud::{CloudFactory, RealCloud};
use config::{LlmProvider, Store, SttProvider};
use infer::{InferError, Inference, RoleStatus};
use models::{Downloads, Role};
use queue::Queue;
use weft_core::backend::Cancel;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// `커밋, 날짜`. git 없이 빌드하면 비어 있다(`build.rs`).
pub const BUILD: &str = env!("WEFT_BUILD");

/// 본문 상한. docs/specs/server-protocol.md의 2 GiB.
pub const MAX_UPLOAD: u64 = 2 * 1024 * 1024 * 1024;

/// 로컬 전용 요청 시 로컬 `llama-server` 경로의 사용 가능 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalAvailability {
    Ready,
    NotReady,
    NotConfigured,
}

/// LLM 채팅 요청 실패 원인(로컬 전용 정책 위반 포함).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatError {
    LocalOnlyRequired,
    Infer(InferError),
}

impl From<InferError> for ChatError {
    fn from(err: InferError) -> Self {
        Self::Infer(err)
    }
}

pub struct Service {
    pub store: Arc<Store>,
    pub queue: Queue,
    pub infer: Arc<dyn Inference>,
    pub cloud: Arc<dyn CloudFactory>,
    pub downloads: Downloads,
    max_upload: u64,
    live: AtomicUsize,
    /// ACP 프로세스는 한 번에 하나만 띄운다.
    acp_lock: Mutex<()>,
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
        Self::open_with_cloud(store, infer, Arc::new(RealCloud), max_upload)
    }

    /// 테스트에서 대역 클라우드 팩토리를 주입한다.
    pub fn open_with_cloud(
        store: Arc<Store>,
        infer: Arc<dyn Inference>,
        cloud: Arc<dyn CloudFactory>,
        max_upload: u64,
    ) -> io::Result<Arc<Self>> {
        let service = Arc::new(Self {
            queue: Queue::open(&store.dir.join("recordings"))?,
            downloads: Downloads::default(),
            store,
            infer,
            cloud,
            max_upload,
            live: AtomicUsize::new(0),
            acp_lock: Mutex::default(),
            last_seen: Mutex::default(),
            listen_error: Mutex::default(),
        });
        let worker = service.clone();
        thread::spawn(move || {
            worker
                .queue
                .run(&*worker.infer, &worker.store, &*worker.cloud)
        });
        Ok(service)
    }

    /// 현재 설정된 우선순위·Fallback 체인에서 준비된 첫 번째 경로의 상태를 돌려준다.
    /// 아무 경로도 준비되지 않았으면 1순위 경로의 상태를 돌려준다.
    pub fn role_status(&self, role: Role) -> RoleStatus {
        let config = self.store.get();
        match role {
            Role::Stt => {
                let chain = config.stt_chain();
                let mut first = None;
                for provider in chain {
                    let status = match provider {
                        SttProvider::Local => self.infer.status(Role::Stt),
                        other => self.cloud.stt_status(other, &config, &self.store),
                    };
                    if status.ready {
                        return status;
                    }
                    if first.is_none() {
                        first = Some(status);
                    }
                }
                first.unwrap_or_default()
            }
            Role::Llm => {
                let chain = config.llm_chain();
                let mut first = None;
                for provider in chain {
                    let status = match provider {
                        LlmProvider::Local => self.infer.status(Role::Llm),
                        LlmProvider::Acp => cloud::acp_status(&config, &self.store),
                        other => self.cloud.llm_status(other, &config, &self.store),
                    };
                    if status.ready {
                        return status;
                    }
                    if first.is_none() {
                        first = Some(status);
                    }
                }
                first.unwrap_or_default()
            }
        }
    }

    pub fn has_ready_stt(&self) -> bool {
        self.role_status(Role::Stt).ready
    }

    /// 현재 설정에서 해당 역할의 로컬 `llama-server` 경로가 설정·준비돼 있는지 확인한다.
    /// 클라우드 전용이거나 구 ACP 슬롯(`llm_model_is_acp()`)이면 `NotConfigured`다.
    pub fn local_availability(&self, role: Role) -> LocalAvailability {
        let config = self.store.get();
        let has_local_in_chain = match role {
            Role::Stt => config.stt_chain().contains(&SttProvider::Local),
            Role::Llm => {
                config.llm_chain().contains(&LlmProvider::Local) && !config.llm_model_is_acp()
            }
        };
        if !has_local_in_chain {
            return LocalAvailability::NotConfigured;
        }
        let status = self.infer.status(role);
        if status.model.is_none() {
            LocalAvailability::NotConfigured
        } else if status.ready {
            LocalAvailability::Ready
        } else {
            LocalAvailability::NotReady
        }
    }

    /// LLM 요청을 우선순위·Fallback 체인에 따라 실행한다.
    /// 성공하면 `(실제 처리한 공급자 이름, OpenAI Chat Completions JSON)`을 돌려준다.
    pub fn complete_chat(&self, raw_body: &Value) -> Result<(&'static str, Value), InferError> {
        self.complete_chat_with_policy(raw_body, false)
            .map_err(|err| match err {
                ChatError::LocalOnlyRequired => InferError::Unavailable,
                ChatError::Infer(e) => e,
            })
    }

    /// `local_only == true`이면 로컬 `llama-server` 경로만 사용하고 클라우드·ACP 후보는 절대 호출하지 않는다.
    pub fn complete_chat_with_policy(
        &self,
        raw_body: &Value,
        local_only: bool,
    ) -> Result<(&'static str, Value), ChatError> {
        let config = self.store.get();
        let chain = if local_only {
            if !config.llm_chain().contains(&LlmProvider::Local) || config.llm_model_is_acp() {
                return Err(ChatError::LocalOnlyRequired);
            }
            let status = self.infer.status(Role::Llm);
            if status.model.is_none() {
                return Err(ChatError::LocalOnlyRequired);
            }
            if !status.ready {
                return Err(ChatError::Infer(InferError::Unavailable));
            }
            vec![LlmProvider::Local]
        } else {
            config.llm_chain()
        };
        let has_cloud = chain.iter().any(|p| p.is_cloud());
        let llm_request = if has_cloud {
            Some(cloud::to_llm_request(raw_body).map_err(InferError::Rejected)?)
        } else {
            None
        };

        let mut forward = json!({"messages": raw_body["messages"]});
        for field in ["max_tokens", "response_format"] {
            if !raw_body[field].is_null() {
                forward[field] = raw_body[field].clone();
            }
        }

        let single_local = chain == [LlmProvider::Local];
        for provider in chain {
            match provider {
                LlmProvider::Local => {
                    if !single_local && !self.infer.status(Role::Llm).ready {
                        log::info!("event=chat_skip provider=local reason=not_ready");
                        continue;
                    }
                    match self.infer.complete(&forward) {
                        Ok(reply) => {
                            let choice = &reply["choices"][0];
                            let model = self.infer.status(Role::Llm).model;
                            return Ok((
                                provider.as_str(),
                                json!({
                                    "object": "chat.completion",
                                    "model": model,
                                    "choices": [{
                                        "index": 0,
                                        "message": {
                                            "role": "assistant",
                                            "content": choice["message"]["content"],
                                        },
                                        "finish_reason": choice["finish_reason"],
                                    }],
                                    "usage": reply["usage"],
                                }),
                            ));
                        }
                        Err(InferError::Rejected(code)) => {
                            return Err(ChatError::Infer(InferError::Rejected(code)));
                        }
                        Err(InferError::Unavailable) => {
                            log::info!("event=chat_fallback provider=local reason=unavailable");
                        }
                    }
                }
                LlmProvider::Acp => {
                    let _guard = self.acp_lock.lock().unwrap();
                    match self.cloud.acp_complete(&config, &self.store, &forward) {
                        Ok((model, reply)) => {
                            let choice = &reply["choices"][0];
                            return Ok((
                                provider.as_str(),
                                json!({
                                    "object": "chat.completion",
                                    "model": model,
                                    "choices": [{
                                        "index": 0,
                                        "message": {
                                            "role": "assistant",
                                            "content": choice["message"]["content"],
                                        },
                                        "finish_reason": choice["finish_reason"],
                                    }],
                                    "usage": reply["usage"],
                                }),
                            ));
                        }
                        Err(InferError::Rejected(code)) => {
                            return Err(ChatError::Infer(InferError::Rejected(code)));
                        }
                        Err(InferError::Unavailable) => {
                            log::info!("event=chat_fallback provider=acp reason=unavailable");
                        }
                    }
                }
                cloud_provider => {
                    let Some((model, backend)) =
                        self.cloud.llm(cloud_provider, &config, &self.store)
                    else {
                        log::info!(
                            "event=chat_skip provider={} reason=not_configured",
                            cloud_provider.as_str()
                        );
                        continue;
                    };
                    let req = llm_request
                        .as_ref()
                        .expect("cloud provider requires parsed LlmRequest");
                    match backend.complete(req, &Cancel::default()) {
                        Ok(reply) => {
                            return Ok((
                                cloud_provider.as_str(),
                                cloud::from_llm_reply(&model, &reply),
                            ));
                        }
                        Err(err) => match cloud::map_llm_backend_error(&err) {
                            InferError::Rejected(code) => {
                                return Err(ChatError::Infer(InferError::Rejected(code)));
                            }
                            InferError::Unavailable => {
                                log::info!(
                                    "event=chat_fallback provider={} reason=unavailable",
                                    cloud_provider.as_str()
                                );
                            }
                        },
                    }
                }
            }
        }
        Err(ChatError::Infer(InferError::Unavailable))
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

/// 임시 파일에 다 쓴 뒤 바꿔치기한다. 파일 권한은 항상 0600이다.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.as_file()
        .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}
