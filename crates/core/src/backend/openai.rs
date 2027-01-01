//! OpenAI 호환 Chat Completions. Gemini, 자체 서버, 직접 입력한 주소가 함께 쓴다.
//! 형식 확인(2026-12-24): <https://aistudio.google.com/docs/openai>,
//! <https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create>

use std::time::Duration;

use serde_json::{Value, json};

use super::{
    BackendError, BackendResult, Cancel, LlmBackend, LlmReply, LlmRequest,
    http::{bearer, cancellable, is_rejected_shape, read_json, try_agent, try_agent_no_proxy},
    server::{LOCAL_ONLY_HEADER, PROTOCOL_HEADER},
};
use crate::settings::{CustomHeader, SESSION_ID_PLACEHOLDER, validate_custom_header};

/// 가장 싸고 빠른 현재 모델. 근거는 docs/13-model-selection.md §4.
pub const OPENAI_MODEL: &str = "gpt-6-luna";
const OPENAI_URL: &str = "https://api.openai.com/v1";
pub const GEMINI_MODEL: &str = "gemini-3.5-flash-lite";
const GEMINI_URL: &str = "https://generativelanguage.googleapis.com/v1beta/openai";
const TIMEOUT: Duration = Duration::from_secs(120);
const LIST_TIMEOUT: Duration = Duration::from_secs(30);

pub struct OpenAi {
    url: String,
    key: String,
    model: String,
    missing: Option<&'static str>,
    /// 사고 토큰도 `max_tokens`에서 나간다. 답이 잘리지 않게 더해 보내는 여유분.
    thinking_room: u32,
    max_input_chars: usize,
    /// OpenAI 본가. 출력 상한의 새 이름을 쓰고 대화를 저장하지 말라고 적는다.
    reasoning: bool,
    /// 자체 서버만 받는 버전 헤더를 붙인다.
    own_server: bool,
    /// `PrivateOnly` 모드에서 서버에 로컬 전용 강제 헤더를 붙인다.
    local_only: bool,
    /// loopback 추론 요청에서 환경변수 프록시를 무시한다(`DeviceOnly` 유출 방지).
    no_proxy: bool,
    custom_headers: Vec<CustomHeader>,
    header_error: Option<&'static str>,
    timeout: Duration,
}

impl OpenAi {
    /// `model`이 비어 있으면 [`GEMINI_MODEL`].
    pub fn gemini(key: &str, model: &str) -> Self {
        let model = if model.trim().is_empty() {
            GEMINI_MODEL
        } else {
            model
        };
        Self {
            missing: key.trim().is_empty().then_some("key"),
            thinking_room: 4_096,
            // 100만 토큰 문맥의 절반 아래.
            max_input_chars: 400_000,
            ..Self::custom(GEMINI_URL, key, model)
        }
    }

    /// `model`이 비어 있으면 [`OPENAI_MODEL`].
    pub fn official(key: &str, model: &str) -> Self {
        let model = if model.trim().is_empty() {
            OPENAI_MODEL
        } else {
            model
        };
        Self {
            missing: key.trim().is_empty().then_some("key"),
            thinking_room: 4_096,
            // 27만 토큰을 넘으면 단가가 오른다. 한국어 한 글자를 한 토큰으로 잡는다.
            max_input_chars: 200_000,
            reasoning: true,
            ..Self::custom(OPENAI_URL, key, model)
        }
    }

    /// `/v1`까지 담은 주소. 키는 비어 있어도 된다.
    pub fn custom(url: &str, key: &str, model: &str) -> Self {
        let url = url.trim().trim_end_matches('/');
        let missing = if url.is_empty() {
            Some("address")
        } else {
            model.trim().is_empty().then_some("model")
        };
        Self {
            url: url.to_owned(),
            key: key.trim().to_owned(),
            model: model.trim().to_owned(),
            missing,
            thinking_room: 0,
            // ponytail: 모델의 문맥 길이를 모르므로 32k 토큰에 한국어가 들어가는 값으로 둔다.
            // 모자라면 설정으로 받는다.
            max_input_chars: 24_000,
            reasoning: false,
            own_server: false,
            local_only: false,
            no_proxy: false,
            custom_headers: Vec::new(),
            header_error: None,
            timeout: TIMEOUT,
        }
    }

