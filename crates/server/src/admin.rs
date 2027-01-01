//! TUI가 서비스에 붙는 길. 0700 폴더 안의 유닉스 소켓에 JSON 한 줄씩 주고받는다.
//! 파일 권한이 인증이므로 네트워크에는 열지 않는다.

use std::{
    fmt, fs,
    io::{self, BufRead, BufReader, Write},
    net::SocketAddr,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::{Arc, atomic::Ordering},
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};

use weft_core::settings::{
    CustomHeader, DIARIZATION_EMBEDDING_CAMPPLUS, DIARIZATION_EMBEDDING_TITANET,
    OPENCODE_GO_SESSION_VALUE, OnDeviceModelOptions, SESSION_ID_PLACEHOLDER,
    normalize_diarization_embedding, validate_custom_headers,
};

use crate::{
    BUILD, Service, VERSION, acp,
    config::{
        Config, EgressStatus, LlmProvider, SecretKey, SecretsStatus, SttProvider,
        custom_header_error_message, dedup_chain, normalize_optional,
    },
    infer::RoleStatus,
    logs,
    models::{self, CATALOG, ModelGroup, Progress, Role, RuntimeKind},
    queue::{QueueStats, Status},
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Status,
    Listen(SocketAddr),
    /// 받아 줄 Tailscale 로그인. 비우면 확인하지 않는다.
    Users(Vec<String>),
    /// 브라우저 관리 화면을 열거나 닫는다.
    Web(bool),
    Download(String),
    CancelDownload,
    /// 고른 모델을 다시 고르면 끈다.
    ToggleModel(String),
    IssueToken(String),
    RevokeToken(String),
    RemoveJob(String),
    /// 전사 1순위·Fallback과 클라우드 모델명을 설정한다.
    SetSttRouting {
        primary: SttProvider,
        fallbacks: Vec<SttProvider>,
        gemini_model: Option<String>,
        deepgram_model: Option<String>,
    },
    /// 요약(LLM) 1순위·Fallback과 클라우드/ACP 모델명을 설정한다.
    SetLlmRouting {
        primary: LlmProvider,
        fallbacks: Vec<LlmProvider>,
        openai_model: Option<String>,
        gemini_model: Option<String>,
        anthropic_model: Option<String>,
        custom_url: Option<String>,
        custom_model: Option<String>,
        /// `None`이면 기존 커스텀 헤더를 그대로 보존한다(구 클라이언트·비활성 상태 저장 호환).
        /// `Some(list)`에서 기존 헤더와 이름이 같고(대소문자 무시) `value`가 빈 항목은 저장된 값을 유지한다.
        /// 비어 있지 않은 값은 교체하고, 목록에서 빠진 헤더는 삭제한다.
        #[serde(default)]
        custom_headers: Option<Vec<CustomHeader>>,
        acp_model: Option<String>,
    },
    /// 파일 전사 과부하 상한을 설정한다. `None`이나 `Some(0)`은 무제한이다.
    SetOverloadLimits {
        max_queued_jobs: Option<u32>,
        max_pending_audio_minutes: Option<u32>,
    },
    /// 클라우드 API 키를 저장하거나 지운다(빈 값). TUI(`admin.sock`) 전용.
    SetSecret {
        key: SecretKey,
        value: Option<String>,
    },
    /// 온디바이스 모델 카드 하위 설정(`model_options`)을 저장한다.
    SetModelOptions {
        options: OnDeviceModelOptions,
    },
    /// 공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++`/`TitaNet`) 설정을 저장한다.
    SetDiarizationConfig {
        enabled: bool,
        embedding_model: String,
        threshold: f32,
        max_speakers: u8,
        threads: u8,
    },
}

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SetSecret { key, value } => {
                let configured = value
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|v| !v.is_empty());
                f.debug_struct("SetSecret")
                    .field("key", key)
                    .field("configured", &configured)
                    .finish()
            }
            Self::Status => f.write_str("Status"),
            Self::Listen(addr) => f.debug_tuple("Listen").field(addr).finish(),
            Self::Users(users) => f.debug_tuple("Users").field(users).finish(),
            Self::Web(on) => f.debug_tuple("Web").field(on).finish(),
            Self::Download(id) => f.debug_tuple("Download").field(id).finish(),
            Self::CancelDownload => f.write_str("CancelDownload"),
            Self::ToggleModel(id) => f.debug_tuple("ToggleModel").field(id).finish(),
            Self::IssueToken(name) => f.debug_tuple("IssueToken").field(name).finish(),
            Self::RevokeToken(hash) => f.debug_tuple("RevokeToken").field(hash).finish(),
            Self::RemoveJob(id) => f.debug_tuple("RemoveJob").field(id).finish(),
            Self::SetSttRouting {
                primary,
                fallbacks,
                gemini_model,
                deepgram_model,
            } => f
                .debug_struct("SetSttRouting")
                .field("primary", primary)
                .field("fallbacks", fallbacks)
                .field("gemini_model", gemini_model)
                .field("deepgram_model", deepgram_model)
                .finish(),
            Self::SetLlmRouting {
                primary,
                fallbacks,
                openai_model,
                gemini_model,
                anthropic_model,
                custom_url,
                custom_model,
                custom_headers,
                acp_model,
            } => {
                let header_names = custom_headers
                    .as_ref()
                    .map(|hs| hs.iter().map(|h| h.name.as_str()).collect::<Vec<_>>());
                f.debug_struct("SetLlmRouting")
                    .field("primary", primary)
                    .field("fallbacks", fallbacks)
                    .field("openai_model", openai_model)
                    .field("gemini_model", gemini_model)
                    .field("anthropic_model", anthropic_model)
                    .field("custom_url", custom_url)
                    .field("custom_model", custom_model)
                    .field("custom_header_names", &header_names)
                    .field("acp_model", acp_model)
                    .finish()
            }
            Self::SetOverloadLimits {
                max_queued_jobs,
                max_pending_audio_minutes,
            } => f
                .debug_struct("SetOverloadLimits")
                .field("max_queued_jobs", max_queued_jobs)
                .field("max_pending_audio_minutes", max_pending_audio_minutes)
                .finish(),
            Self::SetModelOptions { options } => f
                .debug_struct("SetModelOptions")
                .field("options", options)
                .finish(),
            Self::SetDiarizationConfig {
                enabled,
                embedding_model,
                threshold,
                max_speakers,
                threads,
            } => f
                .debug_struct("SetDiarizationConfig")
                .field("enabled", enabled)
                .field("embedding_model", embedding_model)
                .field("threshold", threshold)
                .field("max_speakers", max_speakers)
                .field("threads", threads)
                .finish(),
        }
    }
}

