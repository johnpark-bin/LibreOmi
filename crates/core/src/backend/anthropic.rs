//! Claude Messages API.
//! 형식 확인(2026-12-24): <https://platform.claude.com/docs/en/api/versioning>,
//! <https://platform.claude.com/docs/en/build-with-claude/structured-outputs>,
//! <https://platform.claude.com/docs/en/models/overview>

use std::time::Duration;

use serde_json::{Value, json};

use super::{
    BackendError, BackendResult, Cancel, LlmBackend, LlmReply, LlmRequest,
    http::{cancellable, is_rejected_shape, read_json, try_agent},
};

pub const MODEL: &str = "claude-haiku-5-5";
const URL: &str = "https://api.anthropic.com";
const VERSION: &str = "2026-10-21";
const TIMEOUT: Duration = Duration::from_secs(120);
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
/// 사고 토큰도 `max_tokens`에서 나간다. 답이 잘리지 않게 더해 보내는 여유분.
const THINKING_ROOM: u32 = 4_096;

pub struct Anthropic {
    url: String,
    key: String,
    model: String,
    timeout: Duration,
}

impl Anthropic {
    /// `model`이 비어 있으면 [`MODEL`].
    pub fn new(key: &str, model: &str) -> Self {
        let model = model.trim();
        Self {
            url: URL.into(),
            key: key.trim().to_owned(),
            model: if model.is_empty() { MODEL } else { model }.to_owned(),
            timeout: TIMEOUT,
        }
    }

    /// 사용량을 셀 때 쓰는 이름.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// 고를 수 있는 모델의 이름. 모델을 정하기 전에도 부를 수 있다.
    pub fn models(&self, cancel: &Cancel) -> BackendResult<Vec<String>> {
        if self.key.is_empty() {
            return Err(BackendError::NotConfigured("key"));
        }
        let request = try_agent(LIST_TIMEOUT)?
            .get(format!("{}/v1/models", self.url))
            .header("x-api-key", &self.key)
            .header("anthropic-version", VERSION);
        let reply = cancellable(cancel, move || read_json(request.call()))?;
        let models = reply["data"].as_array().into_iter().flatten();
        Ok(models
            .filter_map(|m| {
                m["id"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .collect())
    }

    fn send(&self, body: &Value, cancel: &Cancel) -> BackendResult<Value> {
        let request = try_agent(self.timeout)?
            .post(format!("{}/v1/messages", self.url))
            .header("x-api-key", &self.key)
            .header("anthropic-version", VERSION);
        let body = body.clone();
        cancellable(cancel, move || read_json(request.send_json(body)))
    }
}

impl LlmBackend for Anthropic {
    fn complete(&self, request: &LlmRequest, cancel: &Cancel) -> BackendResult<LlmReply> {
        if self.key.is_empty() {
            return Err(BackendError::NotConfigured("key"));
        }
        let messages: Vec<_> = request
            .messages
            .iter()
            .map(|m| {
                json!({"role": if m.from_user { "user" } else { "assistant" }, "content": m.text})
            })
            .collect();
        let mut body = json!({
            "model": self.model,
            "max_tokens": request.max_tokens + THINKING_ROOM,
            "messages": messages,
            // 요약과 짧은 답변에는 기본값(medium)만큼의 사고가 필요 없다.
            "output_config": {"effort": "low"},
        });
        if !request.system.is_empty() {
            body["system"] = json!(request.system);
        }
        if let Some(schema) = &request.json_schema {
            body["output_config"]["format"] = json!({"type": "json_schema", "schema": schema});
        }
        let reply = match self.send(&body, cancel) {
            Err(e) if request.json_schema.is_some() && is_rejected_shape(&e) => {
                log::info!("llm schema=rejected retry=plain");
                body["output_config"] = json!({"effort": "low"});
                self.send(&body, cancel)?
            }
            other => other?,
        };
        parse(&reply)
    }

    /// 입력이 10만 토큰을 넘으면 단가가 다섯 배가 된다. 한국어로도 그 아래에 머무는 값.
    fn max_input_chars(&self) -> usize {
        60_000
    }
}

fn parse(reply: &Value) -> BackendResult<LlmReply> {
    if reply["stop_reason"] == "refusal" {
        return Err(BackendError::Permanent("the model declined".into()));
    }
    // 사고 블록이 앞에 올 수 있으므로 위치가 아니라 종류로 고른다.
    let text: String = reply["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    if text.trim().is_empty() {
        return Err(BackendError::Permanent("reply has no text".into()));
    }
    let count = |name: &str| reply["usage"][name].as_u64().unwrap_or(0);
    Ok(LlmReply {
        text,
        input_tokens: count("input_tokens")
            + count("cache_creation_input_tokens")
            + count("cache_read_input_tokens"),
        output_tokens: count("output_tokens"),
    })
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Instant};

    use super::{
        super::{
            LlmMessage,
            http::fake::{Server, ok, serve},
        },
        *,
    };

    fn request() -> LlmRequest {
        LlmRequest {
            system: "s".into(),
            messages: vec![LlmMessage {
                from_user: true,
                text: "q".into(),
            }],
            max_tokens: 100,
            json_schema: Some(json!({"type": "object"})),
            session_id: None,
        }
    }

    fn llm(server: &Server) -> Anthropic {
        Anthropic {
            url: server.url.clone(),
            ..Anthropic::new("k", "")
        }
    }

    fn reply() -> (u16, String, String) {
        ok(json!({
            "stop_reason": "end_turn",
            "content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": "{}"}],
            "usage": {"input_tokens": 7, "output_tokens": 9},
        }))
    }

