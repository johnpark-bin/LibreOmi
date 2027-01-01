//! 코어를 Kotlin과 Swift에 내보인다. 타입 변환과 스레드 경계만 둔다.
//!
//! 함수는 모두 동기다. 화면 스레드에서 부르지 않는다. 플랫폼이 구현하는 인터페이스는 코어의 작업
//! 스레드에서 불리고, `EventListener` 안에서는 코어를 부르지 않는다.

mod on_device;
mod platform;
mod types;

use std::{net::IpAddr, path::Path, sync::Arc};

use weft_core::{
    capture::{CaptureEvent, Channel, link_line},
    device,
    engine::{self, Engine, now_ms},
    mcp::{self, Mcp},
    model::new_id,
    protocol,
    sdcard::Pending,
    settings::{self, Usage},
    store,
};

pub use on_device::*;
pub use platform::*;
pub use types::*;

uniffi::setup_scaffolding!();

#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// 플랫폼 신뢰 저장소(예: Android `AndroidCAStore`)에서 읽은 추가 루트 CA DER 목록을 코어 TLS에 등록한다.
#[uniffi::export]
pub fn set_extra_ca_ders(certs: Vec<Vec<u8>>) {
    weft_core::backend::tls::set_platform_extra_ca_ders(certs);
}

/// 코어가 쓰는 GATT 상수. 플랫폼은 이 값만 쓰고 따로 적지 않는다.
#[uniffi::export]
pub fn gatt() -> Gatt {
    Gatt {
        omi_service: protocol::OMI_SERVICE.into(),
        audio_data: protocol::AUDIO_DATA.into(),
        audio_codec: protocol::AUDIO_CODEC.into(),
        settings_service: protocol::SETTINGS_SERVICE.into(),
        led_dim: protocol::LED_DIM.into(),
        mic_gain: protocol::MIC_GAIN.into(),
        speaker_service: protocol::SPEAKER_SERVICE.into(),
        speaker_data: protocol::SPEAKER_DATA.into(),
        button_service: protocol::BUTTON_SERVICE.into(),
        button_trigger: protocol::BUTTON_TRIGGER.into(),
        storage_service: protocol::STORAGE_SERVICE.into(),
        storage_data: protocol::STORAGE_DATA.into(),
        storage_control: protocol::STORAGE_CONTROL.into(),
        time_sync: protocol::TIME_SYNC.into(),
        battery_service: protocol::BATTERY_SERVICE.into(),
        battery_level: protocol::BATTERY_LEVEL.into(),
        device_info_service: protocol::DEVICE_INFO_SERVICE.into(),
        model_number: protocol::MODEL_NUMBER.into(),
        firmware_revision: protocol::FIRMWARE_REVISION.into(),
        hardware_revision: protocol::HARDWARE_REVISION.into(),
        manufacturer_name: protocol::MANUFACTURER_NAME.into(),
        minimum_mtu: protocol::MINIMUM_USABLE_MTU,
    }
}

#[uniffi::export]
pub fn decode_device_info(raw: Vec<u8>) -> String {
    protocol::decode_device_info(&raw)
}

/// BLE 세션 캡처 파일의 한 줄(줄바꿈 없음). `channel`은 `audio`, `button`, `battery`, `storage`.
/// 모르는 채널이면 `None`.
#[uniffi::export]
pub fn capture_line(at_ms: u64, channel: &str, bytes: Vec<u8>) -> Option<String> {
    let channel = match channel {
        "audio" => Channel::Audio,
        "button" => Channel::Button,
        "battery" => Channel::Battery,
        "storage" => Channel::Storage,
        _ => return None,
    };
    let event = CaptureEvent {
        at_ms,
        channel,
        bytes,
    };
    Some(event.to_line())
}

/// 캡처에 남기는 연결 상태 한 줄. `mtu`가 있으면 연결됨, 없으면 끊김이다.
#[uniffi::export]
pub fn capture_link_line(at_ms: u64, mtu: Option<u32>, codec: Option<u8>) -> String {
    link_line(at_ms, mtu, codec)
}

/// 옮기지 않고 기기의 저장소를 비우는 명령. 쓰고 나서 `sd_cleared`를 부른다.
#[uniffi::export]
pub fn sd_clear_command(ring: bool) -> Vec<u8> {
    Pending::clear_command(ring)
}

/// 저장소 제어 특성과 코덱 특성의 값으로 옮길 녹음이 있는지 본다.
#[uniffi::export]
pub fn sd_pending(list: Vec<u8>, codec: Option<u8>) -> Result<SdPending, CoreError> {
    Ok(Engine::sd_pending(&list, codec)?.into())
}

/// 같은 두 값으로 기기 저장소의 용량을 본다. 저장소가 없거나 코덱을 모르면 `None`.
#[uniffi::export]
pub fn device_storage(list: Vec<u8>, codec: Option<u8>) -> Option<DeviceStorage> {
    device::DeviceStorage::parse(&list, codec)
}