/// 두 관리 화면이 같은 기호와 색으로 보일 단계. 뜻은 docs/14-server-ui-guide.md §2에 있다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Ok,
    Busy,
    Warn,
    Error,
    #[default]
    Off,
}

/// 맨 위에 늘 보이는 한 줄.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Health {
    pub level: Level,
    pub text: String,
}

impl Health {
    /// 폰이 지금 쓸 수 있는지. 먼저 풀어야 하는 문제부터 본다. 전사와 요약은 하나만 골라도 된다.
    fn of(config: &Config, listen_error: Option<&str>, roles: [(&str, &RoleStatus); 2]) -> Self {
        let new = |level, text: String| Self { level, text };
        if let Some(error) = listen_error {
            return new(Level::Error, format!("주소를 열지 못했습니다: {error}"));
        }
        for level in [Level::Warn, Level::Busy] {
            if let Some((name, role)) = roles.iter().find(|(_, r)| r.level() == level) {
                return new(level, format!("{name}: {}", role.detail));
            }
        }
        if roles.iter().all(|(_, r)| r.level() == Level::Off) {
            return new(Level::Warn, "모델 화면에서 쓸 모델을 골라야 합니다".into());
        }
        if config.tokens.is_empty() {
            return new(
                Level::Warn,
                "토큰 화면에서 폰에 넣을 토큰을 만들어야 합니다".into(),
            );
        }
        new(Level::Ok, "폰에서 쓸 수 있습니다".into())
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Reply {
    pub snapshot: Option<Snapshot>,
    /// 방금 만든 토큰. 여기서 한 번만 나간다.
    pub token: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: String,
    /// 커밋과 그 날짜. 모르면 비어 있다.
    #[serde(default)]
    pub build: String,
    #[serde(default)]
    pub health: Health,
    pub config: Config,
    pub listen_error: Option<String>,
    pub runtime: Option<String>,
    /// 카탈로그 `llama.cpp` 런타임 중 현재 쓰이고 있는 항목의 ID. 시스템 `llama-server`만 있으면 `None`.
    #[serde(default)]
    pub active_runtime: Option<String>,
    /// 카탈로그 `sherpa-onnx` 런타임 중 현재 설치된 항목의 ID.
    #[serde(default)]
    pub active_sherpa_runtime: Option<String>,
    /// 공용 화자 구분(`pyannote` + 선택 임베딩 + `sherpa-onnx-offline-speaker-diarization`) 사용 가능 여부.
    #[serde(default)]
    pub diarization_ready: bool,
    #[serde(default)]
    pub diarization_detail: String,
    pub stt: RoleStatus,
    pub llm: RoleStatus,
    #[serde(default)]
    pub stt_level: Level,
    #[serde(default)]
    pub llm_level: Level,
    pub live: usize,
    pub models: Vec<ModelRow>,
    pub download: Option<Progress>,
    /// `config.tokens`와 같은 순서의 마지막 요청 시각.
    pub last_seen: Vec<Option<i64>>,
    pub jobs: Vec<JobRow>,
    pub logs: Vec<String>,
    /// 공급자별 API 키 설정 여부(`configured: bool`만). 키 원문은 절대 싣지 않는다.
    #[serde(default)]
    pub secrets: SecretsStatus,
    /// 파일 전사 대기열 상태와 과부하 여부.
    #[serde(default)]
    pub queue: QueueStats,
    /// STT 또는 LLM 경로에 클라우드 공급자가 포함됐는지 여부(고지 표시용).
    #[serde(default)]
    pub cloud_enabled: bool,
    /// 외부 전송 여부와 로컬 전용 헤더 지원 상태.
    #[serde(default)]
    pub egress: EgressStatus,
    /// 마스킹된 커스텀 HTTP 헤더 뷰. 공개 `weft-{{session_id}}` 템플릿 외 임의 값은 비워 둔다.
    #[serde(default)]
    pub custom_llm_header_views: Vec<CustomHeaderView>,
}

/// 관리 화면(`Snapshot`)에 싣는 커스텀 HTTP 헤더 요약. 임의 값 원문은 절대 포함하지 않는다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomHeaderView {
    pub name: String,
    /// 공개 `weft-{{session_id}}` 템플릿일 때만 원문을 싣고, 그 외는 빈 문자열이다.
    #[serde(default)]
    pub public_value: String,
    /// 저장된 값이 비어 있지 않은지 여부.
    #[serde(default)]
    pub configured: bool,
    /// 저장된 값에 `{{session_id}}` 치환 토큰이 들어 있는지 여부.
    #[serde(default)]
    pub has_session_placeholder: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    pub note: String,
    pub size: u64,
    pub role: Option<Role>,
    #[serde(default)]
    pub group: ModelGroup,
    #[serde(default)]
    pub option_key: Option<String>,
    #[serde(default)]
    pub runtime_kind: RuntimeKind,
    pub installed: bool,
}

/// 전사 내용은 싣지 않는다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRow {
    pub id: String,
    pub status: Status,
    pub progress: f32,
    pub created_at: i64,
    pub error: Option<String>,
}

