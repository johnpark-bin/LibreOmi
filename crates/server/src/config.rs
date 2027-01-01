//! 설정 파일, 토큰, 비밀 저장소(`secrets.json`).
//! 설정 파일과 비밀 파일은 모두 0600이고 토큰은 해시만, API 키는 `secrets.json`에만 남긴다.

use std::{
    fmt,
    fs::{self, DirBuilder},
    io::{self, ErrorKind},
    net::{Ipv4Addr, SocketAddr},
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    sync::Mutex,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use weft_core::{
    model::new_id,
    settings::{
        CustomHeader, DEFAULT_DIARIZATION_MAX_SPEAKERS, DEFAULT_DIARIZATION_THRESHOLD,
        DIARIZATION_EMBEDDING_CAMPPLUS, OnDeviceModelOptions, Settings,
        clamp_diarization_max_speakers, clamp_diarization_threshold,
        normalize_diarization_embedding, validate_custom_headers,
    },
};

use crate::{acp, now_ms, write_atomic};

/// 전사(STT) 경로 종류.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttProvider {
    #[default]
    Local,
    Gemini,
    Deepgram,
}

impl SttProvider {
    pub fn is_cloud(self) -> bool {
        !matches!(self, Self::Local)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Gemini => "gemini",
            Self::Deepgram => "deepgram",
        }
    }
}

/// 요약(LLM) 경로 종류.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmProvider {
    #[default]
    Local,
    Acp,
    Openai,
    Gemini,
    Anthropic,
    Custom,
}

impl LlmProvider {
    pub fn is_cloud(self) -> bool {
        matches!(
            self,
            Self::Openai | Self::Gemini | Self::Anthropic | Self::Custom
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Acp => "acp",
            Self::Openai => "openai",
            Self::Gemini => "gemini",
            Self::Anthropic => "anthropic",
            Self::Custom => "custom",
        }
    }
}

/// `secrets.json`의 공급자 키 이름.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretKey {
    Gemini,
    Deepgram,
    Openai,
    Anthropic,
    CustomLlm,
}

impl SecretKey {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::Deepgram => "deepgram",
            Self::Openai => "openai",
            Self::Anthropic => "anthropic",
            Self::CustomLlm => "custom_llm",
        }
    }
}

/// API 키 원문. `Debug` 출력은 절대 원문을 찍지 않고 설정 여부만 보인다.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Secrets {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gemini: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deepgram: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openai: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anthropic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_llm: Option<String>,
}

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = self.status();
        f.debug_struct("Secrets")
            .field("gemini", &status.gemini)
            .field("deepgram", &status.deepgram)
            .field("openai", &status.openai)
            .field("anthropic", &status.anthropic)
            .field("custom_llm", &status.custom_llm)
            .finish()
    }
}

impl Secrets {
    fn slot(&self, key: SecretKey) -> &Option<String> {
        match key {
            SecretKey::Gemini => &self.gemini,
            SecretKey::Deepgram => &self.deepgram,
            SecretKey::Openai => &self.openai,
            SecretKey::Anthropic => &self.anthropic,
            SecretKey::CustomLlm => &self.custom_llm,
        }
    }

    fn slot_mut(&mut self, key: SecretKey) -> &mut Option<String> {
        match key {
            SecretKey::Gemini => &mut self.gemini,
            SecretKey::Deepgram => &mut self.deepgram,
            SecretKey::Openai => &mut self.openai,
            SecretKey::Anthropic => &mut self.anthropic,
            SecretKey::CustomLlm => &mut self.custom_llm,
        }
    }

    pub fn get(&self, key: SecretKey) -> Option<String> {
        self.slot(key)
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    }

    pub fn set(&mut self, key: SecretKey, value: Option<&str>) {
        let normalized = value
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        *self.slot_mut(key) = normalized;
    }