/// 경로 틀을 검사하고 지금 시작한 대화가 놓일 예시 경로를 돌려준다. 빈 틀은 기본값이다. `title`은
/// 예시에 쓸 제목이고 날짜 노트면 보지 않는다.
#[uniffi::export]
pub fn preview_path_rule(
    kind: PathRuleKind,
    rule: &str,
    title: &str,
) -> Result<String, PathRuleError> {
    engine::preview_path_rule(kind, rule, title)
}

#[uniffi::export]
pub fn default_path_rule(kind: PathRuleKind) -> String {
    kind.default_rule().to_owned()
}

/// 가져오기 전에 파일에 든 건수를 본다.
#[uniffi::export]
pub fn inspect_backup(json: &str) -> Result<BackupCounts, CoreError> {
    Ok(weft_core::backup::inspect(json)?)
}

#[uniffi::export]
pub fn backup_file_name() -> String {
    weft_core::backup::file_name(now_ms())
}

/// Custom LLM 추가 HTTP 헤더를 검증한다. 오류 메시지에 값 원문을 넣지 않는다.
#[uniffi::export]
pub fn validate_custom_header(name: &str, value: &str) -> Result<(), CoreError> {
    settings::validate_custom_header(name, value).map_err(|reason| CoreError::Backend {
        kind: FailureKind::Permanent,
        reason: reason.to_owned(),
    })
}

/// OpenCode Go 원클릭 프리셋(베이스 URL 및 세션 ID 헤더 템플릿).
#[uniffi::export]
pub fn opencode_go_preset() -> OpenCodeGoPreset {
    let header = settings::opencode_go_header();
    OpenCodeGoPreset {
        base_url: settings::OPENCODE_GO_BASE_URL.to_owned(),
        header_name: header.name,
        header_value: header.value,
    }
}

/// 원문 안에서 공백 구분 검색어 토큰의 병합된 매칭 범위(바이트·UTF-16)를 돌려준다.
#[uniffi::export]
pub fn search_match_ranges(text: &str, query: &str) -> Vec<SearchMatchRange> {
    weft_core::search::find_matches(text, query)
        .into_iter()
        .map(Into::into)
        .collect()
}

/// 여러 텍스트(제목, 요약, 전사 조각, 마커 등) 안의 전체 매칭 건수를 돌려준다.
#[uniffi::export]
pub fn search_count(texts: Vec<String>, query: &str) -> u32 {
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    u32::try_from(weft_core::search::count_matches(&refs, query)).unwrap_or(u32::MAX)
}

/// 목록 카드용 단일 줄 검색 스니펫과 스니펫 내부 매칭 범위를 만든다.
#[uniffi::export]
pub fn conversation_search_snippet(text: &str, query: &str, max_chars: u32) -> SearchSnippet {
    weft_core::search::make_snippet(text, query, max_chars as usize).into()
}

#[derive(uniffi::Object)]
pub struct Core {
    engine: Engine,
    mcp: Mcp,
    post_diarizer: on_device::PostDiarizerSlot,
}

#[uniffi::export]
impl Core {
    /// `dir`은 앱 전용 폴더다. 앱에서 하나만 만든다.
    #[uniffi::constructor]
    pub fn open(
        dir: &str,
        secrets: Arc<dyn SecretStore>,
        vault: Arc<dyn VaultFolder>,
        on_device: Arc<dyn OnDevice>,
        listener: Arc<dyn EventListener>,
        log: Arc<dyn LogSink>,
    ) -> Result<Self, CoreError> {
        platform::install_log(log);
        let dir = Path::new(dir);
        let mcp = Mcp::new(
            dir.join(store::FILE_NAME),
            platform::mcp_secrets(secrets.clone()),
        );
        let post_diarizer: on_device::PostDiarizerSlot = Arc::new(std::sync::Mutex::new(None));
        let platform = platform::adapt(secrets, vault, on_device, listener, post_diarizer.clone());
        Ok(Self {
            engine: Engine::open(dir, platform)?,
            mcp,
            post_diarizer,
        })
    }

    // --- 세션 ---

    /// `codec`은 기기의 코덱 특성 값이다. 폰 마이크면 `None`.
    pub fn start(&self, source: Source, codec: Option<u8>) -> Result<(), CoreError> {
        Ok(self.engine.start(source, codec)?)
    }

    pub fn stop(&self) {
        self.engine.stop();
    }

    pub fn save_now(&self) -> Result<bool, CoreError> {
        Ok(self.engine.save_now()?)
    }

    pub fn session(&self) -> SessionSnapshot {
        self.engine.snapshot()
    }

    /// 버튼 특성의 알림 그대로.
    pub fn on_button(&self, raw: Vec<u8>) {
        self.engine.button(&raw);
    }

