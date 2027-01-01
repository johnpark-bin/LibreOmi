//! PF-06: 자체 서버 TUI·Web 관리 화면 Custom 조건부 노출, 커스텀 헤더 API 검증,
//! OpenCode Go `x-opencode-session` 전달 및 웹 JS 동작 통합 테스트.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener},
    process::Command as ProcessCommand,
    sync::{Arc, Mutex},
    thread,
};

use serde_json::{Value, json};
use weft_core::settings::{CustomHeader, OPENCODE_GO_BASE_URL, opencode_go_header};
use weft_server::{
    MAX_UPLOAD, Service,
    admin::Command,
    api,
    config::{LlmProvider, SecretKey, Store},
    infer::{InferError, Inference, RoleStatus},
    models::Role,
};

struct NoLocal;

impl Inference for NoLocal {
    fn status(&self, _: Role) -> RoleStatus {
        RoleStatus {
            model: None,
            ready: false,
            detail: "로컬 모델 없음".into(),
        }
    }

    fn transcribe(&self, _: &[i16], _: &str) -> Result<String, InferError> {
        Err(InferError::Unavailable)
    }

    fn complete(&self, _: &Value) -> Result<Value, InferError> {
        Err(InferError::Unavailable)
    }
}

struct Captured {
    addr: SocketAddr,
    headers: Arc<Mutex<Vec<String>>>,
}

