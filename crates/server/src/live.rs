//! `/v1/stream`: 폰의 오디오를 발화로 잘라(또는 클라우드 1순위 시 직접 중계해) 조각을 돌려준다.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use axum::{
    body::Bytes,
    extract::ws::{Message, WebSocket},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    time::{Instant, interval, timeout},
};
use weft_core::{
    audio::{OpusDecoder, bytes_to_pcm, pcm_to_bytes},
    backend::{AudioFormat, BackendError, Cancel, LiveTranscriber, SttEvent, SttOptions},
};

use crate::{
    LocalAvailability, Service, api,
    config::SttProvider,
    infer::InferError,
    models::Role,
    now_ms,
    queue::{Piece, piece, piece_from_segment, transcribe_utterance_cloud},
    vad::{Splitter, Utterance},
};

pub const MAX_MESSAGE: usize = 256 * 1024;
const PING: Duration = Duration::from_secs(20);
const IDLE: Duration = Duration::from_secs(60);
/// 전사를 기다리는 오디오가 60초를 넘으면 밀린 것이다.
const MAX_BACKLOG: usize = 60 * 16_000;
/// 클라우드 Fallback이 있을 때 발화 백로그가 이 값에 닿으면 로컬 대신 클라우드로 바로 돌린다.
const CLOUD_FALLBACK_BACKLOG: usize = 30 * 16_000;

struct Failure(&'static str, &'static str, bool);

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Command {
    Start {
        codec: String,
        #[serde(default)]
        language: String,
    },
    Finish,
}

/// 발화 하나의 결과와 그 길이(샘플 수).
type Outcome = (Result<Option<Piece>, InferError>, usize);

enum SessionEvent {
    Ready,
    Partial(String),
    Segment(Piece),
    Done,
    Error(Failure),
}

enum Session {
    Utterances(UtteranceSession),
    CloudLive(CloudLiveSession),
}

struct UtteranceSession {
    /// PCM이면 없다.
    decoder: Option<OpusDecoder>,
    /// 깨진 프레임을 채울 무음의 길이.
    last_len: usize,
    splitter: Splitter,
    /// 마지막 조각을 넣은 뒤에는 없다.
    utterances: Option<UnboundedSender<Utterance>>,
    outcomes: UnboundedReceiver<Outcome>,
    backlog: Arc<AtomicUsize>,
    cancel: Cancel,
}

struct CloudLiveSession {
    codec: AudioFormat,
    target_format: AudioFormat,
    decoder: Option<OpusDecoder>,
    last_len: usize,
    last_at: i64,
    live: Box<dyn LiveTranscriber>,
    events: UnboundedReceiver<SttEvent>,
    ready_sent: bool,
    fallback_chain: Vec<SttProvider>,
    language: String,
    /// `Ready` 수신 전에 실패하면 발화 단위 세션으로 전환하기 위해 처음의 설정을 보관한다.
    service: Arc<Service>,
}