    /// 오디오 특성의 알림 그대로.
    pub fn on_audio_packet(&self, raw: Vec<u8>) {
        self.engine.audio_packet(&raw);
    }

    /// 폰 마이크의 16 kHz 모노 PCM16 리틀엔디언.
    pub fn on_mic_pcm(&self, pcm: Vec<u8>) {
        self.engine.mic_pcm(&pcm);
    }

    /// 오디오 시험을 시작한다. 세션이 없어도 들어오는 소리를 모은다. 시험하는 동안은 전사하지 않는다.
    pub fn audio_test_start(&self, source: Source) {
        self.engine.audio_test_start(source);
    }

    /// 모은 소리(최대 30초)를 WAV로 돌려준다.
    pub fn audio_test_stop(&self) -> Result<Vec<u8>, CoreError> {
        let pcm = weft_core::audio::pcm_to_bytes(&self.engine.audio_test_stop()?);
        Ok([&weft_core::audio::wav_header(pcm.len() as u32)[..], &pcm].concat())
    }

    /// 화면에서 보낸 질문. 답은 채팅에 저장되고 `Answer`나 `AnswerFailed`로 알린다.
    pub fn ask(&self, question: &str) -> Result<(), CoreError> {
        Ok(self.engine.ask(question)?)
    }

    // --- 데이터 ---