fn spawn_openai_stub(expected_requests: usize) -> Captured {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let headers = Arc::new(Mutex::new(Vec::new()));
    let headers_clone = headers.clone();
    thread::spawn(move || {
        for stream in listener.incoming().take(expected_requests) {
            let mut reader = BufReader::new(stream.unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut raw_headers = String::new();
            while reader.read_line(&mut raw_headers).unwrap() > 2 {}
            let len: usize = raw_headers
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
            headers_clone
                .lock()
                .unwrap()
                .push(raw_headers.to_lowercase());
            let reply = r#"{"choices":[{"message":{"content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":3}}"#;
            let _ = write!(
                reader.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
    });
    Captured { addr, headers }
}

fn post_admin_json(addr: SocketAddr, payload: &str) -> (u16, String) {
    let mut stream = std::net::TcpStream::connect(addr).unwrap();
    write!(
        stream,
        "POST /admin/api HTTP/1.1\r\n\
         Host: weft.ts.net\r\n\
         Tailscale-User-Login: me@example.com\r\n\
         X-Weft-Admin: 1\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n{payload}",
        payload.len()
    )
    .unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    let (head, body) = resp.split_once("\r\n\r\n").unwrap();
    let status = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (status, body.to_owned())
}

fn post_chat(addr: SocketAddr, token: &str, body: &Value) -> (u16, Value) {
    let raw = body.to_string();
    let mut stream = std::net::TcpStream::connect(addr).unwrap();
    write!(
        stream,
        "POST /v1/chat/completions HTTP/1.1\r\n\
         Host: 127.0.0.1\r\n\
         Authorization: Bearer {token}\r\n\
         X-Weft-Protocol: 1\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n{raw}",
        raw.len()
    )
    .unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    let (head, resp_body) = resp.split_once("\r\n\r\n").unwrap();
    let status = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (status, serde_json::from_str(resp_body).unwrap())
}

#[test]
fn admin_api_validates_preserves_and_redacts_custom_llm_headers() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().into()).unwrap());
    store
        .update(|c| {
            c.users = vec!["me@example.com".into()];
            c.web = true;
        })
        .unwrap();
    let service = Service::open(store.clone(), Arc::new(NoLocal), MAX_UPLOAD).unwrap();

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let addr = listener.local_addr().unwrap();
    runtime.spawn(axum::serve(listener, api::router(service.clone())).into_future());

    // 1. 정상 저장 (OpenCode Go 프리셋 헤더 + 정적 헤더)
    let ok_payload = json!({
        "set_llm_routing": {
            "primary": "custom",
            "fallbacks": ["local"],
            "openai_model": null,
            "gemini_model": null,
            "anthropic_model": null,
            "custom_url": OPENCODE_GO_BASE_URL,
            "custom_model": "go-1",
            "custom_headers": [
                {"name": "x-opencode-session", "value": "weft-{{session_id}}"},
                {"name": "x-team", "value": "weft"}
            ],
            "acp_model": null
        }
    })
    .to_string();
    let (status, body) = post_admin_json(addr, &ok_payload);
    assert_eq!(status, 200);
    let reply: Value = serde_json::from_str(&body).unwrap();
    assert!(reply["error"].is_null(), "{reply}");
    assert_eq!(
        reply["snapshot"]["config"]["custom_llm_headers"],
        json!([
            {"name": "x-opencode-session", "value": "weft-{{session_id}}"},
            {"name": "x-team", "value": "weft"}
        ])
    );

    // 2. custom_headers 필드를 생략(구 클라이언트 / Custom 숨김 저장)하면 기존 헤더 보존
    let omit_payload = json!({
        "set_llm_routing": {
            "primary": "local",
            "fallbacks": [],
            "openai_model": "gpt-6-luna",
            "gemini_model": null,
            "anthropic_model": null,
            "custom_url": OPENCODE_GO_BASE_URL,
            "custom_model": "go-1",
            "acp_model": null
        }
    })
    .to_string();
    let (status, body) = post_admin_json(addr, &omit_payload);
    assert_eq!(status, 200);
    let reply: Value = serde_json::from_str(&body).unwrap();
    assert!(reply["error"].is_null(), "{reply}");
    assert_eq!(
        reply["snapshot"]["config"]["custom_llm_headers"],
        json!([
            {"name": "x-opencode-session", "value": "weft-{{session_id}}"},
            {"name": "x-team", "value": "weft"}
        ])
    );

    // 3. 예약 헤더(4종)·CR/LF·빈 이름 거부 + 값 원문 비노출 + 기존 헤더 불변
    let canary = "header-value-canary-do-not-expose";
    for (name, value) in [
        ("Authorization", canary.to_owned()),
        ("Host", canary.to_owned()),
        ("Content-Length", canary.to_owned()),
        ("Transfer-Encoding", canary.to_owned()),
        ("X-Injected", format!("{canary}\r\nX-Evil: 1")),
        ("X-Trailing-Lf", format!("{canary}\n")),
        ("", canary.to_owned()),
    ] {
        let cmd = Command::SetLlmRouting {
            primary: LlmProvider::Local,
            fallbacks: vec![],
            openai_model: None,
            gemini_model: None,
            anthropic_model: None,
            custom_url: Some(OPENCODE_GO_BASE_URL.into()),
            custom_model: Some("go-1".into()),
            custom_headers: Some(vec![CustomHeader {
                name: name.into(),
                value: value.clone(),
            }]),
            acp_model: None,
        };
        assert!(!format!("{cmd:?}").contains(canary));

        let payload = serde_json::to_string(&cmd).unwrap();
        let (status, body) = post_admin_json(addr, &payload);
        assert_eq!(status, 200);
        let reply: Value = serde_json::from_str(&body).unwrap();
        let error = reply["error"].as_str().expect("error must be returned");
        assert!(!error.contains(canary), "{name}: {error}");
        assert_eq!(
            store.get().custom_llm_headers.len(),
            2,
            "rejected update must preserve previous headers ({name})"
        );
    }

    // 4. 비밀 키 변경(SetSecret)은 웹 API에서 계속 403 거부
    let secret_payload = serde_json::to_string(&Command::SetSecret {
        key: SecretKey::CustomLlm,
        value: Some("sk-must-be-forbidden".into()),
    })
    .unwrap();
    let (status, _) = post_admin_json(addr, &secret_payload);
    assert_eq!(status, 403);
}