    /// 자체 서버. `url`은 `http(s)://호스트[:포트]`이고 모델은 서버가 고른다.
    pub fn server(url: &str, token: &str) -> Self {
        let url = url.trim().trim_end_matches('/');
        let missing = if url.is_empty() {
            Some("address")
        } else {
            token.trim().is_empty().then_some("token")
        };
        Self {
            missing,
            own_server: true,
            // 서버의 문맥은 답까지 16,384토큰이다 (docs/specs/server.md).
            max_input_chars: 16_000,
            ..Self::custom(&format!("{url}/v1"), token, "server")
        }
    }

    /// `PrivateOnly` 모드에서 `X-Weft-Local-Only: 1` 헤더를 붙인다.
    pub fn with_local_only(mut self, local_only: bool) -> Self {
        self.local_only = local_only;
        self
    }

    /// 환경변수 프록시(`HTTP_PROXY`/`ALL_PROXY`)를 무시한다. 로컬 `127.0.0.1` 추론 전용.
    pub fn without_proxy(mut self) -> Self {
        self.no_proxy = true;
        self
    }

    /// 커스텀 HTTP 헤더를 붙인다. 저장 검증을 우회해도 전송 전에 다시 검증한다.
    pub fn with_headers(mut self, headers: Vec<CustomHeader>) -> Self {
        self.custom_headers.clear();
        self.header_error = None;
        for header in headers {
            if let Err(err) = validate_custom_header(&header.name, &header.value) {
                self.header_error = Some(err);
                return self;
            }
            self.custom_headers.push(header);
        }
        self
    }

    fn resolve_custom_headers(
        &self,
        session_id: Option<&str>,
    ) -> BackendResult<Vec<(String, String)>> {
        if let Some(err) = self.header_error {
            return Err(BackendError::Permanent(format!(
                "invalid custom header: {err}"
            )));
        }
        let sid = session_id.map(str::trim).filter(|s| !s.is_empty());
        let mut resolved = Vec::with_capacity(self.custom_headers.len());
        for header in &self.custom_headers {
            let value = if header.value.contains(SESSION_ID_PLACEHOLDER) {
                let Some(sid) = sid else {
                    // 세션 ID가 없는 조회(`/models` 등)에서는 동적 헤더를 생략한다.
                    continue;
                };
                let value = header.value.replace(SESSION_ID_PLACEHOLDER, sid);
                if let Err(err) = validate_custom_header(&header.name, &value) {
                    return Err(BackendError::Permanent(format!(
                        "invalid custom header: {err}"
                    )));
                }
                value
            } else {
                header.value.clone()
            };
            resolved.push((header.name.clone(), value));
        }
        Ok(resolved)
    }