impl Service {
    pub fn snapshot(&self) -> Snapshot {
        let mut config = self.store.get();
        let dir = &self.store.dir;
        let last_seen = self.last_seen.lock().unwrap();
        let listen_error = self.listen_error.lock().unwrap().clone();
        let stt = self.role_status(Role::Stt);
        let llm = self.role_status(Role::Llm);
        let roles = [("전사", &stt), ("요약", &llm)];
        let preferred_runtime = config.runtime.as_deref();
        let queue = self.queue.stats(&config);
        let cloud_enabled = config.has_cloud();
        let egress = config.egress_status();
        let custom_llm_header_views = custom_header_views(&config.custom_llm_headers);
        redact_custom_headers(&mut config.custom_llm_headers);
        let (diarization_ready, diarization_detail) = diarization_status(dir, &config);
        Snapshot {
            version: VERSION.into(),
            build: BUILD.into(),
            health: Health::of(&config, listen_error.as_deref(), roles),
            listen_error,
            runtime: models::llama_server(dir, preferred_runtime).map(|p| p.display().to_string()),
            active_runtime: models::active_runtime_id(dir, preferred_runtime).map(str::to_owned),
            active_sherpa_runtime: models::active_sherpa_runtime_id(dir).map(str::to_owned),
            diarization_ready,
            diarization_detail,
            stt_level: stt.level(),
            llm_level: llm.level(),
            stt,
            llm,
            live: self.live.load(Ordering::Relaxed),
            models: CATALOG
                .iter()
                .map(|m| ModelRow {
                    id: m.id.into(),
                    name: m.name.into(),
                    family: m.family.into(),
                    note: m.note.into(),
                    size: m.size(),
                    role: m.role,
                    group: m.group,
                    option_key: m.option_key.map(str::to_owned),
                    runtime_kind: m.runtime_kind,
                    installed: m.installed(dir),
                })
                .collect(),
            download: self.downloads.progress(),
            last_seen: config
                .tokens
                .iter()
                .map(|t| last_seen.get(&t.hash).copied())
                .collect(),
            jobs: self
                .queue
                .list()
                .into_iter()
                .map(|j| JobRow {
                    id: j.id,
                    status: j.status,
                    progress: j.progress,
                    created_at: j.created_at,
                    error: j.error.map(|e| e.code),
                })
                .collect(),
            logs: logs::recent(),
            secrets: self.store.secrets_status(),
            queue,
            cloud_enabled,
            egress,
            custom_llm_header_views,
            config,
        }
    }