#[test]
fn chat_completions_forwards_opencode_go_session_header_end_to_end() {
    let stub = spawn_openai_stub(2);
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().into()).unwrap());
    let token = store.issue_token("테스트 폰").unwrap();
    let service = Service::open(store, Arc::new(NoLocal), MAX_UPLOAD).unwrap();
    let reply = service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Custom,
        fallbacks: vec![],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: Some(format!("http://{}/v1", stub.addr)),
        custom_model: Some("opencode-go-model".into()),
        custom_headers: Some(vec![
            opencode_go_header(),
            CustomHeader {
                name: "x-workspace".into(),
                value: "alpha".into(),
            },
        ]),
        acp_model: None,
    });
    assert!(reply.error.is_none(), "{reply:?}");

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let addr = listener.local_addr().unwrap();
    runtime.spawn(axum::serve(listener, api::router(service)).into_future());

    // session_id 전달 시 치환된 x-opencode-session과 정적 헤더 모두 전송
    let (status, body) = post_chat(
        addr,
        &token,
        &json!({
            "messages": [{"role": "user", "content": "요약"}],
            "session_id": "conv-42"
        }),
    );
    assert_eq!(status, 200, "{body}");

    // session_id 없으면 동적 헤더는 생략하고 정적 헤더는 유지
    let (status, body) = post_chat(
        addr,
        &token,
        &json!({
            "messages": [{"role": "user", "content": "요약"}]
        }),
    );
    assert_eq!(status, 200, "{body}");

    // CR/LF가 섞인 session_id는 400 거부
    let (status, _) = post_chat(
        addr,
        &token,
        &json!({
            "messages": [{"role": "user", "content": "요약"}],
            "session_id": "bad\r\nid"
        }),
    );
    assert_eq!(status, 400);

    let captured = stub.headers.lock().unwrap();
    assert_eq!(captured.len(), 2);
    assert!(captured[0].contains("x-opencode-session: weft-conv-42"));
    assert!(captured[0].contains("x-workspace: alpha"));
    assert!(!captured[1].contains("x-opencode-session:"));
    assert!(captured[1].contains("x-workspace: alpha"));
}

#[test]
fn web_admin_js_toggles_custom_section_edits_headers_and_preserves_secret_boundary() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let script = r##"
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");

const dir = process.env.WEFT_SERVER_DIR;
const html = fs.readFileSync(`${dir}/web/admin.html`, "utf8");
const js = fs.readFileSync(`${dir}/web/admin.js`, "utf8");

assert.ok(html.includes('id="custom-llm-section" class="custom-section" hidden'));
assert.ok(html.includes('id="preset-opencode-go"'));
assert.ok(html.includes('id="add-custom-header"'));
assert.ok(html.includes("{{session_id}}"));
assert.ok(!html.includes('type="password"'));
assert.ok(!js.includes("set_secret"));

class Element {
  constructor(tag, id = "") {
    this.tagName = tag.toUpperCase();
    this.id = id;
    this.value = "";
    this.textContent = "";
    this.hidden = false;
    this.disabled = false;
    this.className = "";
    this.dataset = {};
    this.attrs = {};
    this.children = [];
    this.listeners = {};
    this.style = {};
    this.scrollTop = 0;
    this.clientHeight = 100;
    this.scrollHeight = 100;
    this.focused = false;
  }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  getAttribute(k) { return this.attrs[k] ?? null; }
  removeAttribute(k) { delete this.attrs[k]; }
  append(...nodes) {
    for (const n of nodes) {
      if (typeof n === "string") this.children.push({ textContent: n, isText: true });
      else if (n) this.children.push(n);
    }
  }
  replaceChildren(...nodes) { this.children = []; this.append(...nodes); }
  addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); }
  dispatch(type, event = {}) {
    for (const fn of this.listeners[type] || []) fn(event);
  }
  contains(node) {
    if (!node) return false;
    if (node === this) return true;
    return this.children.some((c) => typeof c.contains === "function" && c.contains(node));
  }
  querySelector(sel) {
    const all = this.querySelectorAll(sel);
    return all[0] ?? null;
  }
  querySelectorAll(sel) {
    const out = [];
    const match = (el) => {
      if (!el.tagName) return false;
      if (sel === "span") return el.tagName === "SPAN";
      if (sel === "use") return el.tagName === "USE";
      if (sel === "button") return el.tagName === "BUTTON";
      if (sel === "button.danger") return el.tagName === "BUTTON" && el.className.split(" ").includes("danger");
      if (sel === "h1") return el.tagName === "H1";
      return false;
    };
    const walk = (node) => {
      for (const c of node.children || []) {
        if (match(c)) out.push(c);
        walk(c);
      }
    };
    walk(this);
    return out;
  }
  focus() { doc.activeElement = this; this.focused = true; }
}