    #[test]
    fn sends_the_schema_and_skips_thinking_blocks() {
        let server = serve(|_| reply());
        let got = llm(&server)
            .complete(&request(), &Cancel::default())
            .unwrap();
        assert_eq!(
            got,
            LlmReply {
                text: "{}".into(),
                input_tokens: 7,
                output_tokens: 9
            }
        );
        let sent = server.request(0);
        assert_eq!(sent.line, "POST /v1/messages");
        assert_eq!(sent.header("x-api-key"), Some("k"));
        assert_eq!(sent.header("anthropic-version"), Some(VERSION));
        let body = sent.json();
        assert_eq!(body["model"], MODEL);
        assert_eq!(body["system"], "s");
        assert_eq!(body["output_config"]["format"]["type"], "json_schema");
    }

    #[test]
    fn a_rejected_schema_is_dropped_once() {
        let server = serve(|r| {
            if r.json()["output_config"].get("format").is_some() {
                (400, String::new(), "{}".into())
            } else {
                reply()
            }
        });
        llm(&server)
            .complete(&request(), &Cancel::default())
            .unwrap();
        assert_eq!(server.lines().len(), 2);
    }

    #[test]
    fn failures_are_classified() {
        for (status, retryable) in [(529, true), (429, true), (401, false)] {
            let server = serve(move |_| (status, String::new(), "{}".into()));
            let got = llm(&server).complete(&request(), &Cancel::default());
            assert_eq!(matches!(got, Err(BackendError::Retryable(_))), retryable);
            assert_eq!(server.lines().len(), 1);
        }
        let server = serve(|_| ok(json!({"stop_reason": "refusal", "content": []})));
        let got = llm(&server).complete(&request(), &Cancel::default());
        assert!(matches!(got, Err(BackendError::Permanent(_))));
    }

    #[test]
    fn times_out_cancels_and_needs_a_key() {
        let server = serve(|_| {
            thread::sleep(Duration::from_secs(3));
            reply()
        });
        let mut slow = llm(&server);
        slow.timeout = Duration::from_millis(100);
        let got = slow.complete(&request(), &Cancel::default());
        assert!(matches!(got, Err(BackendError::Retryable(_))));

        slow.timeout = TIMEOUT;
        let cancel = Cancel::default();
        let other = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            other.cancel();
        });
        let started = Instant::now();
        assert_eq!(
            slow.complete(&request(), &cancel),
            Err(BackendError::Cancelled)
        );
        assert!(started.elapsed() < Duration::from_secs(1));

        let server = serve(|_| reply());
        let mut no_key = llm(&server);
        no_key.key.clear();
        assert_eq!(
            no_key.complete(&request(), &Cancel::default()),
            Err(BackendError::NotConfigured("key"))
        );
        assert!(server.lines().is_empty());
    }

    #[test]
    fn lists_models_with_api_key_and_version_headers() {
        let server = serve(|_| {
            ok(json!({
                "data": [{"id": "claude-haiku-5-5"}, {"id": " "}, {"id": "claude-sonnet"}]
            }))
        });
        assert_eq!(
            llm(&server).models(&Cancel::default()).unwrap(),
            ["claude-haiku-5-5", "claude-sonnet"]
        );
        let sent = server.request(0);
        assert_eq!(sent.line, "GET /v1/models");
        assert_eq!(sent.header("x-api-key"), Some("k"));
        assert_eq!(sent.header("anthropic-version"), Some(VERSION));

        let mut no_key = llm(&server);
        no_key.key.clear();
        assert_eq!(
            no_key.models(&Cancel::default()),
            Err(BackendError::NotConfigured("key"))
        );
        assert_eq!(server.lines().len(), 1);
    }
}
