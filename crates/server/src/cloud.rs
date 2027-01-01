//! 클라우드 백엔드 어댑터와 OpenAI JSON ↔ `LlmRequest` 변환.
//! `weft_core::backend`의 클라이언트를 그대로 재사용하고 중복 HTTP 클라이언트를 만들지 않는다.

use std::time::Duration;

use serde_json::{Value, json};
use weft_core::backend::{
    BackendError, LlmBackend, LlmMessage, LlmReply, LlmRequest, SttBackend, anthropic::Anthropic,
    deepgram::Deepgram, gemini::Gemini, openai::OpenAi,
};

use crate::{
    acp::{self, AgentError},
    config::{Config, LlmProvider, SecretKey, Store, SttProvider},
    infer::{InferError, RoleStatus},
};

const DEFAULT_MAX_TOKENS: u32 = 4_096;
const ACP_TIMEOUT: Duration = Duration::from_secs(120);

/// 테스트에서 대역 클라우드 백엔드를 꽂을 수 있게 하는 팩토리.
/// 운영에서는 [`RealCloud`]가 `weft_core::backend` 클라이언트를 직접 생성한다.
pub trait CloudFactory: Send + Sync {
    fn stt(
        &self,
        provider: SttProvider,
        config: &Config,
        store: &Store,
        live: bool,
    ) -> Option<(String, Box<dyn SttBackend>)>;

    fn llm(
        &self,
        provider: LlmProvider,
        config: &Config,
        store: &Store,
    ) -> Option<(String, Box<dyn LlmBackend>)>;

    /// ACP 에이전트 호출. 테스트에서 대역 카운터로 덮어쓸 수 있다.
    fn acp_complete(
        &self,
        config: &Config,
        store: &Store,
        body: &Value,
    ) -> Result<(String, Value), InferError> {
        complete_acp(config, store, body)
    }

    /// `live == true`이면 실시간 모델명, 아니면 파일 전사 모델명.
    fn stt_status(&self, provider: SttProvider, config: &Config, store: &Store) -> RoleStatus {
        let key = match provider {
            SttProvider::Local => return RoleStatus::default(),
            SttProvider::Gemini => SecretKey::Gemini,
            SttProvider::Deepgram => SecretKey::Deepgram,
        };
        let model = self.stt(provider, config, store, false).map(|(m, _)| m);
        match (store.secret(key), model) {
            (_, Some(model)) => RoleStatus {
                model: Some(model),
                ready: true,
                detail: format!("클라우드 준비됨 ({})", provider.as_str()),
            },
            (None, None) => RoleStatus {
                model: default_stt_model(provider, config),
                ready: false,
                detail: format!("API 키가 없습니다 ({})", key.as_str()),
            },
            (Some(_), None) => RoleStatus {
                model: default_stt_model(provider, config),
                ready: false,
                detail: format!("설정이 불완전합니다 ({})", provider.as_str()),
            },
        }
    }

    fn llm_status(&self, provider: LlmProvider, config: &Config, store: &Store) -> RoleStatus {
        if matches!(provider, LlmProvider::Local | LlmProvider::Acp) {
            return RoleStatus::default();
        }
        let model = self.llm(provider, config, store).map(|(m, _)| m);
        if let Some(model) = model {
            return RoleStatus {
                model: Some(model),
                ready: true,
                detail: format!("클라우드 준비됨 ({})", provider.as_str()),
            };
        }
        let detail = match provider {
            LlmProvider::Custom => {
                if config
                    .custom_llm_url
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
                    || config
                        .custom_llm_model
                        .as_deref()
                        .map(str::trim)
                        .is_none_or(str::is_empty)
                {
                    "Custom URL과 모델명을 입력하세요".to_owned()
                } else {
                    "설정이 불완전합니다 (custom)".to_owned()
                }
            }
            other => {
                let key = match other {
                    LlmProvider::Openai => SecretKey::Openai,
                    LlmProvider::Gemini => SecretKey::Gemini,
                    LlmProvider::Anthropic => SecretKey::Anthropic,
                    _ => unreachable!(),
                };
                format!("API 키가 없습니다 ({})", key.as_str())
            }
        };
        RoleStatus {
            model: default_llm_model(provider, config),
            ready: false,
            detail,
        }
    }
}