impl Drop for UtteranceSession {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Session {
    fn start(
        service: &Arc<Service>,
        codec: AudioFormat,
        language: String,
        local_only: bool,
    ) -> Result<(Self, bool), Failure> {
        if local_only {
            match service.local_availability(Role::Stt) {
                LocalAvailability::NotConfigured => {
                    return Err(Failure(
                        "local_only_required",
                        "local-only mode requires a configured local model",
                        false,
                    ));
                }
                LocalAvailability::NotReady => {
                    return Err(Failure("model_not_ready", "the model is not ready", true));
                }
                LocalAvailability::Ready => {}
            }
            let session =
                UtteranceSession::start(service, codec, language, vec![SttProvider::Local])?;
            return Ok((Self::Utterances(session), true));
        }

        let config = service.store.get();
        let chain = config.stt_chain();
        let primary = chain[0];
        let fallbacks = chain[1..].to_vec();

        if primary.is_cloud() {
            if let Some((_, backend)) = service.cloud.stt(primary, &config, &service.store, true) {
                let (tx, events) = unbounded_channel();
                let options = SttOptions {
                    input: codec,
                    language: language.clone(),
                    terms: Vec::new(),
                };
                match backend.open_live(
                    &options,
                    Box::new(move |ev| {
                        let _ = tx.send(ev);
                    }),
                ) {
                    Ok(live) => {
                        let target_format = live.format();
                        let decoder =
                            if codec == AudioFormat::Opus && target_format == AudioFormat::Pcm16 {
                                Some(
                                    OpusDecoder::new()
                                        .map_err(|_| Failure("internal", "decoder failed", true))?,
                                )
                            } else {
                                None
                            };
                        let session = CloudLiveSession {
                            codec,
                            target_format,
                            decoder,
                            last_len: 160,
                            last_at: now_ms(),
                            live,
                            events,
                            ready_sent: false,
                            fallback_chain: fallbacks,
                            language,
                            service: service.clone(),
                        };
                        // 업체가 `Ready`를 보낼 때 폰에 `ready`를 중계한다.
                        return Ok((Self::CloudLive(session), false));
                    }
                    Err(_) => {
                        log::info!(
                            "event=stream_live_fallback from={} reason=open_failed",
                            primary.as_str()
                        );
                    }
                }
            }
            if fallbacks.is_empty() {
                return Err(Failure("model_not_ready", "the model is not ready", true));
            }
            let session = UtteranceSession::start(service, codec, language, fallbacks)?;
            return Ok((Self::Utterances(session), true));
        }

        let session = UtteranceSession::start(service, codec, language, chain)?;
        Ok((Self::Utterances(session), true))
    }

    fn audio(&mut self, message: &[u8]) -> Result<(), Failure> {
        const BAD: Failure = Failure("bad_message", "malformed audio message", false);
        let (at, frame) = message.split_first_chunk::<8>().ok_or(BAD)?;
        let at = i64::from_le_bytes(*at);
        if !api::timestamp(at) {
            return Err(BAD);
        }
        match self {
            Self::Utterances(session) => session.audio(at, frame),
            Self::CloudLive(session) => session.audio(at, frame),
        }
    }

    fn finish(&mut self) {
        match self {
            Self::Utterances(session) => session.finish(),
            Self::CloudLive(session) => session.live.finish(),
        }
    }