    pub fn status(&self) -> SecretsStatus {
        SecretsStatus {
            gemini: self.get(SecretKey::Gemini).is_some(),
            deepgram: self.get(SecretKey::Deepgram).is_some(),
            openai: self.get(SecretKey::Openai).is_some(),
            anthropic: self.get(SecretKey::Anthropic).is_some(),
            custom_llm: self.get(SecretKey::CustomLlm).is_some(),
        }
    }
}

/// `/v1/info`의 선택 `egress` 객체 및 `admin::Snapshot` 외부 전송 상태 요약.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressStatus {
    pub local_only_capable: bool,
    pub stt_uses_external: bool,
    pub llm_uses_external: bool,
    pub llm_uses_acp: bool,
}

/// 관리 화면(`Snapshot`)에 싣는 키 설정 여부. 원문은 절대 포함하지 않는다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretsStatus {
    pub gemini: bool,
    pub deepgram: bool,
    pub openai: bool,
    pub anthropic: bool,
    pub custom_llm: bool,
}

fn default_true() -> bool {
    true
}

fn default_diarization_embedding() -> String {
    DIARIZATION_EMBEDDING_CAMPPLUS.into()
}

fn default_diarization_threshold() -> f32 {
    DEFAULT_DIARIZATION_THRESHOLD
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub listen: SocketAddr,
    pub runtime: Option<String>,
    pub stt_model: Option<String>,
    pub llm_model: Option<String>,
    pub tokens: Vec<Token>,
    /// 받아 줄 Tailscale 로그인. 비어 있으면 토큰만 본다.
    pub users: Vec<String>,
    /// 브라우저 관리 화면을 연다. `users`가 있어야 한다.
    pub web: bool,

    // --- STT 우선순위·클라우드 설정 ---
    pub stt_primary: SttProvider,
    pub stt_fallbacks: Vec<SttProvider>,
    pub gemini_stt_model: Option<String>,
    pub deepgram_model: Option<String>,

    // --- LLM 우선순위·클라우드·ACP 설정 ---
    pub llm_primary: LlmProvider,
    pub llm_fallbacks: Vec<LlmProvider>,
    pub openai_model: Option<String>,
    pub gemini_llm_model: Option<String>,
    pub anthropic_model: Option<String>,
    pub custom_llm_url: Option<String>,
    pub custom_llm_model: Option<String>,
    #[serde(default)]
    pub custom_llm_headers: Vec<CustomHeader>,
    pub acp_model: Option<String>,

    // --- 파일 전사 과부하 상한 (`None` 또는 `Some(0)`은 무제한) ---
    pub max_queued_jobs: Option<u32>,
    pub max_pending_audio_minutes: Option<u32>,

    // --- 온디바이스 모델 카드 하위 종속 설정 및 공용 화자 구분 ---
    #[serde(default)]
    pub model_options: OnDeviceModelOptions,
    #[serde(default = "default_true")]
    pub diarization_enabled: bool,
    #[serde(default = "default_diarization_embedding")]
    pub diarization_embedding_model: String,
    #[serde(default = "default_diarization_threshold")]
    pub diarization_threshold: f32,
    #[serde(default)]
    pub diarization_max_speakers: u8,
    #[serde(default)]
    pub diarization_threads: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub name: String,
    /// 토큰의 SHA-256. 토큰이 244비트 난수라서 느린 해시가 필요 없다.
    pub hash: String,
    pub created_at: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: (Ipv4Addr::LOCALHOST, 7443).into(),
            runtime: None,
            stt_model: None,
            llm_model: None,
            tokens: Vec::new(),
            users: Vec::new(),
            web: false,
            stt_primary: SttProvider::Local,
            stt_fallbacks: Vec::new(),
            gemini_stt_model: None,
            deepgram_model: None,
            llm_primary: LlmProvider::Local,
            llm_fallbacks: Vec::new(),
            openai_model: None,
            gemini_llm_model: None,
            anthropic_model: None,
            custom_llm_url: None,
            custom_llm_model: None,
            custom_llm_headers: Vec::new(),
            acp_model: None,
            max_queued_jobs: None,
            max_pending_audio_minutes: None,
            model_options: OnDeviceModelOptions::default(),
            diarization_enabled: true,
            diarization_embedding_model: default_diarization_embedding(),
            diarization_threshold: DEFAULT_DIARIZATION_THRESHOLD,
            diarization_max_speakers: DEFAULT_DIARIZATION_MAX_SPEAKERS,
            diarization_threads: 0,
        }
    }
}