pub struct RealCloud;

impl CloudFactory for RealCloud {
    fn stt(
        &self,
        provider: SttProvider,
        config: &Config,
        store: &Store,
        live: bool,
    ) -> Option<(String, Box<dyn SttBackend>)> {
        match provider {
            SttProvider::Local => None,
            SttProvider::Gemini => {
                let key = store.secret(SecretKey::Gemini)?;
                let client = Gemini::new(&key, config.gemini_stt_model.as_deref().unwrap_or(""));
                let model = if live {
                    client.live_model().to_owned()
                } else {
                    client.file_model().to_owned()
                };
                Some((model, Box::new(client)))
            }
            SttProvider::Deepgram => {
                let key = store.secret(SecretKey::Deepgram)?;
                let client = Deepgram::new(&key, config.deepgram_model.as_deref().unwrap_or(""));
                let model = client.model().to_owned();
                Some((model, Box::new(client)))
            }
        }
    }

    fn llm(
        &self,
        provider: LlmProvider,
        config: &Config,
        store: &Store,
    ) -> Option<(String, Box<dyn LlmBackend>)> {
        match provider {
            LlmProvider::Local | LlmProvider::Acp => None,
            LlmProvider::Openai => {
                let key = store.secret(SecretKey::Openai)?;
                let client = OpenAi::official(&key, config.openai_model.as_deref().unwrap_or(""));
                let model = client.model().to_owned();
                Some((model, Box::new(client)))
            }
            LlmProvider::Gemini => {
                let key = store.secret(SecretKey::Gemini)?;
                let client = OpenAi::gemini(&key, config.gemini_llm_model.as_deref().unwrap_or(""));
                let model = client.model().to_owned();
                Some((model, Box::new(client)))
            }
            LlmProvider::Anthropic => {
                let key = store.secret(SecretKey::Anthropic)?;
                let client = Anthropic::new(&key, config.anthropic_model.as_deref().unwrap_or(""));
                let model = client.model().to_owned();
                Some((model, Box::new(client)))
            }
            LlmProvider::Custom => {
                let url = config
                    .custom_llm_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?;
                let model_name = config
                    .custom_llm_model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?;
                let key = store.secret(SecretKey::CustomLlm).unwrap_or_default();
                let client = OpenAi::custom(url, &key, model_name)
                    .with_headers(config.custom_llm_headers.clone());
                let model = client.model().to_owned();
                Some((model, Box::new(client)))
            }
        }
    }
}

fn default_stt_model(provider: SttProvider, config: &Config) -> Option<String> {
    match provider {
        SttProvider::Local => config.stt_model.clone(),
        SttProvider::Gemini => {
            let model = config.gemini_stt_model.as_deref().unwrap_or("");
            Some(Gemini::new("placeholder", model).file_model().to_owned())
        }
        SttProvider::Deepgram => {
            let model = config.deepgram_model.as_deref().unwrap_or("");
            Some(Deepgram::new("placeholder", model).model().to_owned())
        }
    }
}

fn default_llm_model(provider: LlmProvider, config: &Config) -> Option<String> {
    match provider {
        LlmProvider::Local => config.llm_model.clone(),
        LlmProvider::Acp => config.effective_acp_model().map(str::to_owned),
        LlmProvider::Openai => {
            let model = config.openai_model.as_deref().unwrap_or("");
            Some(OpenAi::official("placeholder", model).model().to_owned())
        }
        LlmProvider::Gemini => {
            let model = config.gemini_llm_model.as_deref().unwrap_or("");
            Some(OpenAi::gemini("placeholder", model).model().to_owned())
        }
        LlmProvider::Anthropic => {
            let model = config.anthropic_model.as_deref().unwrap_or("");
            Some(Anthropic::new("placeholder", model).model().to_owned())
        }
        LlmProvider::Custom => config.custom_llm_model.clone(),
    }
}