const elements = new Map();
const getEl = (id) => {
  if (!elements.has(id)) {
    const el = new Element("div", id);
    if (id === "health") { el.append(new Element("svg"), new Element("span")); el.firstChild = el.children[0]; el.children[0].append(new Element("use")); }
    if (id === "message") { el.append(new Element("span")); el.firstElementChild = el.children[0]; }
    if (id === "routing-cloud") { el.append(new Element("svg"), new Element("span")); el.children[0].append(new Element("use")); }
    elements.set(id, el);
  }
  return elements.get(id);
};
for (const id of [
  "health","message","dismiss","status-cloud","roles","numbers","facts","models",
  "tokens","queue-summary","jobs","logs","all","problems","copy-logs","issue","name",
  "routing-cloud","routing-egress","stt-form","stt-primary","stt-fallbacks","stt-chain-preview",
  "gemini-stt-model","deepgram-model","stt-error","llm-form","llm-primary","llm-fallbacks",
  "llm-chain-preview","openai-model","gemini-llm-model","anthropic-model","custom-llm-section",
  "preset-opencode-go","custom-llm-url","custom-llm-model","custom-headers-list","add-custom-header",
  "custom-preset-note","acp-model","llm-error","limits-form","limits-status","max-queued-jobs",
  "max-pending-audio-minutes","limits-error","secrets","dialog","title","text","secret","copy","no","yes"
]) getEl(id);
getEl("custom-llm-section").hidden = true;

const routingView = new Element("section");
routingView.dataset.view = "routing";
routingView.append(new Element("h1"));
const doc = {
  activeElement: null,
  hidden: false,
  title: "",
  getElementById: (id) => {
    if (elements.has(id)) return elements.get(id);
    // 동적으로 생성된 custom-header-name-N / value-N 조회 지원
    const list = getEl("custom-headers-list");
    const findById = (node) => {
      if (node.id === id) return node;
      for (const c of node.children || []) {
        const found = findById(c);
        if (found) return found;
      }
      return null;
    };
    return findById(list);
  },
  createElement: (tag) => new Element(tag),
  createElementNS: (_ns, tag) => new Element(tag),
  querySelectorAll: (sel) => (sel === "[data-view]" ? [routingView] : []),
};

const sentCommands = [];
let mockConfig = {
  listen: "127.0.0.1:7443", users: ["me@example.com"], web: true, tokens: [],
  stt_model: null, llm_model: null, stt_primary: "local", stt_fallbacks: [],
  gemini_stt_model: null, deepgram_model: null, llm_primary: "local", llm_fallbacks: [],
  openai_model: null, gemini_llm_model: null, anthropic_model: null,
  custom_llm_url: "https://saved.example/v1", custom_llm_model: "saved-model",
  custom_llm_headers: [{ name: "x-team", value: "alpha" }], acp_model: null,
  max_queued_jobs: null, max_pending_audio_minutes: null,
};
const makeSnapshot = () => ({
  version: "0.1.0", build: "test", health: { level: "ok", text: "정상" }, config: structuredClone(mockConfig),
  listen_error: null, runtime: null, active_runtime: null,
  stt: { model: null, ready: false, detail: "" }, llm: { model: null, ready: false, detail: "" },
  stt_level: "off", llm_level: "off", live: 0, models: [], download: null, last_seen: [],
  jobs: [], logs: [], secrets: { gemini: false, deepgram: false, openai: false, anthropic: false, custom_llm: false },
  queue: { queued: 0, running: 0, pending_audio_ms: 0, overloaded: false }, cloud_enabled: false,
  egress: { local_only_capable: true, stt_uses_external: false, llm_uses_external: false, llm_uses_acp: false },
});