impl Config {
    /// 온디바이스 모델 하위 설정과 공용 화자 구분 범위를 안전하게 정규화한다.
    pub fn normalize_model_settings(&mut self) {
        self.model_options = self.model_options.normalized();
        self.diarization_embedding_model =
            normalize_diarization_embedding(&self.diarization_embedding_model).to_owned();
        self.diarization_threshold = clamp_diarization_threshold(self.diarization_threshold);
        self.diarization_max_speakers =
            clamp_diarization_max_speakers(self.diarization_max_speakers);
        self.diarization_threads = self.diarization_threads.min(8);
    }

    /// 코어 정책 함수(`should_run_on_device_diarization`)에 넘길 최소 `Settings` 뷰.
    pub fn as_core_diarization_settings(&self) -> Settings {
        Settings {
            model_options: self.model_options.normalized(),
            diarization_enabled: self.diarization_enabled,
            diarization_embedding_model: normalize_diarization_embedding(
                &self.diarization_embedding_model,
            )
            .to_owned(),
            diarization_threshold: clamp_diarization_threshold(self.diarization_threshold),
            diarization_max_speakers: clamp_diarization_max_speakers(self.diarization_max_speakers),
            diarization_threads: self.diarization_threads.min(8),
            ..Settings::default()
        }
    }

    /// 로그인은 `tailscale serve`가 붙인 헤더로 안다. 다른 기기가 곧바로 닿으면 헤더를 지어낼 수 있으므로
    /// 이 컴퓨터에만 연 주소에서만 믿는다.
    pub fn admits(&self, login: Option<&str>) -> bool {
        self.users.is_empty()
            || self.listen.ip().is_loopback()
                && login.is_some_and(|l| self.users.iter().any(|u| u.eq_ignore_ascii_case(l)))
    }

    /// 1순위와 중복을 제거한 STT 실행 체인.
    pub fn stt_chain(&self) -> Vec<SttProvider> {
        dedup_chain(self.stt_primary, &self.stt_fallbacks)
    }

    /// 1순위와 중복을 제거한 LLM 실행 체인.
    /// 구 설정 호환: `llm_primary == Local`이고 `llm_model`이 ACP 에이전트이면 로컬 슬롯이 ACP를 담당한다.
    pub fn llm_chain(&self) -> Vec<LlmProvider> {
        let mut chain = dedup_chain(self.llm_primary, &self.llm_fallbacks);
        if self.llm_model_is_acp() && chain.contains(&LlmProvider::Local) {
            chain.retain(|p| *p != LlmProvider::Acp);
        }
        chain
    }

    pub fn llm_model_is_acp(&self) -> bool {
        self.llm_model
            .as_deref()
            .is_some_and(|id| acp::find(id).is_some())
    }

    /// ACP Fallback·1순위 호출에 쓸 에이전트 ID.
    pub fn effective_acp_model(&self) -> Option<&str> {
        self.acp_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.llm_model
                    .as_deref()
                    .filter(|id| acp::find(id).is_some())
            })
    }

    pub fn has_cloud_stt(&self) -> bool {
        self.stt_chain().into_iter().any(SttProvider::is_cloud)
    }

    pub fn has_cloud_llm(&self) -> bool {
        self.llm_chain().into_iter().any(LlmProvider::is_cloud)
    }

    /// LLM 체인에 ACP 에이전트가 포함돼 있는지(구 설정 `llm_primary == Local && llm_model_is_acp()` 포함).
    pub fn has_acp_llm(&self) -> bool {
        let chain = self.llm_chain();
        chain.contains(&LlmProvider::Acp)
            || (chain.contains(&LlmProvider::Local) && self.llm_model_is_acp())
    }

    pub fn egress_status(&self) -> EgressStatus {
        EgressStatus {
            local_only_capable: true,
            stt_uses_external: self.has_cloud_stt(),
            llm_uses_external: self.has_cloud_llm(),
            llm_uses_acp: self.has_acp_llm(),
        }
    }

    pub fn has_cloud(&self) -> bool {
        self.has_cloud_stt() || self.has_cloud_llm()
    }

    /// 무제한(`None` 또는 `Some(0)`)을 정규화한 `(최대 대기 건수, 최대 대기 오디오 ms)`.
    pub fn overload_limits(&self) -> (Option<usize>, Option<u64>) {
        let jobs = self.max_queued_jobs.filter(|&n| n > 0).map(|n| n as usize);
        let audio_ms = self
            .max_pending_audio_minutes
            .filter(|&m| m > 0)
            .map(|m| u64::from(m).saturating_mul(60_000));
        (jobs, audio_ms)
    }
}

