//! `/v1/stream`: 폰의 오디오를 발화로 잘라 전사한 조각을 돌려준다.

use std::{
    sync::{Arc, atomic::Ordering},
    thread,
    time::Duration,
};

use axum::{
    body::Bytes,
    extract::ws::{Message, WebSocket},
};
use libreomi_core::{
    audio::{OpusDecoder, bytes_to_pcm},
    backend::AudioFormat,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    time::{Instant, interval, timeout},
};

use crate::{
    Service, api,
    infer::InferError,
    models::Role,
    now_ms,
    queue::{Piece, piece},
    vad::{Splitter, Utterance},
};

pub const MAX_MESSAGE: usize = 256 * 1024;
const PING: Duration = Duration::from_secs(20);
const IDLE: Duration = Duration::from_secs(60);
/// 전사를 기다리는 오디오가 60초를 넘으면 밀린 것이다.
const MAX_BACKLOG: usize = 60 * 16_000;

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

struct Session {
    /// PCM이면 없다.
    decoder: Option<OpusDecoder>,
    /// 깨진 프레임을 채울 무음의 길이.
    last_len: usize,
    splitter: Splitter,
    /// 마지막 조각을 넣은 뒤에는 없다.
    utterances: Option<UnboundedSender<Utterance>>,
    outcomes: UnboundedReceiver<Outcome>,
    backlog: usize,
}

impl Session {
    fn start(service: &Service, codec: AudioFormat, language: String) -> Result<Self, Failure> {
        let decoder = match codec {
            AudioFormat::Opus => {
                Some(OpusDecoder::new().map_err(|_| Failure("internal", "decoder failed", true))?)
            }
            AudioFormat::Pcm16 => None,
        };
        let (utterances, mut waiting) = unbounded_channel::<Utterance>();
        let (results, outcomes) = unbounded_channel();
        let infer = service.infer.clone();
        thread::spawn(move || {
            while let Some(utterance) = waiting.blocking_recv() {
                // 폰이 떠났으면 남은 발화에 모델을 쓰지 않는다.
                if results.is_closed() {
                    break;
                }
                let outcome = infer
                    .transcribe(&utterance.pcm, &language)
                    .map(|text| piece(text, &utterance));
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
            backlog: 0,
        })
    }

    fn audio(&mut self, message: &[u8]) -> Result<(), Failure> {
        const BAD: Failure = Failure("bad_message", "malformed audio message", false);
        let (at, frame) = message.split_first_chunk::<8>().ok_or(BAD)?;
        let at = i64::from_le_bytes(*at);
        if !api::timestamp(at) {
            return Err(BAD);
        }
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
        if self.backlog > MAX_BACKLOG {
            return Err(Failure("overloaded", "transcription is too slow", true));
        }
        Ok(())
    }

    fn enqueue(&mut self, utterance: Utterance) {
        if let Some(utterances) = &self.utterances {
            self.backlog += utterance.pcm.len();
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

pub async fn run(mut socket: WebSocket, service: Arc<Service>, caller: api::Caller) {
    let started = now_ms();
    log::info!("event=stream_opened");
    service.live.fetch_add(1, Ordering::Relaxed);
    let result = serve(&mut socket, &service, &caller).await;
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
    service: &Service,
    caller: &api::Caller,
) -> Result<(), Failure> {
    const LATE: Failure = Failure("model_not_ready", "the model is not ready", true);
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
                            if !service.infer.status(Role::Stt).ready {
                                return Err(LATE);
                            }
                            *session = Some(Session::start(service, codec, language)?);
                            send(socket, json!({"type": "ready"})).await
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
            outcome = next_outcome(&mut session) => match outcome {
                None => return send(socket, json!({"type": "done"})).await.or(Ok(())),
                Some(Err(InferError::Unavailable)) => return Err(LATE),
                Some(Err(InferError::Rejected(code))) => {
                    return Err(Failure(code, "the model rejected the audio", false));
                }
                Some(Ok(None)) => Ok(()),
                Some(Ok(Some(piece))) => {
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

/// 시작 전에는 끝나지 않는다. 마지막 조각까지 다 나왔으면 `None`이다.
async fn next_outcome(session: &mut Option<Session>) -> Option<Result<Option<Piece>, InferError>> {
    let Some(session) = session else {
        return std::future::pending().await;
    };
    let (outcome, samples) = session.outcomes.recv().await?;
    session.backlog -= samples;
    Some(outcome)
}