    pub fn execute(self: &Arc<Self>, command: Command) -> Reply {
        let mut token = None;
        let result = match command {
            Command::Status => Ok(()),
            Command::Listen(addr) => self.reach(|c| c.listen = addr),
            Command::Users(users) => self.reach(|c| {
                c.web &= !users.is_empty();
                c.users = users;
            }),
            Command::Web(on) => self.reach(|c| c.web = on),
            Command::Download(id) => self.download(&id),
            Command::CancelDownload => {
                self.downloads.cancel();
                Ok(())
            }
            Command::ToggleModel(id) => self.toggle(&id),
            Command::IssueToken(name) => self.store.issue_token(&name).map(|t| token = Some(t)),
            Command::RevokeToken(hash) => self.store.revoke_token(&hash),
            Command::RemoveJob(id) => self.queue.remove(&id),
            Command::SetSttRouting {
                primary,
                fallbacks,
                gemini_model,
                deepgram_model,
            } => {
                let mut chain = dedup_chain(primary, &fallbacks);
                chain.remove(0);
                self.store.update(|c| {
                    c.stt_primary = primary;
                    c.stt_fallbacks = chain;
                    c.gemini_stt_model = normalize_optional(gemini_model);
                    c.deepgram_model = normalize_optional(deepgram_model);
                })
            }
            Command::SetLlmRouting {
                primary,
                fallbacks,
                openai_model,
                gemini_model,
                anthropic_model,
                custom_url,
                custom_model,
                custom_headers,
                acp_model,
            } => {
                let custom_url = normalize_optional(custom_url);
                if let Some(url) = &custom_url
                    && !(url.starts_with("http://") || url.starts_with("https://"))
                {
                    Err(io::Error::other(
                        "Custom LLM 주소는 http:// 또는 https://로 시작해야 합니다",
                    ))
                } else if let Some(Err(reason)) =
                    custom_headers.as_deref().map(validate_custom_headers)
                {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        custom_header_error_message(reason),
                    ))
                } else {
                    let mut chain = dedup_chain(primary, &fallbacks);
                    chain.remove(0);
                    self.store.update(|c| {
                        c.llm_primary = primary;
                        c.llm_fallbacks = chain;
                        c.openai_model = normalize_optional(openai_model);
                        c.gemini_llm_model = normalize_optional(gemini_model);
                        c.anthropic_model = normalize_optional(anthropic_model);
                        c.custom_llm_url = custom_url;
                        c.custom_llm_model = normalize_optional(custom_model);
                        if let Some(headers) = custom_headers {
                            c.custom_llm_headers =
                                merge_custom_headers(&c.custom_llm_headers, headers);
                        }
                        c.acp_model = normalize_optional(acp_model);
                    })
                }
            }
            Command::SetOverloadLimits {
                max_queued_jobs,
                max_pending_audio_minutes,
            } => self.store.update(|c| {
                c.max_queued_jobs = max_queued_jobs.filter(|&n| n > 0);
                c.max_pending_audio_minutes = max_pending_audio_minutes.filter(|&m| m > 0);
            }),
            Command::SetSecret { key, value } => self.store.set_secret(key, value.as_deref()),
            Command::SetModelOptions { options } => self
                .store
                .update(|c| c.model_options = options.normalized()),
            Command::SetDiarizationConfig {
                enabled,
                embedding_model,
                threshold,
                max_speakers,
                threads,
            } => self.store.update(|c| {
                c.diarization_enabled = enabled;
                c.diarization_embedding_model =
                    normalize_diarization_embedding(&embedding_model).to_owned();
                c.diarization_threshold = threshold;
                c.diarization_max_speakers = max_speakers;
                c.diarization_threads = threads;
            }),
        };
        Reply {
            snapshot: Some(self.snapshot()),
            token,
            error: result.err().map(|e| e.to_string()),
        }
    }

    /// 사용자 확인을 켠 채 다른 기기에 여는 조합은 모든 요청을 막으므로 저장하지 않는다.
    fn reach(&self, change: impl FnOnce(&mut Config)) -> io::Result<()> {
        let mut next = self.store.get();
        change(&mut next);
        if !next.users.is_empty() && !next.listen.ip().is_loopback() {
            return Err(io::Error::other(
                "Tailscale 사용자를 확인하려면 주소가 127.0.0.1이어야 합니다",
            ));
        }
        if next.web && next.users.is_empty() {
            return Err(io::Error::other("먼저 받아 줄 Tailscale 사용자를 적으세요"));
        }
        self.store.update(|c| {
            c.listen = next.listen;
            c.users = next.users;
            c.web = next.web;
        })
    }

    fn toggle(&self, id: &str) -> io::Result<()> {
        let model = models::find(id).ok_or(io::Error::other("모르는 모델"))?;
        if !model.installed(&self.store.dir) {
            return Err(io::Error::other("먼저 모델을 받으세요"));
        }
        if model.group == ModelGroup::Diarization {
            return self.store.update(|c| match id {
                models::PYANNOTE_ID => c.diarization_enabled = !c.diarization_enabled,
                models::CAMPPLUS_ID => {
                    c.diarization_embedding_model = DIARIZATION_EMBEDDING_CAMPPLUS.into();
                }
                models::TITANET_LARGE_ID => {
                    c.diarization_embedding_model = DIARIZATION_EMBEDDING_TITANET.into();
                }
                _ => {}
            });
        }
        let Some(role) = model.role else {
            if model.runtime_kind == RuntimeKind::LlamaServer {
                return self.store.update(|c| c.runtime = Some(id.into()));
            }
            return Ok(());
        };
        self.store.update(|c| {
            let slot = selected(c, role);
            *slot = if slot.as_deref() == Some(id) {
                None
            } else {
                Some(id.into())
            };
        })
    }

    fn download(self: &Arc<Self>, id: &str) -> io::Result<()> {
        let model = models::find(id).ok_or(io::Error::other("모르는 모델"))?;
        if let Some(agent) = acp::find(id) {
            let todo = agent.missing(&self.store.dir);
            return Err(io::Error::other(todo.unwrap_or("이미 설치됨".into())));
        }
        let cancel = self.downloads.begin(model).ok_or(io::Error::other(
            "다른 것을 받는 중입니다. 끝나거나 취소한 뒤 다시 하세요",
        ))?;
        let service = self.clone();
        thread::spawn(move || {
            if !service.downloads.run(model, &service.store.dir, &cancel) {
                return;
            }
            // 처음 받은 모델이나 llama.cpp 런타임은 바로 쓴다. 이미 고른 것이 있으면 바꾸지 않는다.
            let save = match (model.group, model.role) {
                (_, Some(role)) => service.store.update(|c| {
                    selected(c, role).get_or_insert_with(|| model.id.into());
                }),
                (ModelGroup::Runtime, None) if model.runtime_kind == RuntimeKind::LlamaServer => {
                    service.store.update(|c| {
                        c.runtime.get_or_insert_with(|| model.id.into());
                    })
                }
                _ => Ok(()),
            };
            if let Err(e) = save {
                log::error!("event=config_save_failed error=\"{e}\"");
            }
        });
        Ok(())
    }

    /// 관리 소켓을 연다. 같은 폴더의 다른 서비스가 없다는 것은 잠금 파일로 확인한 뒤다.
    pub fn open_admin(self: &Arc<Self>) -> io::Result<()> {
        let path = self.store.dir.join(SOCKET);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let service = self.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let service = service.clone();
                thread::spawn(move || {
                    let _ = service.answer(stream);
                });
            }
        });
        Ok(())
    }

    fn answer(self: &Arc<Self>, mut stream: UnixStream) -> io::Result<()> {
        for line in BufReader::new(stream.try_clone()?).lines() {
            let reply = match serde_json::from_str(&line?) {
                Ok(command) => self.execute(command),
                Err(e) => Reply {
                    error: Some(format!("서비스가 모르는 명령: {e}")),
                    ..Reply::default()
                },
            };
            writeln!(stream, "{}", serde_json::to_string(&reply)?)?;
        }
        Ok(())
    }
}