pub fn dedup_chain<T: Copy + Eq>(primary: T, fallbacks: &[T]) -> Vec<T> {
    let mut chain = Vec::with_capacity(1 + fallbacks.len());
    chain.push(primary);
    for &item in fallbacks {
        if !chain.contains(&item) {
            chain.push(item);
        }
    }
    chain
}

pub(crate) fn custom_header_error_message(reason: &'static str) -> &'static str {
    match reason {
        "header name is empty" => "헤더 이름을 입력해야 합니다",
        "header name contains invalid characters" => "헤더 이름에 사용할 수 없는 문자가 있습니다",
        "header name is reserved" => {
            "Authorization, Host, Content-Length, Transfer-Encoding 예약 헤더는 사용할 수 없습니다"
        }
        "header value contains invalid characters" => {
            "헤더 값에 줄바꿈이나 허용되지 않는 문자가 있습니다"
        }
        _ => "커스텀 헤더 형식이 올바르지 않습니다",
    }
}

pub fn normalize_optional(value: Option<String>) -> Option<String> {
    value.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

const SECRETS_FILE: &str = "secrets.json";

pub struct Store {
    pub dir: PathBuf,
    config: Mutex<Config>,
    secrets: Mutex<Secrets>,
}

impl Store {
    /// 읽을 수 없는 설정이나 비밀 파일은 덮어쓰지 않고 오류로 끝낸다.
    /// 토큰이 사라지면 폰을 모두 다시 짝지어야 하고, 비밀 파일이 파손되면 사용자가 확인해야 한다.
    pub fn open(dir: PathBuf) -> io::Result<Self> {
        DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let mut config = match fs::read(dir.join("config.json")) {
            Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
                .map_err(|e| io::Error::new(ErrorKind::InvalidData, format!("config.json: {e}")))?,
            Err(e) if e.kind() == ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(e),
        };
        config.normalize_model_settings();
        let secrets = match fs::read(dir.join(SECRETS_FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| {
                // 파손된 비밀 파일의 일부 원문이 오류 문장에 섞이지 않도록 serde 상세는 버린다.
                io::Error::new(ErrorKind::InvalidData, "secrets.json: unreadable JSON")
            })?,
            Err(e) if e.kind() == ErrorKind::NotFound => Secrets::default(),
            Err(e) => return Err(e),
        };
        Ok(Self {
            dir,
            config: Mutex::new(config),
            secrets: Mutex::new(secrets),
        })
    }

    pub fn get(&self) -> Config {
        self.config.lock().unwrap().clone()
    }

    pub fn update(&self, change: impl FnOnce(&mut Config)) -> io::Result<()> {
        let mut config = self.config.lock().unwrap();
        let mut next = config.clone();
        change(&mut next);
        next.normalize_model_settings();
        validate_custom_headers(&next.custom_llm_headers).map_err(|reason| {
            io::Error::new(ErrorKind::InvalidInput, custom_header_error_message(reason))
        })?;
        write_atomic(
            &self.dir.join("config.json"),
            &serde_json::to_vec_pretty(&next)?,
        )?;
        *config = next;
        Ok(())
    }

    pub fn secret(&self, key: SecretKey) -> Option<String> {
        self.secrets.lock().unwrap().get(key)
    }

    pub fn secrets_status(&self) -> SecretsStatus {
        self.secrets.lock().unwrap().status()
    }

    /// 빈 값이거나 `None`이면 항목을 지운다. 로그에는 키 원문을 절대 남기지 않는다.
    pub fn set_secret(&self, key: SecretKey, value: Option<&str>) -> io::Result<()> {
        let mut secrets = self.secrets.lock().unwrap();
        let mut next = secrets.clone();
        next.set(key, value);
        let configured = next.get(key).is_some();
        write_atomic(
            &self.dir.join(SECRETS_FILE),
            &serde_json::to_vec_pretty(&next)?,
        )?;
        *secrets = next;
        log::info!(
            "event=secret_updated provider={} configured={configured}",
            key.as_str()
        );
        Ok(())
    }

    /// 돌려준 토큰은 다시 볼 수 없다.
    pub fn issue_token(&self, name: &str) -> io::Result<String> {
        let token = random_secret();
        self.update(|c| {
            c.tokens.push(Token {
                name: name.to_owned(),
                hash: hash(&token),
                created_at: now_ms(),
            });
        })?;
        log::info!("event=token_issued");
        Ok(token)
    }

    pub fn revoke_token(&self, hash: &str) -> io::Result<()> {
        self.update(|c| c.tokens.retain(|t| t.hash != hash))?;
        log::info!("event=token_revoked");
        Ok(())
    }

    /// 맞는 토큰의 해시. 어느 토큰에서 어긋났는지 시간으로 드러나지 않게 끝까지 비교한다.
    pub fn authorize(&self, token: &str) -> Option<String> {
        let given = hash(token);
        let config = self.config.lock().unwrap();
        config.tokens.iter().fold(None, |found, t| {
            if bool::from(t.hash.as_bytes().ct_eq(given.as_bytes())) {
                Some(t.hash.clone())
            } else {
                found
            }
        })
    }
}

/// UUID v4 두 개(난수 244비트)를 이은 64자.
pub fn random_secret() -> String {
    format!("{}{}", new_id(), new_id()).replace('-', "")
}

fn hash(token: &str) -> String {
    hex(&Sha256::digest(token))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn token_is_stored_only_as_a_hash_in_a_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let store = Store::open(home.clone()).unwrap();
        assert!(store.get().listen.ip().is_loopback());
        let token = store.issue_token("폰").unwrap();
        let path = home.join("config.json");
        let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&path), mode(&home)), (0o600, 0o700));
        assert!(!fs::read_to_string(&path).unwrap().contains(&token));

        let store = Store::open(home).unwrap();
        let hash = store.authorize(&token).unwrap();
        assert!(store.authorize(&token[1..]).is_none());
        assert!(store.authorize("").is_none());
        store.revoke_token(&hash).unwrap();
        assert!(store.authorize(&token).is_none());
    }

    #[test]
    fn broken_config_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("config.json"), "{").unwrap();
        assert!(Store::open(dir.path().into()).is_err());
        assert_eq!(fs::read(dir.path().join("config.json")).unwrap(), b"{");
    }

    #[test]
    fn secrets_file_is_private_redacted_and_never_leaks_into_config() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let store = Store::open(home.clone()).unwrap();
        let secret = "sk-super-secret-value-12345";
        store.set_secret(SecretKey::Gemini, Some(secret)).unwrap();
        store
            .set_secret(SecretKey::Openai, Some("  oa-secret-67890  "))
            .unwrap();

        let secrets_path = home.join("secrets.json");
        let mode = fs::metadata(&secrets_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(store.secret(SecretKey::Gemini).as_deref(), Some(secret));
        assert_eq!(
            store.secret(SecretKey::Openai).as_deref(),
            Some("oa-secret-67890")
        );
        assert!(store.secret(SecretKey::Deepgram).is_none());

        let status = store.secrets_status();
        assert!(status.gemini && status.openai && !status.deepgram && !status.anthropic);

        let debug_text = format!("{:?}", *store.secrets.lock().unwrap());
        assert!(!debug_text.contains(secret));
        assert!(!debug_text.contains("oa-secret-67890"));

        // config.json에는 키가 들어가지 않는다.
        store
            .update(|c| c.stt_primary = SttProvider::Gemini)
            .unwrap();
        let config_raw = fs::read_to_string(home.join("config.json")).unwrap();
        assert!(!config_raw.contains(secret));

        // 빈 값 저장 시 항목이 제거된다.
        store.set_secret(SecretKey::Gemini, Some("   ")).unwrap();
        assert!(store.secret(SecretKey::Gemini).is_none());
        let raw_secrets = fs::read_to_string(&secrets_path).unwrap();
        assert!(!raw_secrets.contains("gemini"));
        assert!(!raw_secrets.contains(secret));

        let reopened = Store::open(home).unwrap();
        assert!(!reopened.secrets_status().gemini);
        assert!(reopened.secrets_status().openai);
    }

    #[test]
    fn broken_secrets_file_refuses_start_without_overwriting_or_leaking() {
        let dir = tempfile::tempdir().unwrap();
        let raw = r#"{"gemini":"sk-leak-check-xyz"#;
        fs::write(dir.path().join("secrets.json"), raw).unwrap();
        let err = Store::open(dir.path().into()).err().unwrap();
        assert!(!err.to_string().contains("sk-leak-check-xyz"));
        assert_eq!(
            fs::read_to_string(dir.path().join("secrets.json")).unwrap(),
            raw
        );
    }

    #[test]
    fn config_loads_legacy_json_and_normalizes_chains_and_limits() {
        let legacy = r#"{"listen":"127.0.0.1:7443","stt_model":"a","llm_model":"claude-haiku"}"#;
        let cfg: Config = serde_json::from_str(legacy).unwrap();
        assert_eq!(cfg.stt_primary, SttProvider::Local);
        assert!(cfg.stt_fallbacks.is_empty());
        assert_eq!(cfg.llm_primary, LlmProvider::Local);
        assert!(cfg.llm_fallbacks.is_empty());
        assert_eq!(cfg.overload_limits(), (None, None));
        assert!(cfg.llm_model_is_acp());
        assert_eq!(cfg.effective_acp_model(), Some("claude-haiku"));
        assert!(!cfg.has_cloud());

        let mut cfg = cfg;
        cfg.stt_primary = SttProvider::Gemini;
        cfg.stt_fallbacks = vec![SttProvider::Gemini, SttProvider::Local, SttProvider::Local];
        assert_eq!(
            cfg.stt_chain(),
            vec![SttProvider::Gemini, SttProvider::Local]
        );
        assert!(cfg.has_cloud_stt());
        cfg.max_queued_jobs = Some(0);
        cfg.max_pending_audio_minutes = Some(15);
        assert_eq!(cfg.overload_limits(), (None, Some(15 * 60_000)));
    }

    #[test]
    fn egress_status_tracks_cloud_and_acp_in_active_chains() {
        let mut cfg = Config::default();
        assert_eq!(
            cfg.egress_status(),
            EgressStatus {
                local_only_capable: true,
                stt_uses_external: false,
                llm_uses_external: false,
                llm_uses_acp: false,
            }
        );

        // 구 설정: llm_primary=Local + llm_model=claude-haiku
        cfg.llm_model = Some("claude-haiku".into());
        assert!(cfg.has_acp_llm());
        assert_eq!(
            cfg.egress_status(),
            EgressStatus {
                local_only_capable: true,
                stt_uses_external: false,
                llm_uses_external: false,
                llm_uses_acp: true,
            }
        );

        // llm_primary=Openai이고 Local/ACP가 체인에 없으면 구 llm_model은 활성화되지 않는다.
        cfg.llm_primary = LlmProvider::Openai;
        cfg.llm_fallbacks = vec![];
        assert!(!cfg.has_acp_llm());
        assert_eq!(
            cfg.egress_status(),
            EgressStatus {
                local_only_capable: true,
                stt_uses_external: false,
                llm_uses_external: true,
                llm_uses_acp: false,
            }
        );

        // Fallback에 클라우드 STT와 ACP를 추가한 경우
        cfg.stt_fallbacks = vec![SttProvider::Deepgram];
        cfg.llm_fallbacks = vec![LlmProvider::Acp];
        assert_eq!(
            cfg.egress_status(),
            EgressStatus {
                local_only_capable: true,
                stt_uses_external: true,
                llm_uses_external: true,
                llm_uses_acp: true,
            }
        );
    }

    #[test]
    fn custom_llm_headers_default_and_validate_on_update() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        assert!(store.get().custom_llm_headers.is_empty());

        let header = weft_core::settings::opencode_go_header();
        store
            .update(|c| c.custom_llm_headers = vec![header.clone()])
            .unwrap();
        let reopened = Store::open(dir.path().into()).unwrap();
        assert_eq!(reopened.get().custom_llm_headers, vec![header.clone()]);

        let canary = "secret-header-canary";
        for bad in [
            CustomHeader {
                name: "Authorization".into(),
                value: canary.into(),
            },
            CustomHeader {
                name: "X-Bad".into(),
                value: format!("{canary}\r\nX-Evil: 1"),
            },
            CustomHeader {
                name: "".into(),
                value: canary.into(),
            },
        ] {
            let err = reopened
                .update(|c| c.custom_llm_headers = vec![bad])
                .unwrap_err();
            assert!(!err.to_string().contains(canary), "{err}");
        }
        // 거부된 갱신은 기존 설정을 덮어쓰지 않는다.
        assert_eq!(reopened.get().custom_llm_headers, vec![header]);
    }

    #[test]
    fn model_options_and_diarization_default_from_legacy_json_and_normalize() {
        let legacy = r#"{"listen":"127.0.0.1:7443","stt_model":"cohere-transcribe-2.0-q8"}"#;
        let cfg: Config = serde_json::from_str(legacy).unwrap();
        assert!(cfg.diarization_enabled);
        assert_eq!(cfg.diarization_embedding_model, "campplus");
        assert_eq!(cfg.diarization_threshold, 0.5);
        assert_eq!(cfg.diarization_max_speakers, 0);
        assert_eq!(cfg.diarization_threads, 0);
        assert_eq!(cfg.model_options, OnDeviceModelOptions::default());

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        store
            .update(|c| {
                c.model_options.tinyasr.language = "  ko ".into();
                c.model_options.tinyasr.threads = 99;
                c.model_options.qwen_asr.chunk_seconds = 1;
                c.model_options.nemotron.latency_ms = 999;
                c.model_options.llm.context_size = 100;
                c.diarization_enabled = false;
                c.diarization_embedding_model = "TITANET".into();
                c.diarization_threshold = 9.0;
                c.diarization_max_speakers = 99;
                c.diarization_threads = 12;
            })
            .unwrap();
        let got = store.get();
        assert_eq!(got.model_options.tinyasr.language, "ko");
        assert_eq!(got.model_options.tinyasr.threads, 8);
        assert_eq!(got.model_options.qwen_asr.chunk_seconds, 5);
        assert_eq!(got.model_options.nemotron.latency_ms, 560);
        assert_eq!(got.model_options.llm.context_size, 1_024);
        assert!(!got.diarization_enabled);
        assert_eq!(got.diarization_embedding_model, "titanet");
        assert_eq!(got.diarization_threshold, 1.5);
        assert_eq!(got.diarization_max_speakers, 20);
        assert_eq!(got.diarization_threads, 8);

        // 비유한 임계값 및 미지원 임베딩은 안전 기본값으로 되돌아간다.
        let mut bad = got.clone();
        bad.diarization_threshold = f32::NAN;
        bad.diarization_embedding_model = "unknown".into();
        bad.normalize_model_settings();
        assert_eq!(bad.diarization_threshold, 0.5);
        assert_eq!(bad.diarization_embedding_model, "campplus");
    }
}