pub fn acp_status(config: &Config, store: &Store) -> RoleStatus {
    let Some(id) = config.effective_acp_model() else {
        return RoleStatus {
            model: None,
            ready: false,
            detail: "ACP 에이전트를 고르지 않음".into(),
        };
    };
    let Some(agent) = acp::find(id) else {
        return RoleStatus {
            model: Some(id.to_owned()),
            ready: false,
            detail: "모르는 ACP 에이전트".into(),
        };
    };
    match agent.missing(&store.dir) {
        Some(todo) => RoleStatus {
            model: Some(agent.id.into()),
            ready: false,
            detail: todo,
        },
        None => RoleStatus {
            model: Some(agent.id.into()),
            ready: true,
            detail: agent.notice().into(),
        },
    }
}

pub fn complete_acp(
    config: &Config,
    store: &Store,
    body: &Value,
) -> Result<(String, Value), InferError> {
    let Some(id) = config.effective_acp_model() else {
        return Err(InferError::Unavailable);
    };
    let Some(agent) = acp::find(id) else {
        return Err(InferError::Unavailable);
    };
    if agent.missing(&store.dir).is_some() {
        return Err(InferError::Unavailable);
    }
    let result = acp::complete(agent, &store.dir, body, ACP_TIMEOUT);
    if let Err(err) = &result {
        let reason = match err {
            AgentError::Login => "login_required",
            AgentError::Refused => "refused",
            AgentError::Cancelled => "cancelled",
            AgentError::Failed(_) => "failed",
        };
        log::warn!("event=agent_failed agent={} reason={reason}", agent.id);
    }
    result
        .map(|reply| (agent.id.to_owned(), reply))
        .map_err(|e| (&e).into())
}

// --- OpenAI Chat Completions JSON ↔ LlmRequest 어댑터 -----------------------

/// OpenAI Chat Completions 부분집합을 코어 `LlmRequest`로 변환한다.
/// 계약: `docs/specs/server.md` "코어 백엔드 재사용과 `/v1/chat/completions` 어댑터".
pub fn to_llm_request(body: &Value) -> Result<LlmRequest, &'static str> {
    let items = body["messages"].as_array().ok_or("bad_request")?;
    let mut system_parts = Vec::new();
    let mut messages = Vec::with_capacity(items.len());
    for item in items {
        let role = item
            .get("role")
            .and_then(Value::as_str)
            .ok_or("bad_request")?;
        let text = item
            .get("content")
            .and_then(Value::as_str)
            .ok_or("bad_request")?;
        match role {
            "system" => system_parts.push(text),
            "user" => messages.push(LlmMessage {
                from_user: true,
                text: text.to_owned(),
            }),
            "assistant" => messages.push(LlmMessage {
                from_user: false,
                text: text.to_owned(),
            }),
            _ => return Err("bad_request"),
        }
    }
    let max_tokens = match body.get("max_tokens") {
        None | Some(Value::Null) => DEFAULT_MAX_TOKENS,
        Some(value) => value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("bad_request")?,
    };
    let json_schema = match body.get("response_format") {
        None | Some(Value::Null) => None,
        Some(format) => {
            let obj = format.as_object().ok_or("bad_request")?;
            match obj.get("type").and_then(Value::as_str) {
                Some("json_object") => None,
                Some("json_schema") => {
                    let schema = obj
                        .get("json_schema")
                        .and_then(|j| j.get("schema"))
                        .filter(|s| !s.is_null())
                        .ok_or("bad_request")?;
                    Some(schema.clone())
                }
                _ => return Err("bad_request"),
            }
        }
    };
    let session_id = match body.get("session_id") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let sid = value.as_str().ok_or("bad_request")?.trim();
            if sid.is_empty() {
                None
            } else if !weft_core::settings::is_valid_header_value(sid) {
                return Err("bad_request");
            } else {
                Some(sid.to_owned())
            }
        }
    };
    Ok(LlmRequest {
        system: system_parts.join("\n"),
        messages,
        max_tokens,
        json_schema,
        session_id,
    })
}