const SOCKET: &str = "admin.sock";

fn custom_header_views(headers: &[CustomHeader]) -> Vec<CustomHeaderView> {
    headers
        .iter()
        .map(|h| {
            let is_public = h.value == OPENCODE_GO_SESSION_VALUE;
            CustomHeaderView {
                name: h.name.clone(),
                public_value: if is_public {
                    h.value.clone()
                } else {
                    String::new()
                },
                configured: !h.value.is_empty(),
                has_session_placeholder: h.value.contains(SESSION_ID_PLACEHOLDER),
            }
        })
        .collect()
}

fn redact_custom_headers(headers: &mut [CustomHeader]) {
    for header in headers {
        if header.value != OPENCODE_GO_SESSION_VALUE {
            header.value.clear();
        }
    }
}

/// 이름이 같은 기존 헤더(대소문자 무시)를 순서대로 짝지어 `value`가 비어 있을 때만 기존 값을 보존한다.
fn merge_custom_headers(
    existing: &[CustomHeader],
    incoming: Vec<CustomHeader>,
) -> Vec<CustomHeader> {
    let mut used = vec![false; existing.len()];
    incoming
        .into_iter()
        .map(|mut header| {
            if let Some(idx) = existing
                .iter()
                .enumerate()
                .position(|(i, old)| !used[i] && old.name.eq_ignore_ascii_case(&header.name))
            {
                used[idx] = true;
                if header.value.is_empty() {
                    header.value = existing[idx].value.clone();
                }
            }
            header
        })
        .collect()
}