    /// 사용량을 셀 때 쓰는 이름.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// 고를 수 있는 모델의 이름. 모델을 정하기 전에도 부를 수 있다.
    pub fn models(&self, cancel: &Cancel) -> BackendResult<Vec<String>> {
        if self.url.is_empty() {
            return Err(BackendError::NotConfigured("address"));
        }
        if let Some(missing @ ("key" | "token")) = self.missing {
            return Err(BackendError::NotConfigured(missing));
        }
        let custom_headers = self.resolve_custom_headers(None)?;
        let http_agent = if self.no_proxy {
            try_agent_no_proxy(LIST_TIMEOUT)?
        } else {
            try_agent(LIST_TIMEOUT)?
        };
        let mut request = http_agent.get(format!("{}/models", self.url));
        if !self.key.is_empty() {
            request = request.header("Authorization", bearer(&self.key));
        }
        for (name, value) in custom_headers {
            request = request.header(&name, &value);
        }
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

    fn send(
        &self,
        body: &Value,
        session_id: Option<&str>,
        cancel: &Cancel,
    ) -> BackendResult<Value> {
        let custom_headers = self.resolve_custom_headers(session_id)?;
        let http_agent = if self.no_proxy {
            try_agent_no_proxy(self.timeout)?
        } else {
            try_agent(self.timeout)?
        };
        let mut request = http_agent.post(format!("{}/chat/completions", self.url));
        if !self.key.is_empty() {
            request = request.header("Authorization", bearer(&self.key));
        }
        if self.own_server {
            request = request.header(PROTOCOL_HEADER.0, PROTOCOL_HEADER.1);
            if self.local_only {
                request = request.header(LOCAL_ONLY_HEADER.0, LOCAL_ONLY_HEADER.1);
            }
        }
        for (name, value) in custom_headers {
            request = request.header(&name, &value);
        }
        let body = body.clone();
        cancellable(cancel, move || read_json(request.send_json(body)))
    }
}

impl LlmBackend for OpenAi {
    fn complete(&self, request: &LlmRequest, cancel: &Cancel) -> BackendResult<LlmReply> {
        if let Some(missing) = self.missing {
            return Err(BackendError::NotConfigured(missing));
        }
        let mut messages = Vec::new();
        if !request.system.is_empty() {
            messages.push(json!({"role": "system", "content": request.system}));
        }
        messages.extend(request.messages.iter().map(
            |m| json!({"role": if m.from_user { "user" } else { "assistant" }, "content": m.text}),
        ));
        let max_tokens = request.max_tokens + self.thinking_room;
        let mut body = json!({"model": self.model, "messages": messages, "max_tokens": max_tokens});
        if self.reasoning {
            body = json!({
                "model": self.model,
                "messages": messages,
                "max_completion_tokens": max_tokens,
                "store": false,
            });
        }
        if let Some(schema) = &request.json_schema {
            body["response_format"] = json!({
                "type": "json_schema",
                "json_schema": {"name": "reply", "strict": true, "schema": schema},
            });
        }
        let fields = body.as_object_mut().expect("object");
        let session_id = request.session_id.as_deref();
        let reply = loop {
            match self.send(&Value::Object(fields.clone()), session_id, cancel) {
                // OpenAI의 추론 모델은 옛 이름을 거부하고, 다른 호환 서버는 새 이름을 모른다.
                Err(BackendError::Permanent(m))
                    if m.contains("max_completion_tokens") && fields.contains_key("max_tokens") =>
                {
                    fields.remove("max_tokens");
                    fields.insert("max_completion_tokens".into(), max_tokens.into());
                }
                Err(e) if is_rejected_shape(&e) && fields.remove("response_format").is_some() => {
                    log::info!("llm schema=rejected retry=plain");
                }
                other => break other?,
            }
        };
        parse(&reply)
    }

    fn max_input_chars(&self) -> usize {
        self.max_input_chars
    }
}

fn parse(reply: &Value) -> BackendResult<LlmReply> {
    let text = reply
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if text.trim().is_empty() {
        return Err(BackendError::Permanent("reply has no text".into()));
    }
    let count = |path: &str| reply.pointer(path).and_then(Value::as_u64).unwrap_or(0);
    let input_tokens = count("/usage/prompt_tokens");
    Ok(LlmReply {
        text: text.to_owned(),
        input_tokens,
        // 사고 토큰을 합계에만 넣는 서버가 있어 큰 쪽을 쓴다.
        output_tokens: count("/usage/completion_tokens")
            .max(count("/usage/total_tokens").saturating_sub(input_tokens)),
    })
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Instant};

    use super::{
        super::{
            LlmMessage,
            http::fake::{ok, serve},
        },
        *,
    };

