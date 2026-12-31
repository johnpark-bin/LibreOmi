//! 폰에 여는 HTTP. 계약: docs/specs/server-protocol.md.

use std::{collections::HashMap, io, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Path, Query, Request, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tempfile::NamedTempFile;
use tokio::io::AsyncWriteExt;
use weft_core::backend::AudioFormat;

use crate::{
    ChatError, LocalAvailability, Service,
    infer::InferError,
    live,
    models::Role,
    now_ms,
    queue::{AddOutcome, Job},
    web,
};

const PROTOCOL: u32 = 1;
const MAX_CHAT_BODY: usize = 4 * 1024 * 1024;
/// 본문이 이만큼 멈추면 끊긴 것으로 본다.
const BODY_STALL: Duration = Duration::from_secs(60);

/// 인증을 통과한 토큰의 해시.
#[derive(Clone)]
pub struct Caller(pub String);

pub struct ApiError(StatusCode, &'static str, &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = json!({"error": {"code": self.1, "message": self.2}});
        (self.0, Json(body)).into_response()
    }
}

fn bad(code: &'static str, message: &'static str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, code, message)
}

const NOT_FOUND: ApiError = ApiError(StatusCode::NOT_FOUND, "not_found", "not found");
const TOO_LARGE: ApiError = ApiError(
    StatusCode::PAYLOAD_TOO_LARGE,
    "too_large",
    "the body is too large",
);
const NOT_READY: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "model_not_ready",
    "the model is not ready",
);
const LOCAL_ONLY_REQUIRED: ApiError = ApiError(
    StatusCode::FORBIDDEN,
    "local_only_required",
    "local-only mode requires a configured local model",
);
const OVERLOADED: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "overloaded",
    "the transcription queue is full",
);
const INCOMPLETE: ApiError = ApiError(
    StatusCode::BAD_REQUEST,
    "incomplete_body",
    "the body ended early",
);

fn storage(e: io::Error) -> ApiError {
    log::error!("event=storage_failed error=\"{e}\"");
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "storage",
        "the server could not store the data",
    )
}

pub fn router(service: Arc<Service>) -> Router {
    Router::new()
        .route("/v1/info", get(info))
        .route(
            "/v1/recordings/{id}",
            put(upload).get(status).delete(remove),
        )
        .route("/v1/stream", get(stream))
        .route("/v1/chat/completions", post(chat))
        .fallback(async || NOT_FOUND)
        .method_not_allowed_fallback(async || {
            ApiError(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "method not allowed",
            )
        })
        .layer(middleware::from_fn_with_state(service.clone(), authorize))
        .with_state(service.clone())
        .merge(web::router(service))
}

fn check(service: &Service, headers: &HeaderMap) -> Result<String, ApiError> {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if !service.store.get().admits(header("tailscale-user-login")) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "forbidden_user",
            "this Tailscale user is not allowed",
        ));
    }
    let caller = header("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(|token| service.store.authorize(token))
        .ok_or(ApiError(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or unknown token",
        ))?;
    let protocol = header("x-weft-protocol").or_else(|| header("x-libreomi-protocol"));
    if protocol != Some("1") {
        return Err(ApiError(
            StatusCode::UPGRADE_REQUIRED,
            "unsupported_protocol",
            "this server speaks protocol 1",
        ));
    }
    Ok(caller)
}

async fn authorize(
    State(service): State<Arc<Service>>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let caller = check(&service, request.headers())?;
    service
        .last_seen
        .lock()
        .unwrap()
        .insert(caller.clone(), now_ms());
    request.extensions_mut().insert(Caller(caller));
    Ok(next.run(request).await)
}