fn diarization_status(dir: &Path, config: &Config) -> (bool, String) {
    if !config.diarization_enabled {
        return (false, "꺼짐 (전사 결과는 단일 화자로 저장)".into());
    }
    if models::sherpa_bin(dir, "sherpa-onnx-offline-speaker-diarization").is_none() {
        return (false, "sherpa-onnx v2.0.4 런타임이 필요합니다".into());
    }
    if models::diarization_paths(dir, &config.diarization_embedding_model).is_none() {
        return (false, "pyannote와 선택 임베딩 모델을 내려받으세요".into());
    }
    (
        true,
        format!("준비됨 (임베딩 {})", config.diarization_embedding_model),
    )
}

fn selected(config: &mut Config, role: Role) -> &mut Option<String> {
    match role {
        Role::Stt => &mut config.stt_model,
        Role::Llm => &mut config.llm_model,
    }
}

/// 요청마다 새로 연결한다. 서비스가 다시 떠도 따로 이을 것이 없다.
pub fn request(dir: &Path, command: &Command) -> io::Result<Reply> {
    let mut stream = UnixStream::connect(dir.join(SOCKET))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    writeln!(stream, "{}", serde_json::to_string(command)?)?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_names_the_first_thing_to_fix() {
        let role = |model: Option<&str>, ready, detail: &str| RoleStatus {
            model: model.map(str::to_owned),
            ready,
            detail: detail.into(),
        };
        let off = role(None, false, "모델을 고르지 않음");
        let ready = role(Some("a"), true, "준비됨");
        let broken = role(Some("b"), false, "모델을 내려받지 않음");
        let failed = role(Some("b"), true, "마지막 요청 실패: 시간 초과");
        let loading = role(Some("b"), false, "모델을 올리는 중");
        let mut config = Config::default();
        let of = |config: &Config, error, stt, llm| {
            Health::of(config, error, [("전사", stt), ("요약", llm)])
        };
        assert_eq!(of(&config, None, &off, &off).level, Level::Warn);
        assert!(of(&config, None, &ready, &off).text.contains("토큰"));
        config.tokens.push(crate::config::Token {
            name: "폰".into(),
            hash: "h".into(),
            created_at: 0,
        });
        assert_eq!(of(&config, None, &ready, &off).level, Level::Ok);
        assert_eq!(of(&config, None, &loading, &ready).level, Level::Busy);
        for bad in [&broken, &failed] {
            let health = of(&config, None, &loading, bad);
            assert_eq!(health.level, Level::Warn);
            assert!(health.text.starts_with("요약: "));
        }
        let closed = of(&config, Some("사용 중"), &ready, &ready);
        assert_eq!(closed.level, Level::Error);
    }

    #[test]
    fn command_debug_redacts_secret_values() {
        let cmd = Command::SetSecret {
            key: SecretKey::Openai,
            value: Some("sk-do-not-print".into()),
        };
        let dbg = format!("{cmd:?}");
        assert!(!dbg.contains("sk-do-not-print"));
        assert!(dbg.contains("configured: true"));
    }

    #[test]
    fn custom_header_views_mask_arbitrary_values_and_merge_preserves_empty() {
        let canary = "super-secret-header-canary";
        let mut headers = vec![
            CustomHeader {
                name: "x-api-token".into(),
                value: canary.into(),
            },
            CustomHeader {
                name: "x-dynamic".into(),
                value: format!("{canary}-{{{{session_id}}}}"),
            },
            CustomHeader {
                name: "x-opencode-session".into(),
                value: OPENCODE_GO_SESSION_VALUE.into(),
            },
        ];
        let views = custom_header_views(&headers);
        assert_eq!(
            views,
            vec![
                CustomHeaderView {
                    name: "x-api-token".into(),
                    public_value: String::new(),
                    configured: true,
                    has_session_placeholder: false,
                },
                CustomHeaderView {
                    name: "x-dynamic".into(),
                    public_value: String::new(),
                    configured: true,
                    has_session_placeholder: true,
                },
                CustomHeaderView {
                    name: "x-opencode-session".into(),
                    public_value: OPENCODE_GO_SESSION_VALUE.into(),
                    configured: true,
                    has_session_placeholder: true,
                },
            ]
        );
        let views_json = serde_json::to_string(&views).unwrap();
        assert!(!views_json.contains(canary));

        let merged = merge_custom_headers(
            &headers,
            vec![
                CustomHeader {
                    name: "X-API-Token".into(),
                    value: String::new(),
                },
                CustomHeader {
                    name: "x-renamed".into(),
                    value: String::new(),
                },
                CustomHeader {
                    name: "x-opencode-session".into(),
                    value: "replaced-val".into(),
                },
            ],
        );
        assert_eq!(
            merged,
            vec![
                CustomHeader {
                    name: "X-API-Token".into(),
                    value: canary.into(),
                },
                CustomHeader {
                    name: "x-renamed".into(),
                    value: String::new(),
                },
                CustomHeader {
                    name: "x-opencode-session".into(),
                    value: "replaced-val".into(),
                },
            ]
        );

        redact_custom_headers(&mut headers);
        assert_eq!(headers[0].value, "");
        assert_eq!(headers[1].value, "");
        assert_eq!(headers[2].value, OPENCODE_GO_SESSION_VALUE);
    }

    #[test]
    fn diarization_status_reports_missing_runtime_or_models_safely() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();
        let (ready, detail) = diarization_status(dir.path(), &cfg);
        assert!(!ready);
        assert!(detail.contains("sherpa-onnx"));

        cfg.diarization_enabled = false;
        let (ready, detail) = diarization_status(dir.path(), &cfg);
        assert!(!ready);
        assert!(detail.contains("꺼짐"));
    }
}