    async fn next_event(&mut self) -> SessionEvent {
        match self {
            Self::Utterances(session) => match session.outcomes.recv().await {
                None => SessionEvent::Done,
                Some((outcome, samples)) => {
                    session.backlog.fetch_sub(samples, Ordering::Relaxed);
                    match outcome {
                        Err(InferError::Unavailable) => SessionEvent::Error(Failure(
                            "model_not_ready",
                            "the model is not ready",
                            true,
                        )),
                        Err(InferError::Rejected(code)) => SessionEvent::Error(Failure(
                            code,
                            "the model rejected the audio",
                            false,
                        )),
                        Ok(None) => SessionEvent::Partial(String::new()),
                        Ok(Some(piece)) => SessionEvent::Segment(piece),
                    }
                }
            },
            Self::CloudLive(session) => loop {
                match session.events.recv().await {
                    None => return SessionEvent::Done,
                    Some(SttEvent::Ready) => {
                        session.ready_sent = true;
                        return SessionEvent::Ready;
                    }
                    Some(SttEvent::Partial(text)) => return SessionEvent::Partial(text),
                    Some(SttEvent::Segment(seg)) => {
                        if let Some(piece) = piece_from_segment(seg, session.last_at) {
                            return SessionEvent::Segment(piece);
                        }
                    }
                    Some(SttEvent::Interrupted(_)) => {}
                    Some(SttEvent::Finished) => return SessionEvent::Done,
                    Some(SttEvent::Failed(err)) => {
                        if !session.ready_sent && !session.fallback_chain.is_empty() {
                            match UtteranceSession::start(
                                &session.service,
                                session.codec,
                                session.language.clone(),
                                session.fallback_chain.clone(),
                            ) {
                                Ok(fallback) => {
                                    log::info!(
                                        "event=stream_live_fallback reason=failed_before_ready"
                                    );
                                    *self = Self::Utterances(fallback);
                                    return SessionEvent::Ready;
                                }
                                Err(fail) => return SessionEvent::Error(fail),
                            }
                        }
                        let fail = match err {
                            ref e if weft_core::backend::tls::is_tls_permanent_error(e) => {
                                Failure("tls_error", "TLS certificate verification failed", false)
                            }
                            BackendError::Permanent(_) => {
                                Failure("rejected_by_model", "the model rejected the audio", false)
                            }
                            BackendError::BlockedByPolicy(_) => Failure(
                                "local_only_required",
                                "external provider blocked by local-only policy",
                                false,
                            ),
                            BackendError::Retryable(msg)
                                if msg.to_ascii_lowercase().contains("overload") =>
                            {
                                Failure("overloaded", "transcription is too slow", true)
                            }
                            BackendError::Retryable(_)
                            | BackendError::NotConfigured(_)
                            | BackendError::Cancelled => {
                                Failure("model_not_ready", "the model is not ready", true)
                            }
                        };
                        return SessionEvent::Error(fail);
                    }
                }
            },
        }
    }
}

impl UtteranceSession {
    fn start(
        service: &Arc<Service>,
        codec: AudioFormat,
        language: String,
        chain: Vec<SttProvider>,
    ) -> Result<Self, Failure> {
        let config = service.store.get();
        let any_ready = chain.iter().any(|p| match p {
            SttProvider::Local => service.infer.status(Role::Stt).ready,
            other => service
                .cloud
                .stt(*other, &config, &service.store, false)
                .is_some(),
        });
        if !any_ready {
            return Err(Failure("model_not_ready", "the model is not ready", true));
        }

        let decoder = match codec {
            AudioFormat::Opus => {
                Some(OpusDecoder::new().map_err(|_| Failure("internal", "decoder failed", true))?)
            }
            AudioFormat::Pcm16 => None,
        };
        let (utterances, mut waiting) = unbounded_channel::<Utterance>();
        let (results, outcomes) = unbounded_channel();
        let backlog = Arc::new(AtomicUsize::new(0));
        let cancel = Cancel::default();
        let worker_infer = service.infer.clone();
        let worker_store = service.store.clone();
        let worker_cloud = service.cloud.clone();
        let worker_backlog = backlog.clone();
        let worker_cancel = cancel.clone();
        thread::spawn(move || {
            while let Some(utterance) = waiting.blocking_recv() {
                // 폰이 떠났으면 남은 발화에 모델을 쓰지 않는다.
                if results.is_closed() || worker_cancel.is_cancelled() {
                    break;
                }
                let outcome = transcribe_with_chain(
                    &utterance,
                    &language,
                    &chain,
                    &*worker_infer,
                    &worker_store,
                    &*worker_cloud,
                    worker_backlog.load(Ordering::Relaxed),
                    &worker_cancel,
                );
                if results.send((outcome, utterance.pcm.len())).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            decoder,
            last_len: 160,
            splitter: Splitter::new(),
            utterances: Some(utterances),
            outcomes,
            backlog,
            cancel,
        })
    }

    fn audio(&mut self, at: i64, frame: &[u8]) -> Result<(), Failure> {
        let pcm = match &mut self.decoder {
            None => bytes_to_pcm(frame),
            Some(decoder) => decoder
                .decode(frame)
                .unwrap_or_else(|_| vec![0; self.last_len]),
        };
        self.last_len = pcm.len();
        for utterance in self.splitter.push(at, &pcm) {
            self.enqueue(utterance);
        }
        if self.backlog.load(Ordering::Relaxed) > MAX_BACKLOG {
            return Err(Failure("overloaded", "transcription is too slow", true));
        }
        Ok(())
    }

    fn enqueue(&mut self, utterance: Utterance) {
        if let Some(utterances) = &self.utterances {
            self.backlog
                .fetch_add(utterance.pcm.len(), Ordering::Relaxed);
            let _ = utterances.send(utterance);
        }
    }

    fn finish(&mut self) {
        if let Some(last) = self.splitter.flush() {
            self.enqueue(last);
        }
        self.utterances = None;
    }
}

impl CloudLiveSession {
    fn audio(&mut self, at: i64, frame: &[u8]) -> Result<(), Failure> {
        self.last_at = at;
        if self.codec == AudioFormat::Opus && self.target_format == AudioFormat::Pcm16 {
            let decoder =
                self.decoder
                    .as_mut()
                    .ok_or(Failure("internal", "decoder missing", true))?;
            let pcm = decoder
                .decode(frame)
                .unwrap_or_else(|_| vec![0; self.last_len]);
            self.last_len = pcm.len();
            self.live.feed(&pcm_to_bytes(&pcm), at);
        } else {
            self.live.feed(frame, at);
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn transcribe_with_chain(
    utterance: &Utterance,
    language: &str,
    chain: &[SttProvider],
    infer: &dyn crate::infer::Inference,
    store: &crate::config::Store,
    cloud: &dyn crate::cloud::CloudFactory,
    backlog_samples: usize,
    cancel: &Cancel,
) -> Result<Option<Piece>, InferError> {
    let config = store.get();
    let has_cloud_fallback = chain.iter().any(|p| p.is_cloud());
    let prefer_cloud_for_backlog = has_cloud_fallback
        && backlog_samples >= CLOUD_FALLBACK_BACKLOG
        && chain[0] == SttProvider::Local;

    if prefer_cloud_for_backlog {
        log::info!("event=stream_stt_fallback from=local reason=backlog");
        let clouds: Vec<SttProvider> = chain.iter().copied().filter(|p| p.is_cloud()).collect();
        match transcribe_utterance_cloud(
            utterance, language, &config, store, cloud, &clouds, cancel,
        ) {
            Ok(result) => return Ok(result),
            Err(InferError::Rejected(code)) => return Err(InferError::Rejected(code)),
            Err(InferError::Unavailable) => {}
        }
    }

    for &provider in chain {
        if cancel.is_cancelled() {
            return Err(InferError::Unavailable);
        }
        match provider {
            SttProvider::Local => {
                if !infer.status(Role::Stt).ready {
                    continue;
                }
                match infer.transcribe(&utterance.pcm, language) {
                    Ok(text) => return Ok(piece(text, utterance)),
                    Err(InferError::Rejected(code)) => return Err(InferError::Rejected(code)),
                    Err(InferError::Unavailable) => {
                        log::info!("event=stream_stt_fallback from=local reason=unavailable");
                    }
                }
            }
            cloud_provider => {
                match transcribe_utterance_cloud(
                    utterance,
                    language,
                    &config,
                    store,
                    cloud,
                    &[cloud_provider],
                    cancel,
                ) {
                    Ok(result) => return Ok(result),
                    Err(InferError::Rejected(code)) => return Err(InferError::Rejected(code)),
                    Err(InferError::Unavailable) => {}
                }
            }
        }
    }
    Err(InferError::Unavailable)
}

pub async fn run(
    mut socket: WebSocket,
    service: Arc<Service>,
    caller: api::Caller,
    local_only: bool,
) {
    let started = now_ms();
    log::info!("event=stream_opened local_only={local_only}");
    service.live.fetch_add(1, Ordering::Relaxed);
    let result = serve(&mut socket, &service, &caller, local_only).await;
    service.live.fetch_sub(1, Ordering::Relaxed);
    log::info!(
        "event=stream_closed result={} run_ms={}",
        result.as_ref().map_or_else(|e| e.0, |()| "ok"),
        now_ms() - started
    );
    if let Err(Failure(code, message, retryable)) = result {
        let error =
            json!({"type": "error", "code": code, "message": message, "retryable": retryable});
        let _ = send(&mut socket, error).await;
    }
    let _ = socket.send(Message::Close(None)).await;
    // 읽지 않은 오디오를 남기고 닫으면 TCP가 재설정돼 마지막 메시지가 사라질 수 있다.
    let _ = timeout(Duration::from_secs(5), async {
        while let Some(Ok(_)) = socket.recv().await {}
    })
    .await;
}

async fn send(socket: &mut WebSocket, value: Value) -> Result<(), axum::Error> {
    socket.send(Message::Text(value.to_string().into())).await
}

/// 폰이 연결을 끊은 것은 오류가 아니다.
async fn serve(
    socket: &mut WebSocket,
    service: &Arc<Service>,
    caller: &api::Caller,
    local_only: bool,
) -> Result<(), Failure> {
    let opened = service.store.get();
    let mut ping = interval(PING);
    let mut heard = Instant::now();
    let mut session: Option<Session> = None;
    loop {
        let sent = tokio::select! {
            message = socket.recv() => {
                let Some(Ok(message)) = message else { return Ok(()) };
                heard = Instant::now();
                match (message, &mut session) {
                    (Message::Text(text), session) => match serde_json::from_str(&text) {
                        Ok(Command::Start { codec, language }) if session.is_none() => {
                            let codec = api::codec(&codec)
                                .filter(|_| api::language(&language))
                                .ok_or(Failure("bad_start", "unknown codec or language", false))?;
                            let (started, send_ready) =
                                Session::start(service, codec, language, local_only)?;
                            *session = Some(started);
                            if send_ready {
                                send(socket, json!({"type": "ready"})).await
                            } else {
                                Ok(())
                            }
                        }
                        Ok(Command::Finish) if session.is_some() => {
                            session.iter_mut().for_each(Session::finish);
                            Ok(())
                        }
                        _ => return Err(Failure("bad_message", "unexpected message", false)),
                    },
                    (Message::Binary(bytes), Some(session)) => {
                        session.audio(&bytes)?;
                        Ok(())
                    }
                    (Message::Binary(_), None) => {
                        return Err(Failure("bad_message", "audio before start", false));
                    }
                    (Message::Close(_), _) => return Ok(()),
                    (Message::Ping(_) | Message::Pong(_), _) => Ok(()),
                }
            }
            event = next_event(&mut session) => match event {
                SessionEvent::Done => return send(socket, json!({"type": "done"})).await.or(Ok(())),
                SessionEvent::Ready => send(socket, json!({"type": "ready"})).await,
                SessionEvent::Partial(text) if text.is_empty() => Ok(()),
                SessionEvent::Partial(text) => send(socket, json!({"type": "partial", "text": text})).await,
                SessionEvent::Error(fail) => return Err(fail),
                SessionEvent::Segment(piece) => {
                    let mut message = json!(piece);
                    message["type"] = "segment".into();
                    send(socket, message).await
                }
            },
            _ = ping.tick() => {
                if heard.elapsed() >= IDLE {
                    return Err(Failure("idle", "nothing received for 60 seconds", true));
                }
                // 폐기한 토큰과 닫은 주소로 열린 연결을 남기지 않는다.
                let config = service.store.get();
                if config.listen != opened.listen
                    || config.users != opened.users
                    || !config.tokens.iter().any(|t| t.hash == caller.0) {
                    return Err(Failure("closed", "the server settings changed", true));
                }
                socket.send(Message::Ping(Bytes::new())).await
            }
        };
        if sent.is_err() {
            return Ok(());
        }
    }
}

async fn next_event(session: &mut Option<Session>) -> SessionEvent {
    let Some(session) = session else {
        return std::future::pending().await;
    };
    session.next_event().await
}