pub fn from_llm_reply(model: &str, reply: &LlmReply) -> Value {
    json!({
        "object": "chat.completion",
        "model": model,
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": reply.text},
            "finish_reason": "stop",
        }],
        "usage": {
            "prompt_tokens": reply.input_tokens,
            "completion_tokens": reply.output_tokens,
            "total_tokens": reply.input_tokens.saturating_add(reply.output_tokens),
        },
    })
}

pub fn map_llm_backend_error(error: &BackendError) -> InferError {
    match error {
        BackendError::Retryable(_) | BackendError::NotConfigured(_) | BackendError::Cancelled => {
            InferError::Unavailable
        }
        BackendError::BlockedByPolicy(_) => InferError::Rejected("local_only_required"),
        e if weft_core::backend::tls::is_tls_permanent_error(e) => {
            InferError::Rejected("tls_error")
        }
        BackendError::Permanent(msg) => {
            let lower = msg.to_ascii_lowercase();
            let context_overflow = [
                "context_length_exceeded",
                "context_too_long",
                "exceed_context_size",
                "maximum context length",
                "prompt is too long",
                "token limit",
            ]
            .iter()
            .any(|needle| lower.contains(needle));
            if context_overflow {
                InferError::Rejected("context_too_long")
            } else {
                InferError::Rejected("bad_request")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_adapter_converts_messages_defaults_and_response_format() {
        let schema = json!({"type": "object", "properties": {"title": {"type": "string"}}});
        let req = to_llm_request(&json!({
            "model": "ignored",
            "messages": [
                {"role": "system", "content": "규칙 1"},
                {"role": "system", "content": "규칙 2"},
                {"role": "user", "content": "안녕"},
                {"role": "assistant", "content": "안녕하세요"},
                {"role": "user", "content": "요약해줘"},
            ],
            "response_format": {
                "type": "json_schema",
                "json_schema": {"name": "summary", "schema": schema},
            }
        }))
        .unwrap();
        assert_eq!(req.system, "규칙 1\n규칙 2");
        assert_eq!(req.max_tokens, 4_096);
        assert_eq!(req.json_schema, Some(schema));
        assert_eq!(req.messages.len(), 3);
        assert!(req.messages[0].from_user);
        assert!(!req.messages[1].from_user);
        assert!(req.messages[2].from_user);

        // json_object -> None
        let req = to_llm_request(&json!({
            "messages": [{"role": "user", "content": "hi"}],
            "max_tokens": 128,
            "response_format": {"type": "json_object"},
        }))
        .unwrap();
        assert_eq!(req.max_tokens, 128);
        assert_eq!(req.json_schema, None);

        // 잘못된 입력들은 bad_request
        for bad in [
            json!({"messages": [{"role": "tool", "content": "x"}]}),
            json!({"messages": [{"role": "user", "content": [{"type": "text", "text": "x"}]}]}),
            json!({"messages": [{"role": "user", "content": "hi"}], "max_tokens": -1}),
            json!({"messages": [{"role": "user", "content": "hi"}], "max_tokens": "10"}),
            json!({"messages": [{"role": "user", "content": "hi"}], "response_format": {"type": "text"}}),
            json!({"messages": [{"role": "user", "content": "hi"}], "response_format": {"type": "json_schema"}}),
        ] {
            assert_eq!(to_llm_request(&bad), Err("bad_request"), "{bad}");
        }

        let reply = from_llm_reply(
            "gpt-6-luna",
            &LlmReply {
                text: "요약 결과".into(),
                input_tokens: 10,
                output_tokens: 25,
            },
        );
        assert_eq!(reply["object"], "chat.completion");
        assert_eq!(reply["model"], "gpt-6-luna");
        assert_eq!(reply["choices"][0]["message"]["role"], "assistant");
        assert_eq!(reply["choices"][0]["message"]["content"], "요약 결과");
        assert_eq!(reply["choices"][0]["finish_reason"], "stop");
        assert_eq!(reply["usage"]["prompt_tokens"], 10);
        assert_eq!(reply["usage"]["completion_tokens"], 25);
        assert_eq!(reply["usage"]["total_tokens"], 35);
    }

    #[test]
    fn maps_cloud_llm_errors_without_leaking_messages() {
        assert_eq!(
            map_llm_backend_error(&BackendError::Retryable("HTTP 503 sk-secret".into())),
            InferError::Unavailable
        );
        assert_eq!(
            map_llm_backend_error(&BackendError::NotConfigured("key")),
            InferError::Unavailable
        );
        assert_eq!(
            map_llm_backend_error(&BackendError::Permanent(
                "HTTP 400 maximum context length exceeded".into()
            )),
            InferError::Rejected("context_too_long")
        );
        assert_eq!(
            map_llm_backend_error(&BackendError::Permanent(
                "HTTP 400 invalid sk-secret".into()
            )),
            InferError::Rejected("bad_request")
        );
    }

    #[test]
    fn real_cloud_custom_llm_forwards_custom_headers_and_session_id() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
            sync::{Arc, Mutex},
            thread,
        };

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen_clone = seen.clone();
        thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut reader = BufReader::new(stream.unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut headers = String::new();
                while reader.read_line(&mut headers).unwrap() > 2 {}
                let len: usize = headers
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(": ")?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.parse().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                let mut body = vec![0u8; len];
                let _ = reader.read_exact(&mut body);
                seen_clone.lock().unwrap().push(headers.to_lowercase());
                let reply = r#"{"choices":[{"message":{"content":"OK"}}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#;
                let _ = write!(
                    reader.get_mut(),
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let config = Config {
            custom_llm_url: Some(format!("http://{addr}/v1")),
            custom_llm_model: Some("go-model".into()),
            custom_llm_headers: vec![
                weft_core::settings::opencode_go_header(),
                weft_core::settings::CustomHeader {
                    name: "x-static".into(),
                    value: "team-1".into(),
                },
            ],
            ..Config::default()
        };
        let (model, backend) = RealCloud.llm(LlmProvider::Custom, &config, &store).unwrap();
        assert_eq!(model, "go-model");

        let req = to_llm_request(&json!({
            "messages": [{"role": "user", "content": "hi"}],
            "session_id": "conv-99",
        }))
        .unwrap();
        assert_eq!(req.session_id.as_deref(), Some("conv-99"));
        assert_eq!(
            backend
                .complete(&req, &weft_core::backend::Cancel::default())
                .unwrap()
                .text,
            "OK"
        );

        let req_no_sid = to_llm_request(&json!({
            "messages": [{"role": "user", "content": "hi"}],
        }))
        .unwrap();
        assert_eq!(req_no_sid.session_id, None);
        backend
            .complete(&req_no_sid, &weft_core::backend::Cancel::default())
            .unwrap();

        let captured = seen.lock().unwrap();
        assert_eq!(captured.len(), 2);
        assert!(captured[0].contains("x-opencode-session: weft-conv-99"));
        assert!(captured[0].contains("x-static: team-1"));
        assert!(!captured[1].contains("x-opencode-session:"));
        assert!(captured[1].contains("x-static: team-1"));

        assert_eq!(
            to_llm_request(&json!({
                "messages": [{"role": "user", "content": "hi"}],
                "session_id": "bad\r\nid",
            })),
            Err("bad_request")
        );
    }

    #[test]
    fn map_llm_backend_error_classifies_tls_separately_from_bad_request() {
        assert_eq!(
            map_llm_backend_error(&BackendError::Permanent(
                "tls: invalid peer certificate: UnknownIssuer".into()
            )),
            InferError::Rejected("tls_error")
        );
        assert_eq!(
            map_llm_backend_error(&BackendError::Permanent("HTTP 401 bad key".into())),
            InferError::Rejected("bad_request")
        );
    }
}