/// 요청 헤더 `X-Weft-Local-Only` 또는 구 `X-LibreOmi-Local-Only`가 `1`/`true`(공백·대소문자 무시)인지 본다.
pub fn is_local_only(headers: &HeaderMap) -> bool {
    ["x-weft-local-only", "x-libreomi-local-only"]
        .into_iter()
        .any(|name| {
            headers
                .get_all(name)
                .iter()
                .filter_map(|v| v.to_str().ok())
                .any(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true"))
        })
}

async fn info(State(service): State<Arc<Service>>) -> Json<Value> {
    let config = service.store.get();
    let role = |role| {
        let status = service.role_status(role);
        json!({"model": status.model, "ready": status.ready})
    };
    let queue = service.queue.stats(&config);
    let egress = config.egress_status();
    Json(json!({
        "name": env!("CARGO_PKG_NAME"),
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": PROTOCOL,
        "stt": role(Role::Stt),
        "llm": role(Role::Llm),
        "queue": queue,
        "egress": egress,
    }))
}

// --- 파일 전사 ----------------------------------------------------------------

/// 파일 이름으로 쓰므로 표기를 하나로 맞춘다. macOS는 대소문자를 가리지 않는다.
fn recording_id(text: &str) -> Result<String, ApiError> {
    uuid::Uuid::try_parse(text)
        .map(|id| id.to_string())
        .map_err(|_| bad("bad_id", "the id must be a UUID"))
}

pub fn codec(text: &str) -> Option<AudioFormat> {
    AudioFormat::parse(text)
}

pub fn language(text: &str) -> bool {
    matches!(text, "" | "ko" | "en")
}

/// 9999년까지. 뒤의 시각 계산이 넘치지 않게 한다.
pub fn timestamp(at: i64) -> bool {
    (0..=253_402_300_799_999).contains(&at)
}

async fn upload(
    State(service): State<Arc<Service>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    let id = recording_id(&id)?;
    let param = |name: &str| query.get(name).map(String::as_str);
    let codec = param("codec")
        .and_then(codec)
        .ok_or(bad("bad_codec", "codec must be opus or pcm16"))?;
    let started_at = param("started_at")
        .and_then(|v| v.parse().ok())
        .filter(|at| timestamp(*at))
        .ok_or(bad(
            "bad_started_at",
            "started_at must be unix milliseconds",
        ))?;
    let language = param("language")
        .or(Some(""))
        .filter(|l| language(l))
        .ok_or(bad("bad_language", "language must be ko, en or empty"))?;
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|len| len > service.max_upload) {
        return Err(TOO_LARGE);
    }

    if let Some(view) = service.queue.accepted(&id) {
        // 읽지 않고 답하면 올리던 폰이 응답 대신 끊긴 연결을 볼 수 있다.
        receive(body, service.max_upload, None).await?;
        return Ok(Json(view).into_response());
    }
    let local_only = is_local_only(&headers);
    if local_only {
        // 본문 수신 전에 거절해 `Expect: 100-continue`를 보낸 앱이 오디오를 올리지 않게 한다.
        match service.local_availability(Role::Stt) {
            LocalAvailability::NotConfigured => return Err(LOCAL_ONLY_REQUIRED),
            LocalAvailability::NotReady => return Err(NOT_READY),
            LocalAvailability::Ready => {}
        }
    }
    let config = service.store.get();
    // 본문 수신 전에 거절해 `Expect: 100-continue`를 보낸 앱이 오디오를 올리지 않게 한다.
    if service.queue.is_overloaded(&config) {
        return Err(OVERLOADED);
    }

    let audio = NamedTempFile::new_in(&service.queue.dir).map_err(storage)?;
    let mut file = tokio::fs::File::from_std(audio.reopen().map_err(storage)?);
    receive(body, service.max_upload, Some(&mut file)).await?;
    file.flush().await.map_err(storage)?;
    file.sync_all().await.map_err(storage)?;

    let mut job = Job::new(id, codec, language.into(), started_at);
    job.local_only = local_only;
    let config = service.store.get();
    match service
        .queue
        .add_with_limit(job, audio, &config)
        .map_err(storage)?
    {
        AddOutcome::Added(view) => Ok((StatusCode::ACCEPTED, Json(view)).into_response()),
        AddOutcome::Accepted(view) => Ok((StatusCode::OK, Json(view)).into_response()),
        AddOutcome::Overloaded => Err(OVERLOADED),
    }
}

async fn receive(
    body: Body,
    max: u64,
    mut out: Option<&mut tokio::fs::File>,
) -> Result<(), ApiError> {
    let mut body = body.into_data_stream();
    let mut total = 0;
    while let Some(chunk) = tokio::time::timeout(BODY_STALL, body.next())
        .await
        .map_err(|_| INCOMPLETE)?
    {
        let chunk = chunk.map_err(|_| INCOMPLETE)?;
        total += chunk.len() as u64;
        if total > max {
            return Err(TOO_LARGE);
        }
        if let Some(out) = &mut out {
            out.write_all(&chunk).await.map_err(storage)?;
        }
    }
    Ok(())
}

async fn status(
    State(service): State<Arc<Service>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let id = recording_id(&id)?;
    service.queue.view(&id).map(Json).ok_or(NOT_FOUND)
}

async fn remove(
    State(service): State<Arc<Service>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service.queue.remove(&recording_id(&id)?).map_err(storage)?;
    Ok(StatusCode::NO_CONTENT)
}

// --- 실시간 -------------------------------------------------------------------

async fn stream(
    State(service): State<Arc<Service>>,
    axum::Extension(caller): axum::Extension<Caller>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let local_only = is_local_only(&headers);
    if local_only {
        match service.local_availability(Role::Stt) {
            LocalAvailability::NotConfigured => return Err(LOCAL_ONLY_REQUIRED),
            LocalAvailability::NotReady => return Err(NOT_READY),
            LocalAvailability::Ready => {}
        }
    } else if !service.has_ready_stt() {
        return Err(NOT_READY);
    }
    Ok(upgrade
        .max_message_size(live::MAX_MESSAGE)
        .on_upgrade(move |socket| live::run(socket, service, caller, local_only)))
}

// --- LLM ----------------------------------------------------------------------

async fn chat(
    State(service): State<Arc<Service>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let local_only = is_local_only(&headers);
    let bytes = to_bytes(body, MAX_CHAT_BODY).await.map_err(|_| TOO_LARGE)?;
    let request: Value =
        serde_json::from_slice(&bytes).map_err(|_| bad("bad_json", "the body is not JSON"))?;
    if request["stream"] == true {
        return Err(bad("no_streaming", "streaming is not supported"));
    }
    if !request["messages"].is_array() {
        return Err(bad("bad_request", "messages is required"));
    }
    // ponytail: 폰이 연결을 끊어도 추론은 끝까지(최대 2분) 돈다. 버려진 요청이 모델을 막으면 취소를 넘긴다.
    let worker = service.clone();
    let started = std::time::Instant::now();
    let reply =
        tokio::task::spawn_blocking(move || worker.complete_chat_with_policy(&request, local_only))
            .await
            .unwrap_or(Err(ChatError::Infer(InferError::Unavailable)));
    let (ok, provider) = match &reply {
        Ok((provider, _)) => (true, *provider),
        Err(_) => (false, "none"),
    };
    log::info!(
        "event=chat ok={ok} provider={provider} local_only={local_only} run_ms={}",
        started.elapsed().as_millis()
    );
    let (_, body) = reply.map_err(|e| match e {
        ChatError::LocalOnlyRequired => LOCAL_ONLY_REQUIRED,
        ChatError::Infer(InferError::Unavailable) => NOT_READY,
        ChatError::Infer(InferError::Rejected(code)) => bad(code, "the model rejected the request"),
    })?;
    Ok(Json(body))
}