    fn request(json_schema: Option<Value>) -> LlmRequest {
        LlmRequest {
            system: "s".into(),
            messages: vec![LlmMessage {
                from_user: true,
                text: "q".into(),
            }],
            max_tokens: 10,
            json_schema,
            session_id: None,
        }
    }

    fn reply() -> (u16, String, String) {
        ok(json!({
            "choices": [{"message": {"content": "답"}}],
            "usage": {"prompt_tokens": 5, "completion_tokens": 2, "total_tokens": 10},
        }))
    }

    #[test]
    fn completes_and_counts_thinking_as_output() {
        let server = serve(|_| reply());
        let mut llm = OpenAi::gemini("k", "");
        llm.url = server.url.clone();
        let got = llm
            .complete(
                &request(Some(json!({"type": "object"}))),
                &Cancel::default(),
            )
            .unwrap();
        assert_eq!((got.input_tokens, got.output_tokens), (5, 5));
        assert_eq!(got.text, "답");
        let sent = server.request(0);
        assert_eq!(sent.line, "POST /chat/completions");
        assert_eq!(sent.header("authorization"), Some("Bearer k"));
        let body = sent.json();
        assert_eq!(body["model"], GEMINI_MODEL);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["response_format"]["type"], "json_schema");
    }

    #[test]
    fn openai_uses_the_new_limit_and_asks_not_to_store() {
        let server = serve(|_| reply());
        let mut llm = OpenAi::official("k", " ");
        llm.url = server.url.clone();
        llm.complete(&request(None), &Cancel::default()).unwrap();
        let body = server.request(0).json();
        assert_eq!(
            (&body["model"], &body["store"]),
            (&json!(OPENAI_MODEL), &json!(false))
        );
        assert_eq!(body["max_completion_tokens"], 10 + 4_096);
        assert_eq!(body.get("max_tokens"), None);
        let no_key = OpenAi::official("", "").complete(&request(None), &Cancel::default());
        assert_eq!(no_key.unwrap_err(), BackendError::NotConfigured("key"));
    }

    #[test]
    fn a_rejected_schema_is_dropped_once() {
        let server = serve(|r| {
            if r.json().get("response_format").is_some() {
                (400, String::new(), "{}".into())
            } else {
                reply()
            }
        });
        let llm = OpenAi::custom(&format!("{}/v1/", server.url), "", "m");
        llm.complete(&request(Some(json!({}))), &Cancel::default())
            .unwrap();
        assert_eq!(server.lines(), ["POST /v1/chat/completions"; 2]);
        assert_eq!(server.request(0).header("authorization"), None);

        let server = serve(|_| (400, String::new(), "{}".into()));
        let llm = OpenAi::custom(&server.url, "", "m");
        let got = llm.complete(&request(Some(json!({}))), &Cancel::default());
        assert!(matches!(got, Err(BackendError::Permanent(_))));
        assert_eq!(server.lines().len(), 2);
    }

    #[test]
    fn falls_back_to_the_newer_token_limit_name() {
        let server = serve(|r| {
            if r.json().get("max_tokens").is_some() {
                let body = json!({"error": {"message": "Use 'max_completion_tokens' instead."}});
                (400, String::new(), body.to_string())
            } else {
                reply()
            }
        });
        let llm = OpenAi::custom(&server.url, "", "m");
        llm.complete(&request(None), &Cancel::default()).unwrap();
        assert_eq!(server.request(1).json()["max_completion_tokens"], 10);
    }

    #[test]
    fn failures_are_classified_and_not_repeated() {
        for (status, retryable) in [(503, true), (429, true), (401, false)] {
            let server = serve(move |_| (status, String::new(), "{}".into()));
            let got = OpenAi::custom(&server.url, "", "m")
                .complete(&request(Some(json!({}))), &Cancel::default());
            assert_eq!(matches!(got, Err(BackendError::Retryable(_))), retryable);
            assert_eq!(server.lines().len(), 1);
        }
        let server = serve(|_| ok(json!({"choices": []})));
        let got = OpenAi::custom(&server.url, "", "m").complete(&request(None), &Cancel::default());
        assert!(matches!(got, Err(BackendError::Permanent(_))));
    }

    #[test]
    fn times_out_and_cancels() {
        let slow = || {
            serve(|_| {
                thread::sleep(Duration::from_secs(3));
                reply()
            })
        };
        let server = slow();
        let mut llm = OpenAi::custom(&server.url, "", "m");
        llm.timeout = Duration::from_millis(100);
        let got = llm.complete(&request(None), &Cancel::default());
        assert!(matches!(got, Err(BackendError::Retryable(_))));

        let server = slow();
        let cancel = Cancel::default();
        let other = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            other.cancel();
        });
        let started = Instant::now();
        let got = OpenAi::custom(&server.url, "", "m").complete(&request(None), &cancel);
        assert_eq!(got, Err(BackendError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn nothing_is_sent_without_configuration() {
        let server = serve(|_| reply());
        let mut no_key = OpenAi::gemini(" ", "");
        no_key.url = server.url.clone();
        for (llm, missing) in [
            (no_key, "key"),
            (OpenAi::custom(&server.url, "k", ""), "model"),
            (OpenAi::custom(" ", "k", "m"), "address"),
            (OpenAi::server(&server.url, ""), "token"),
            (OpenAi::server("", "t"), "address"),
        ] {
            assert_eq!(
                llm.complete(&request(None), &Cancel::default()),
                Err(BackendError::NotConfigured(missing))
            );
        }
        assert!(server.lines().is_empty());
    }

    #[test]
    fn lists_models_before_one_is_chosen() {
        let server = serve(|r| match r.header("authorization") {
            Some("Bearer k") => ok(json!({"data": [{"id": "b"}, {"name": "x"}, {"id": "a"}]})),
            _ => (401, String::new(), "{}".into()),
        });
        let list = |url: &str, key| OpenAi::custom(url, key, "").models(&Cancel::default());
        assert_eq!(list(&server.url, "k").unwrap(), ["b", "a"]);
        assert_eq!(server.lines(), ["GET /models"]);
        assert!(matches!(
            list(&server.url, ""),
            Err(BackendError::Permanent(_))
        ));
        assert_eq!(list(" ", "k"), Err(BackendError::NotConfigured("address")));
    }

    #[test]
    fn own_server_gets_the_protocol_header() {
        let server = serve(|_| reply());
        OpenAi::server(&format!("{}/", server.url), "t")
            .complete(&request(None), &Cancel::default())
            .unwrap();
        let sent = server.request(0);
        assert_eq!(sent.line, "POST /v1/chat/completions");
        assert_eq!(sent.header("x-weft-protocol"), Some("1"));
        assert_eq!(sent.header("authorization"), Some("Bearer t"));
    }

    #[test]
    fn custom_headers_substitute_session_id_and_skip_dynamic_on_models() {
        let server = serve(|r| {
            if r.line == "GET /models" {
                ok(json!({"data": [{"id": "m1"}, {"id": "   "}]}))
            } else {
                reply()
            }
        });
        let headers = vec![
            CustomHeader {
                name: "x-opencode-session".into(),
                value: "weft-{{session_id}}".into(),
            },
            CustomHeader {
                name: "x-static".into(),
                value: "static-val".into(),
            },
        ];
        let llm = OpenAi::custom(&server.url, "k", "m").with_headers(headers);

        // models()는 정적 헤더만 보내고 동적 {{session_id}} 헤더는 생략한다.
        assert_eq!(llm.models(&Cancel::default()).unwrap(), ["m1"]);
        let models_req = server.request(0);
        assert_eq!(models_req.header("x-static"), Some("static-val"));
        assert_eq!(models_req.header("x-opencode-session"), None);

        // session_id가 없으면 동적 헤더 생략.
        llm.complete(&request(None), &Cancel::default()).unwrap();
        let req_no_sid = server.request(1);
        assert_eq!(req_no_sid.header("x-static"), Some("static-val"));
        assert_eq!(req_no_sid.header("x-opencode-session"), None);

        // session_id가 있으면 치환된 값을 전달.
        let mut req_sid = request(None);
        req_sid.session_id = Some("conv-42".into());
        llm.complete(&req_sid, &Cancel::default()).unwrap();
        let sent = server.request(2);
        assert_eq!(sent.header("x-static"), Some("static-val"));
        assert_eq!(sent.header("x-opencode-session"), Some("weft-conv-42"));
    }

    #[test]
    fn invalid_custom_headers_and_errors_never_leak_header_values() {
        let canary = "super-secret-header-value-canary";
        let server = serve(|_| {
            (
                401,
                String::new(),
                r#"{"error":{"message":"denied"}}"#.into(),
            )
        });

        // 잘못된 헤더는 요청을 전혀 보내지 않고 거부되며 값 원문을 오류에 넣지 않는다.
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
            let llm = OpenAi::custom(&server.url, "", "m").with_headers(vec![bad]);
            let err = llm
                .complete(&request(None), &Cancel::default())
                .unwrap_err()
                .to_string();
            assert!(!err.contains(canary), "{err}");
            let err_models = llm.models(&Cancel::default()).unwrap_err().to_string();
            assert!(!err_models.contains(canary), "{err_models}");
        }
        assert!(server.lines().is_empty());

        // 유효한 커스텀 헤더라도 401/연결 실패 오류에 값 원문이 새지 않는다.
        let llm = OpenAi::custom(&server.url, "", "m").with_headers(vec![CustomHeader {
            name: "x-secret-tag".into(),
            value: canary.into(),
        }]);
        let err = llm
            .complete(&request(None), &Cancel::default())
            .unwrap_err()
            .to_string();
        assert!(!err.contains(canary), "{err}");

        // session_id 안에 CR/LF가 들어와도 치환 후 재검증으로 차단한다.
        let llm_dyn = OpenAi::custom(&server.url, "", "m").with_headers(vec![CustomHeader {
            name: "x-opencode-session".into(),
            value: "weft-{{session_id}}".into(),
        }]);
        let mut injected = request(None);
        injected.session_id = Some(format!("{canary}\r\nX-Evil: 1"));
        let err = llm_dyn
            .complete(&injected, &Cancel::default())
            .unwrap_err()
            .to_string();
        assert!(!err.contains(canary), "{err}");
    }

    #[test]
    fn official_and_gemini_models_require_keys_and_hit_expected_paths() {
        let server = serve(|_| ok(json!({"data": [{"id": "m-a"}, {"id": "m-b"}]})));
        let mut official = OpenAi::official("k", "");
        official.url = server.url.clone();
        assert_eq!(official.models(&Cancel::default()).unwrap(), ["m-a", "m-b"]);
        assert_eq!(server.request(0).header("authorization"), Some("Bearer k"));

        let mut gemini = OpenAi::gemini("g", "");
        gemini.url = server.url.clone();
        assert_eq!(gemini.models(&Cancel::default()).unwrap(), ["m-a", "m-b"]);
        assert_eq!(server.request(1).header("authorization"), Some("Bearer g"));

        assert_eq!(
            OpenAi::official("", "").models(&Cancel::default()),
            Err(BackendError::NotConfigured("key"))
        );
        assert_eq!(
            OpenAi::gemini("", "").models(&Cancel::default()),
            Err(BackendError::NotConfigured("key"))
        );
        assert_eq!(
            OpenAi::server(&server.url, "").models(&Cancel::default()),
            Err(BackendError::NotConfigured("token"))
        );
        assert_eq!(server.lines().len(), 2);
        assert_eq!(OPENAI_URL, "https://api.openai.com/v1");
        assert_eq!(
            GEMINI_URL,
            "https://generativelanguage.googleapis.com/v1beta/openai"
        );
    }
}