const ctx = vm.createContext({
  document: doc,
  location: { hash: "#routing" },
  navigator: { clipboard: { writeText: async () => {} } },
  addEventListener: () => {},
  scrollTo: () => {},
  setTimeout: () => 0,
  fetch: async (_url, init) => {
    const cmd = JSON.parse(init.body);
    sentCommands.push(cmd);
    return { ok: true, status: 200, json: async () => ({ snapshot: makeSnapshot(), error: null }) };
  },
  Date, Math, JSON, Number, String, Boolean, Error, Promise, RegExp, Object, Array,
});

vm.runInContext(js, ctx);

(async () => {
  await new Promise((r) => setImmediate(r));
  // 1. 기본 local 상태에서는 Custom 섹션 숨김
  assert.equal(getEl("custom-llm-section").hidden, true);

  // 2. 숨긴 상태에서 저장 시 기존 custom_llm_url/model 보존 + custom_headers: null
  await getEl("llm-form").onsubmit({ preventDefault() {} });
  const hiddenSave = sentCommands.at(-1).set_llm_routing;
  assert.equal(hiddenSave.custom_url, "https://saved.example/v1");
  assert.equal(hiddenSave.custom_model, "saved-model");
  assert.equal(hiddenSave.custom_headers, null);

  // 3. Fallback에 custom 입력 시 섹션 즉시 표시
  getEl("llm-fallbacks").value = "custom";
  getEl("llm-form").dispatch("input");
  assert.equal(getEl("custom-llm-section").hidden, false);

  // 4. OpenCode Go 프리셋 적용: URL 설정, x-opencode-session 추가, 기존 x-team 보존
  getEl("preset-opencode-go").onclick();
  assert.equal(getEl("custom-llm-url").value, "https://opencode.ai/inference/go/openai/v1");
  assert.equal(getEl("custom-preset-note").hidden, false);

  // 5. 헤더 추가 후 예약 헤더 입력 시 오류 표시 + 값 원문 비노출
  getEl("add-custom-header").onclick();
  const badName = doc.getElementById("custom-header-name-2");
  const badVal = doc.getElementById("custom-header-value-2");
  badName.value = "Authorization";
  badName.dispatch("input");
  badVal.value = "canary-secret-123";
  badVal.dispatch("input");
  const beforeLen = sentCommands.length;
  await getEl("llm-form").onsubmit({ preventDefault() {} });
  assert.equal(sentCommands.length, beforeLen);
  assert.equal(getEl("llm-error").hidden, false);
  assert.ok(!getEl("llm-error").textContent.includes("canary-secret-123"));

  // 6. 잘못된 헤더 삭제 후 정상 저장 시 OpenCode Go + 기존 x-team 전달
  const removeButtons = getEl("custom-headers-list").querySelectorAll("button.danger");
  assert.equal(removeButtons.length, 3);
  removeButtons[2].onclick();
  await getEl("llm-form").onsubmit({ preventDefault() {} });
  const saved = sentCommands.at(-1).set_llm_routing;
  assert.deepEqual(saved.custom_headers, [
    { name: "x-team", value: "alpha" },
    { name: "x-opencode-session", value: "weft-{{session_id}}" },
  ]);

  // 7. primary를 openai로 바꾸고 fallback 비우면 다시 숨김
  getEl("llm-primary").value = "openai";
  getEl("llm-fallbacks").value = "";
  getEl("llm-form").dispatch("change");
  assert.equal(getEl("custom-llm-section").hidden, true);
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
"##;

    let output = ProcessCommand::new("node")
        .env("WEFT_SERVER_DIR", manifest_dir)
        .arg("-e")
        .arg(script)
        .output()
        .expect("node must be available to run web admin.js test");
    assert!(
        output.status.success(),
        "node check failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