    /// 새것부터. `query`가 비어 있으면 전부.
    pub fn conversations(
        &self,
        query: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<ConversationSummary>, CoreError> {
        Ok(self
            .engine
            .with_store(|s| s.conversations(query, limit, offset))?)
    }

    pub fn conversation(&self, id: &str) -> Result<Option<Conversation>, CoreError> {
        Ok(self.engine.with_store(|s| s.conversation(id))?)
    }

    pub fn delete_conversation(&self, id: &str) -> Result<(), CoreError> {
        Ok(self.engine.delete_conversation(id)?)
    }

    /// 제목과 요약만 바꾼다. 기다리던 요약은 취소한다.
    pub fn edit_conversation(&self, id: &str, title: &str, summary: &str) -> Result<(), CoreError> {
        Ok(self
            .engine
            .edit_conversation(id, title.trim(), summary.trim())?)
    }

    /// 토막 표시를 바꾸고 노트를 맞춘다. 거짓으로 바꾼 대화는 다시 요약해도 토막이 되지 않는다.
    pub fn set_fragment(&self, id: &str, fragment: bool) -> Result<(), CoreError> {
        Ok(self.engine.set_fragment(id, fragment)?)
    }

    /// 지금 설정으로 다시 요약한다. 고친 제목과 요약도 새 결과로 바뀐다.
    pub fn reprocess_conversation(&self, id: &str) -> Result<(), CoreError> {
        Ok(self.engine.reprocess(id)?)
    }

    /// 기존 대화의 전사 조각에 현재 교정 규칙을 다시 적용한다. 바뀐 조각 수를 돌려준다.
    pub fn apply_replacements_to_conversation(&self, id: &str) -> Result<u32, CoreError> {
        Ok(self.engine.apply_replacements_to_conversation(id)? as u32)
    }

    /// 요약이 제안한 전사 교정 후보 목록.
    pub fn correction_suggestions(&self, id: &str) -> Result<Vec<CorrectionSuggestion>, CoreError> {
        Ok(self.engine.correction_suggestions(id)?)
    }

    /// 교정 제안을 규칙에 추가 저장하고 해당 대화에 즉시 재적용한 뒤 제안을 제거한다.
    pub fn accept_correction_suggestion(
        &self,
        id: &str,
        from: &str,
        to: &str,
    ) -> Result<u32, CoreError> {
        Ok(self.engine.accept_correction_suggestion(id, from, to)? as u32)
    }

    /// 교정 제안만 제거하고 규칙에는 추가하지 않는다.
    pub fn dismiss_correction_suggestion(&self, id: &str, from: &str) -> Result<(), CoreError> {
        Ok(self.engine.dismiss_correction_suggestion(id, from)?)
    }

    pub fn memories(&self) -> Result<Vec<Memory>, CoreError> {
        Ok(self.engine.with_store(|s| s.memories())?)
    }

    /// `id`가 없으면 새로 만든다. `conversation_id`는 새 메모리를 뽑은 대화다.
    pub fn save_memory(
        &self,
        id: Option<String>,
        content: &str,
        conversation_id: Option<String>,
    ) -> Result<(), CoreError> {
        Ok(self.engine.edit(Topic::Memories, |s| match &id {
            Some(id) => s.update_memory(id, content),
            None => s.save_memory(&Memory {
                id: new_id(),
                content: content.into(),
                category: "manual".into(),
                created_at: now_ms(),
                source_conversation_id: conversation_id.clone(),
            }),
        })?)
    }

    pub fn delete_memory(&self, id: &str) -> Result<(), CoreError> {
        Ok(self.engine.edit(Topic::Memories, |s| s.delete_memory(id))?)
    }

    pub fn tasks(&self) -> Result<Vec<Task>, CoreError> {
        Ok(self.engine.with_store(|s| s.tasks())?)
    }

    /// `id`가 없으면 새로 만든다. 있으면 제목, 설명, 기한만 바꾼다.
    pub fn save_task(
        &self,
        id: Option<String>,
        title: &str,
        description: Option<String>,
        due_date: Option<i64>,
    ) -> Result<(), CoreError> {
        Ok(self.engine.edit(Topic::Tasks, |s| {
            let existing = match &id {
                Some(id) => s.task(id)?,
                None => None,
            };
            let task = match existing {
                Some(task) => Task {
                    title: title.into(),
                    description,
                    due_date,
                    ..task
                },
                // 고치는 사이 지워진 태스크를 되살리지 않는다.
                None if id.is_some() => return Ok(()),
                None => Task {
                    id: new_id(),
                    title: title.into(),
                    description,
                    due_date,
                    created_at: now_ms(),
                    source_conversation_id: None,
                    is_completed: false,
                    notification_id: s.next_notification_id()?,
                },
            };
            s.save_task(&task)
        })?)
    }

    pub fn set_task_completed(&self, id: &str, completed: bool) -> Result<(), CoreError> {
        Ok(self
            .engine
            .edit(Topic::Tasks, |s| s.set_task_completed(id, completed))?)
    }

    pub fn delete_task(&self, id: &str) -> Result<(), CoreError> {
        Ok(self.engine.edit(Topic::Tasks, |s| s.delete_task(id))?)
    }

    /// 최근 `limit`건을 오래된 것부터.
    pub fn chat(&self, limit: u32) -> Result<Vec<ChatMessage>, CoreError> {
        Ok(self.engine.with_store(|s| s.chat(limit))?)
    }

    pub fn delete_chat_message(&self, id: &str) -> Result<(), CoreError> {
        Ok(self.engine.edit(Topic::Chat, |s| s.delete_chat(id))?)
    }

    pub fn clear_chat(&self) -> Result<(), CoreError> {
        Ok(self.engine.edit(Topic::Chat, |s| s.clear_chat())?)
    }

    pub fn export_backup(&self) -> Result<String, CoreError> {
        Ok(self.engine.export()?)
    }

    pub fn import_backup(&self, json: &str, mode: ImportMode) -> Result<ImportReport, CoreError> {
        Ok(self.engine.import(json, mode)?)
    }

    // --- 설정, 사용량, 대기열 ---

    pub fn settings(&self) -> Result<Settings, CoreError> {
        Ok(self.engine.settings()?.into())
    }

    /// 경로 틀이 잘못되면 `Backend`(`Permanent`)이고 아무것도 저장하지 않는다. 이유의 종류는
    /// `preview_path_rule`이 준다.
    pub fn save_settings(&self, settings: Settings) -> Result<(), CoreError> {
        Ok(self.engine.save_settings(&settings.into())?)
    }

    /// 저장한 기기에서 마지막으로 읽은 값. 없으면 `None`.
    pub fn device_status(&self) -> Result<Option<DeviceStatus>, CoreError> {
        Ok(self.engine.device_status()?)
    }

    /// 지금 저장한 기기의 값으로 남긴다.
    pub fn save_device_status(&self, status: DeviceStatus) -> Result<(), CoreError> {
        Ok(self.engine.save_device_status(status)?)
    }

    /// 값은 돌려주지 않는다. 화면에 다시 보일 일이 없다.
    pub fn has_secret(&self, key: SecretKey) -> Result<bool, CoreError> {
        let value = self.engine.secrets().get(key.as_str())?;
        Ok(value.is_some_and(|v| !v.is_empty()))
    }

    /// 빈 값이면 지운다. 멈춰 있던 작업을 다시 시작한다.
    pub fn set_secret(&self, key: SecretKey, value: &str) -> Result<(), CoreError> {
        let value = value.trim();
        self.engine.secrets().set(key.as_str(), value)?;
        if key == SecretKey::ServerToken {
            self.engine.secrets().set(
                &settings::server_token_key(settings::DEFAULT_SERVER_ID),
                value,
            )?;
        }
        Ok(self.engine.retry_jobs()?)
    }

    /// 자체 서버 프로파일별 토큰 존재 여부. 값은 돌려주지 않는다.
    pub fn has_server_token(&self, id: &str) -> Result<bool, CoreError> {
        let id = id.trim();
        if !settings::is_valid_server_id(id) {
            return Err(CoreError::Backend {
                kind: FailureKind::Permanent,
                reason: "invalid server id".into(),
            });
        }
        let key = settings::server_token_key(id);
        let value = self.engine.secrets().get(&key)?;
        if value.is_some_and(|v| !v.trim().is_empty()) {
            return Ok(true);
        }
        if id == settings::DEFAULT_SERVER_ID
            && self
                .engine
                .settings()?
                .servers
                .iter()
                .any(|s| s.id == settings::DEFAULT_SERVER_ID)
        {
            self.engine.migrate_default_server_token()?;
            let migrated = self.engine.secrets().get(&key)?;
            return Ok(migrated.is_some_and(|v| !v.trim().is_empty()));
        }
        Ok(false)
    }

    /// 자체 서버 프로파일별 토큰을 저장한다. 빈 값이면 지우고 멈춰 있던 작업을 다시 시작한다.
    pub fn set_server_token(&self, id: &str, value: &str) -> Result<(), CoreError> {
        let id = id.trim();
        if !settings::is_valid_server_id(id) {
            return Err(CoreError::Backend {
                kind: FailureKind::Permanent,
                reason: "invalid server id".into(),
            });
        }
        let value = value.trim();
        let key = settings::server_token_key(id);
        self.engine.secrets().set(&key, value)?;
        // 기본 프로파일 토큰을 비울 때 구 키가 되살아나지 않게 함께 지운다.
        if id == settings::DEFAULT_SERVER_ID && value.is_empty() {
            self.engine
                .secrets()
                .set(SecretKey::ServerToken.as_str(), "")?;
        }
        Ok(self.engine.retry_jobs()?)
    }

    pub fn usage(&self) -> Result<UsageReport, CoreError> {
        let settings = self.engine.settings()?;
        let usage = self.engine.with_store(|s| Usage::load(s))?;
        let llm = usage.llm_tokens.iter();
        let stt = usage.stt_seconds.iter();
        Ok(UsageReport {
            cost: usage.cost(&settings),
            stt: stt
                .map(|(model, seconds)| SttUsage {
                    model: model.clone(),
                    seconds: *seconds,
                })
                .collect(),
            llm: llm
                .map(|(model, (input, output))| LlmUsage {
                    model: model.clone(),
                    input_tokens: *input,
                    output_tokens: *output,
                })
                .collect(),
        })
    }

    pub fn reset_usage(&self) -> Result<(), CoreError> {
        Ok(self.engine.with_store(|s| Usage::reset(s))?)
    }

    pub fn jobs(&self) -> Result<Vec<Job>, CoreError> {
        Ok(self.engine.with_store(|s| s.jobs())?)
    }

    /// 대기열 진행률과 예상 남은 시간 스냅샷.
    pub fn queue_progress(&self) -> Result<QueueProgress, CoreError> {
        Ok(self.engine.queue_progress()?)
    }

    /// 아직 전사하지 않은 녹음. `transcribe` 작업의 `target`이 `id`다.
    pub fn recordings(&self) -> Result<Vec<WaitingRecording>, CoreError> {
        let recordings = self.engine.recordings_with_duration()?;
        Ok(recordings
            .into_iter()
            .map(|(r, duration_ms)| WaitingRecording::from_recording(r, duration_ms))
            .collect())
    }

    /// 전사하지 않고 지운다. 되돌릴 수 없다.
    pub fn delete_recording(&self, id: &str) -> Result<(), CoreError> {
        Ok(self.engine.delete_recording(id)?)
    }

    /// 멈춘 작업을 다시 시작한다. 모델을 받은 뒤에도 부른다.
    pub fn retry_jobs(&self) -> Result<(), CoreError> {
        Ok(self.engine.retry_jobs()?)
    }

    /// 코어 내장 TinyASR 모델이 들어 있는 폴더. `None`이거나 빈 문자열이면 해제한다.
    pub fn set_tinyasr_dir(&self, path: Option<String>) {
        let path = path
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .map(std::path::PathBuf::from);
        self.engine.set_tinyasr_dir(path);
    }

    /// 배치 파일 전사(`TinyASR`, `SD 카드`, 스풀 폴백) 종료 후 실행할 공용 화자 구분 콜백을 등록한다.
    pub fn set_post_diarizer(&self, callback: Option<Arc<dyn PostDiarizer>>) {
        let wrapped = callback.map(on_device::wrap_post_diarizer);
        *self.post_diarizer.lock().unwrap_or_else(|e| e.into_inner()) = wrapped.clone();
        self.engine.set_post_diarizer(wrapped);
    }

    pub fn network_available(&self) -> Result<(), CoreError> {
        Ok(self.engine.network_available()?)
    }

    /// 저장한 주소와 토큰으로 1순위 활성 자체 서버에 닿는지 본다.
    pub fn test_server(&self) -> Result<ServerInfo, CoreError> {
        Ok(self.engine.test_server()?)
    }

    /// 지정한 자체 서버 프로파일 1대에 닿는지 본다(Fallback 없음).
    pub fn test_server_profile(&self, id: &str) -> Result<ServerInfo, CoreError> {
        Ok(self.engine.test_server_profile(id)?)
    }

    /// 저장한 설정으로 LLM에 짧은 질문을 보내 키, 주소, 모델이 맞는지 본다.
    pub fn test_llm(&self) -> Result<(), CoreError> {
        Ok(self.engine.test_llm()?)
    }

    /// 지정한 클라우드 LLM 제공자의 키, 주소, 모델, 헤더를 1순위 변경 없이 시험한다.
    pub fn test_cloud_llm(&self, provider: CloudLlm) -> Result<(), CoreError> {
        Ok(self.engine.test_cloud_llm(provider)?)
    }

    /// 클라우드 LLM 제공자가 내놓는 모델 이름. `provider`가 `None`이면 현재 설정된 제공자를 쓴다.
    pub fn list_cloud_llm_models(
        &self,
        provider: Option<CloudLlm>,
    ) -> Result<Vec<String>, CoreError> {
        Ok(self.engine.list_cloud_llm_models(provider)?)
    }

    /// 직접 입력한 LLM 주소가 내놓는 모델 이름.
    pub fn custom_llm_models(&self) -> Result<Vec<String>, CoreError> {
        Ok(self.engine.custom_llm_models()?)
    }

    /// 모든 노트를 다시 쓴다. 사용자가 지운 노트도 다시 만든다.
    pub fn export_notes(&self) -> Result<(), CoreError> {
        Ok(self.engine.export_notes()?)
    }

    /// 자동 삭제 예외(Pin)로 보호된 대화 ID 목록.
    pub fn pinned_conversation_ids(&self) -> Result<Vec<String>, CoreError> {
        Ok(self.engine.pinned_conversation_ids()?)
    }

    /// 대화가 오디오 자동 삭제 예외(Pin)로 보호됐는지 확인한다.
    pub fn is_conversation_pinned(&self, id: String) -> Result<bool, CoreError> {
        Ok(self.engine.is_conversation_pinned(&id)?)
    }

    /// 대화의 오디오 자동 삭제 예외(Pin) 상태를 바꾼다.
    pub fn set_conversation_pinned(&self, id: String, pinned: bool) -> Result<(), CoreError> {
        Ok(self.engine.set_conversation_pinned(&id, pinned)?)
    }

    /// 보존된 대화 원본 오디오 파일 절대 경로(재생 가능 파일이 실제 존재할 때만).
    pub fn retained_audio_path(&self, id: String) -> Result<Option<String>, CoreError> {
        Ok(self
            .engine
            .retained_audio_path(&id)?
            .map(|p| p.display().to_string()))
    }

    /// 보존된 대화 원본 오디오 파일의 경로·실제 WAV 길이·타임라인 앵커 정보.
    pub fn retained_audio_info(&self, id: String) -> Result<Option<RetainedAudioInfo>, CoreError> {
        Ok(self
            .engine
            .retained_audio_info(&id)?
            .map(|info| RetainedAudioInfo {
                path: info.path.display().to_string(),
                duration_ms: info.duration_ms,
                started_at_ms: info.started_at_ms,
                anchors: info.anchors,
                total_samples: info.total_samples,
            }))
    }

    /// 대화에 연결된 보존 원음 파일을 즉시 삭제하고 메타 키를 정리한다.
    pub fn delete_retained_audio(&self, id: String) -> Result<bool, CoreError> {
        Ok(self.engine.delete_retained_audio(&id)?)
    }

    /// 외부 수정으로 멈춘 노트 경고 작업을 파일을 건드리지 않고 일괄 정리한다.
    pub fn resolve_vault_conflicts_skip(&self) -> Result<u32, CoreError> {
        Ok(self.engine.resolve_vault_conflicts_skip()?)
    }

    /// 외부 수정으로 멈춘 대화 노트 작업을 앱 내용으로 덮어쓰도록 다시 대기열에 넣는다.
    pub fn resolve_vault_conflicts_overwrite(&self) -> Result<u32, CoreError> {
        Ok(self.engine.resolve_vault_conflicts_overwrite()?)
    }

    // --- MCP ---

    /// 폰의 Tailscale 주소에 읽기 전용 MCP 서버를 연다. 주소는 VPN 인터페이스에서 고른 IP다. 이미 그
    /// 주소에 열려 있으면 그대로 두고, 다른 주소면 옮긴다. 켬 여부를 설정에 남기는 일은 앱이 한다.
    pub fn mcp_start(&self, address: &str) -> Result<(), McpFailure> {
        let address: IpAddr = address.parse().map_err(|_| McpFailure::NotTailnet)?;
        self.mcp.start((address, mcp::PORT).into())?;
        Ok(())
    }

    /// 돌아오면 포트가 닫혀 있다.
    pub fn mcp_stop(&self) {
        self.mcp.stop();
    }

    /// 주소가 사라지면 서버가 스스로 꺼질 수 있다. 알리지 않으므로 망이 바뀌거나 화면을 열 때 읽는다.
    pub fn mcp_status(&self) -> Result<McpStatus, CoreError> {
        let status = self.mcp.status()?;
        Ok(McpStatus {
            url: status.url(),
            has_token: status.has_token,
        })
    }

    /// 새 토큰. 다시 볼 수 없고, 앞의 토큰은 바로 쓸 수 없게 된다.
    pub fn mcp_issue_token(&self) -> Result<String, CoreError> {
        Ok(self.mcp.issue_token()?)
    }

    pub fn mcp_revoke_token(&self) -> Result<(), CoreError> {
        Ok(self.mcp.revoke_token()?)
    }

    // --- SD 카드 ---

    /// 저장소 데이터 특성을 구독한 뒤에 부른다. `SdCommand`로 온 바이트를 그 특성에 쓴다.
    pub fn sd_start(&self, pending: SdPending) -> Result<(), CoreError> {
        Ok(self.engine.sd_start(pending.try_into()?)?)
    }

    pub fn on_sd_packet(&self, raw: Vec<u8>) {
        self.engine.sd_packet(&raw);
    }

    pub fn sd_disconnected(&self) {
        self.engine.sd_disconnected();
    }

    pub fn sd_cancel(&self) {
        self.engine.sd_cancel();
    }

    pub fn sd_cleared(&self, ok: bool) {
        self.engine.sd_cleared(ok);
    }

    /// 하던 일을 멈추고 기다린다. 뒤에는 쓰지 않는다.
    pub fn shutdown(&self) {
        self.mcp.stop();
        self.engine.shutdown();
    }

    // --- 마커, 전사 편집, 화자 이름/병합, 전체 복사, 캘린더 범위 ---

    pub fn add_marker(
        &self,
        conversation_id: &str,
        at_ms: i64,
        kind: MarkerKind,
        note: &str,
    ) -> Result<Marker, CoreError> {
        Ok(self.engine.add_marker(conversation_id, at_ms, kind, note)?)
    }

    pub fn markers_for(&self, conversation_id: &str) -> Result<Vec<Marker>, CoreError> {
        Ok(self.engine.markers_for(conversation_id)?)
    }

    pub fn update_marker(&self, id: i64, kind: MarkerKind, note: &str) -> Result<bool, CoreError> {
        Ok(self.engine.update_marker(id, kind, note)?)
    }

    pub fn delete_marker(&self, id: i64) -> Result<bool, CoreError> {
        Ok(self.engine.delete_marker(id)?)
    }

    pub fn edit_segment_text(
        &self,
        conversation_id: &str,
        index: u32,
        new_text: &str,
    ) -> Result<bool, CoreError> {
        Ok(self
            .engine
            .edit_segment_text(conversation_id, index as usize, new_text)?)
    }

    pub fn restore_segment_raw_text(
        &self,
        conversation_id: &str,
        index: u32,
    ) -> Result<bool, CoreError> {
        Ok(self
            .engine
            .restore_segment_raw_text(conversation_id, index as usize)?)
    }

    pub fn rename_speaker(
        &self,
        conversation_id: &str,
        speaker_id: i64,
        name: &str,
    ) -> Result<bool, CoreError> {
        Ok(self
            .engine
            .rename_speaker(conversation_id, speaker_id, name)?)
    }

    pub fn merge_speakers(
        &self,
        conversation_id: &str,
        from_id: i64,
        into_id: i64,
    ) -> Result<u32, CoreError> {
        Ok(self
            .engine
            .merge_speakers(conversation_id, from_id, into_id)? as u32)
    }

    /// 전체 오디오 화자 구분 결과(`wall_ms` 기준)를 대화 조각에 겹침 매핑·압축하고 수동 화자 이름을 재매핑한다.
    pub fn apply_speaker_turns(
        &self,
        conversation_id: &str,
        turns: Vec<SpeakerTurn>,
    ) -> Result<u32, CoreError> {
        Ok(self.engine.apply_speaker_turns(conversation_id, &turns)? as u32)
    }

    pub fn format_transcript_for_copy(
        &self,
        conversation_id: &str,
        preset: CopyPreset,
        options: CopyOptions,
        tz_offset_minutes: i32,
    ) -> Result<String, CoreError> {
        Ok(self.engine.format_transcript_for_copy(
            conversation_id,
            preset,
            options,
            tz_offset_minutes,
        )?)
    }

    pub fn conversations_in_range(
        &self,
        from_ms: i64,
        until_ms: i64,
    ) -> Result<Vec<ConversationSummary>, CoreError> {
        Ok(self.engine.conversations_in_range(from_ms, until_ms)?)
    }

    pub fn daily_conversation_stats(
        &self,
        from_ms: i64,
        until_ms: i64,
        tz_offset_minutes: i32,
    ) -> Result<Vec<DayBucket>, CoreError> {
        Ok(self
            .engine
            .daily_conversation_stats(from_ms, until_ms, tz_offset_minutes)?)
    }

    // --- 외부 오디오 가져오기, 대화 분할/병합, 전역 화자 이름 사전 (PF-09) ---

    /// 16 kHz 모노 PCM16 WAV 파일을 전사 대기열에 등록하고 녹음 ID를 돌려준다.
    pub fn import_audio_wav(&self, path: &str, started_at: i64) -> Result<String, CoreError> {
        Ok(self.engine.import_audio_wav(Path::new(path), started_at)?)
    }

    /// `at_ms` 기준으로 한 대화를 둘로 나눈다. 새로 만든 대화 ID를 돌려준다.
    pub fn split_conversation(&self, id: &str, at_ms: i64) -> Result<Option<String>, CoreError> {
        Ok(self.engine.split_conversation(id, at_ms)?)
    }

    /// 두 대화를 첫 번째 대화 ID로 합친다.
    pub fn merge_conversations(&self, first_id: &str, second_id: &str) -> Result<bool, CoreError> {
        Ok(self.engine.merge_conversations(first_id, second_id)?)
    }

    pub fn speaker_profiles(&self) -> Result<Vec<SpeakerProfile>, CoreError> {
        Ok(self.engine.speaker_profiles()?)
    }

    pub fn save_speaker_profile(&self, profile: SpeakerProfile) -> Result<(), CoreError> {
        Ok(self.engine.save_speaker_profile(&profile)?)
    }

    pub fn delete_speaker_profile(&self, id: &str) -> Result<bool, CoreError> {
        Ok(self.engine.delete_speaker_profile(id)?)
    }

    pub fn delete_all_speaker_profiles(&self) -> Result<u32, CoreError> {
        Ok(self.engine.delete_all_speaker_profiles()? as u32)
    }
}

/// 화자 구간(`SpeakerTurn`) 목록과 전사 조각의 절대 시각(`start_at`/`end_at`)을 겹침 매핑한다.
#[uniffi::export]
pub fn map_speakers_by_overlap(
    mut segments: Vec<Segment>,
    turns: Vec<SpeakerTurn>,
) -> Vec<Segment> {
    weft_core::diarization::assign_speakers_by_overlap(&mut segments, &turns);
    segments
}

/// 화자 구간(`SpeakerTurn`) 목록과 전사 조각의 상대 시각(`start`/`end`, 초)을 겹침 매핑한다.
#[uniffi::export]
pub fn map_speakers_by_relative_overlap(
    mut segments: Vec<Segment>,
    turns: Vec<SpeakerTurn>,
) -> Vec<Segment> {
    weft_core::diarization::assign_speakers_by_relative_overlap(&mut segments, &turns);
    segments
}

/// 화자 구간(`SpeakerTurn`) 목록을 시간순 첫 등장 순서(`0, 1, 2, …`)로 압축 재정렬한다.
#[uniffi::export]
pub fn compact_speaker_turns(mut turns: Vec<SpeakerTurn>) -> Vec<SpeakerTurn> {
    weft_core::diarization::compact_speaker_turns(&mut turns);
    turns
}

/// 전사 조각의 `speaker_id`를 첫 등장 순서(`0, 1, 2, …`, `is_user`는 `0` 보존)로 압축 재정렬한다.
#[uniffi::export]
pub fn compact_segment_speakers(mut segments: Vec<Segment>) -> Vec<Segment> {
    weft_core::diarization::compact_segment_speakers(&mut segments);
    segments
}

/// 타임라인 앵커로 상대 시각 `SpeakerTurn` 목록을 일시중지 공백에서 분할해 `wall_ms`로 변환하고 압축한다.
#[uniffi::export]
pub fn map_turns_to_wall_ms(
    turns: Vec<SpeakerTurn>,
    anchors: Vec<RetainedAudioAnchor>,
    origin_ms: i64,
) -> Vec<SpeakerTurn> {
    let pairs: Vec<(i64, i64)> = anchors
        .into_iter()
        .map(|a| (a.stream_ms, a.wall_ms))
        .collect();
    weft_core::diarization::map_turns_to_wall_ms(&turns, &pairs, origin_ms)
}

/// 현재 설정과 모델에서 공용 화자 구분을 자동 실행해야 하는지 반환한다.
#[uniffi::export]
pub fn should_run_on_device_diarization(settings: Settings, model_id: &str) -> bool {
    let core_settings: weft_core::settings::Settings = settings.into();
    weft_core::diarization::should_run_on_device_diarization(&core_settings, model_id)
}

/// 화자 구분 임베딩 ID를 정규화한다(`"titanet"` 또는 `"campplus"`).
#[uniffi::export]
pub fn normalize_diarization_embedding(raw: &str) -> String {
    settings::normalize_diarization_embedding(raw).to_owned()
}
