//! UM-08 통합 테스트: 온디바이스 모델 3대 그룹·하위 설정 API, 공용 화자 구분 자동 배선,
//! `docs/13-model-selection.md` SHA-256 정본 일치, Web `admin.js` 3그룹/필터/설정 VM 검증.

mod speech;

use std::{
    fs,
    io::{Read, Write},
    net::SocketAddr,
    path::Path,
    process::Command as ProcessCommand,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use weft_core::{
    audio::pcm_to_bytes, backend::AudioFormat, diarization::SpeakerTurn,
    settings::OnDeviceModelOptions,
};
use weft_server::{
    MAX_UPLOAD, Service,
    admin::{Command, Snapshot},
    api,
    config::Store,
    infer::{InferError, Inference, RoleStatus},
    models::{self, ModelGroup, Role},
    queue::Job,
};

struct DiarizingFakeInfer {
    stt_model: &'static str,
}

impl Inference for DiarizingFakeInfer {
    fn status(&self, role: Role) -> RoleStatus {
        match role {
            Role::Stt => RoleStatus {
                model: Some(self.stt_model.into()),
                ready: true,
                detail: "준비됨".into(),
            },
            Role::Llm => RoleStatus::default(),
        }
    }

    fn transcribe(&self, _pcm: &[i16], _language: &str) -> Result<String, InferError> {
        Ok("발화 테스트".into())
    }

    fn complete(&self, _body: &Value) -> Result<Value, InferError> {
        Err(InferError::Unavailable)
    }

    fn diarization_enabled(&self, stt_model_id: &str) -> bool {
        stt_model_id == self.stt_model
    }

    fn diarize_wav(&self, wav_path: &Path, _stt_model_id: &str) -> Vec<SpeakerTurn> {
        assert!(wav_path.is_file(), "WAV file must exist during diarization");
        vec![
            SpeakerTurn {
                start_ms: 0,
                end_ms: 1_800,
                speaker_id: 0,
            },
            SpeakerTurn {
                start_ms: 2_500,
                end_ms: 6_000,
                speaker_id: 1,
            },
        ]
    }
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

#[test]
fn catalog_hashes_and_urls_match_docs_13_canonical_text() {
    let docs_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/13-model-selection.md");
    let docs = fs::read_to_string(docs_path).unwrap();
    for model in models::CATALOG {
        for file in model.files {
            assert!(
                docs.contains(file.sha256),
                "docs/13 missing sha256 for {} ({}): {}",
                model.id,
                file.name,
                file.sha256
            );
            assert!(
                docs.contains(file.url),
                "docs/13 missing url for {} ({}): {}",
                model.id,
                file.name,
                file.url
            );
        }
    }
}

#[test]
fn admin_api_updates_model_options_and_diarization_while_blocking_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().into()).unwrap());
    store
        .update(|c| {
            c.users = vec!["me@example.com".into()];
            c.web = true;
        })
        .unwrap();
    let service = Service::open(
        store.clone(),
        Arc::new(DiarizingFakeInfer {
            stt_model: models::TINYASR_MODEL_ID,
        }),
        MAX_UPLOAD,
    )
    .unwrap();

    // 스냅샷 모델 목록이 3대 유형 그룹을 모두 포함한다.
    let snap = service.snapshot();
    assert!(snap.models.iter().any(|m| m.group == ModelGroup::Stt));
    assert!(snap.models.iter().any(|m| m.group == ModelGroup::Llm));
    assert!(
        snap.models
            .iter()
            .any(|m| m.group == ModelGroup::Diarization)
    );
    assert!(snap.models.iter().any(|m| m.group == ModelGroup::Runtime));

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (addr_tx, addr_rx) = std::sync::mpsc::channel();
    let svc = service.clone();
    thread::spawn(move || {
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            addr_tx.send(listener.local_addr().unwrap()).unwrap();
            let _ = axum::serve(listener, api::router(svc)).await;
        });
    });
    let addr = addr_rx.recv().unwrap();

    // 모델 하위 설정 저장 (정규화 확인)
    let mut opts = OnDeviceModelOptions::default();
    opts.tinyasr.language = " ko ".into();
    opts.tinyasr.threads = 6;
    opts.llm.disable_thinking = false;
    opts.llm.context_size = 16_384;
    let payload = serde_json::to_string(&Command::SetModelOptions { options: opts }).unwrap();
    let (status, body) = post_admin_json(addr, &payload);
    assert_eq!(status, 200);
    let reply: Value = serde_json::from_str(&body).unwrap();
    assert!(reply["error"].is_null(), "{reply}");
    let updated: Snapshot = serde_json::from_value(reply["snapshot"].clone()).unwrap();
    assert_eq!(updated.config.model_options.tinyasr.language, "ko");
    assert_eq!(updated.config.model_options.tinyasr.threads, 6);
    assert!(!updated.config.model_options.llm.disable_thinking);
    assert_eq!(updated.config.model_options.llm.context_size, 16_384);

    // 공용 화자 구분 설정 저장 (정규화 확인)
    let diar_payload = serde_json::to_string(&Command::SetDiarizationConfig {
        enabled: true,
        embedding_model: "TITANET".into(),
        threshold: 0.75,
        max_speakers: 4,
        threads: 2,
    })
    .unwrap();
    let (status, body) = post_admin_json(addr, &diar_payload);
    assert_eq!(status, 200);
    let reply: Value = serde_json::from_str(&body).unwrap();
    let updated: Snapshot = serde_json::from_value(reply["snapshot"].clone()).unwrap();
    assert_eq!(updated.config.diarization_embedding_model, "titanet");
    assert_eq!(updated.config.diarization_threshold, 0.75);
    assert_eq!(updated.config.diarization_max_speakers, 4);
    assert_eq!(updated.config.diarization_threads, 2);

    // 웹 API 키 변경은 여전히 403으로 차단된다.
    let secret_payload =
        json!({"set_secret": {"key": "openai", "value": "sk-blocked"}}).to_string();
    let (status, _) = post_admin_json(addr, &secret_payload);
    assert_eq!(status, 403);
}

#[test]
fn queue_auto_wires_diarization_speakers_onto_transcribed_pieces() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().into()).unwrap());
    store
        .update(|c| {
            c.stt_model = Some(models::TINYASR_MODEL_ID.into());
            c.diarization_enabled = true;
        })
        .unwrap();
    let service = Service::open(
        store.clone(),
        Arc::new(DiarizingFakeInfer {
            stt_model: models::TINYASR_MODEL_ID,
        }),
        MAX_UPLOAD,
    )
    .unwrap();

    // 1.5초 음성(화자 0 구간) → 1.2초 무음(발화 분리) → 2.0초 음성(화자 1 구간) → 1.0초 무음
    let mut samples = Vec::new();
    samples.extend(speech::fake_speech(1_500));
    samples.extend(vec![0i16; 19_200]);
    samples.extend(speech::fake_speech(2_000));
    samples.extend(vec![0i16; 16_000]);

    let mut temp = tempfile::NamedTempFile::new().unwrap();
    for chunk in samples.chunks(320) {
        let bytes = pcm_to_bytes(chunk);
        temp.write_all(&(bytes.len() as u32).to_le_bytes()).unwrap();
        temp.write_all(&bytes).unwrap();
    }
    temp.flush().unwrap();

    let job_id = "22222222-3333-4444-8555-666666666601".to_owned();
    let job = Job::new(
        job_id.clone(),
        AudioFormat::Pcm16,
        "ko".into(),
        1_790_000_000_000,
    );
    service.queue.add(job, temp).unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let view = loop {
        if let Some(v) = service.queue.view(&job_id)
            && v["status"] == "done"
        {
            break v;
        }
        assert!(Instant::now() < deadline, "job did not finish");
        thread::sleep(Duration::from_millis(50));
    };
    let segs = view["segments"].as_array().unwrap();
    assert!(segs.len() >= 2, "expected >=2 segments: {view}");
    assert_eq!(segs[0]["speaker_id"].as_i64(), Some(0), "{view}");
    assert_eq!(segs[1]["speaker_id"].as_i64(), Some(1), "{view}");
}

#[test]
fn web_admin_js_renders_three_model_groups_filters_and_saves_options() {
    let check = ProcessCommand::new("node").arg("--version").output();
    if check.is_err() {
        return;
    }
    let js_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("web/admin.js");
    let script = r##"
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");

const js = fs.readFileSync(process.argv[1], "utf8");

class Element {
  constructor(tag, id = "") {
    this.tagName = String(tag).toUpperCase();
    this.id = id;
    this.className = "";
    this.hidden = false;
    this.open = false;
    this.value = "";
    this.checked = false;
    this.disabled = false;
    this.textContent = "";
    this.dataset = {};
    this.attrs = {};
    this.children = [];
    this.listeners = {};
  }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  getAttribute(k) { return this.attrs[k] ?? null; }
  removeAttribute(k) { delete this.attrs[k]; }
  addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); }
  append(...nodes) {
    for (const n of nodes) {
      if (typeof n === "string" || typeof n === "number") {
        this.textContent += String(n);
      } else if (n) {
        this.children.push(n);
      }
    }
  }
  replaceChildren(...nodes) { this.children = []; this.textContent = ""; this.append(...nodes); }
  contains() { return false; }
  querySelector(sel) { return this.querySelectorAll(sel)[0] ?? null; }
  querySelectorAll(sel) {
    const out = [];
    const match = (el) => {
      if (sel === "h2") return el.tagName === "H2";
      if (sel === "span") return el.tagName === "SPAN";
      if (sel === "use") return el.tagName === "USE";
      if (sel === "button") return el.tagName === "BUTTON";
      if (sel === "h1") return el.tagName === "H1";
      if (sel === "details") return el.tagName === "DETAILS";
      if (sel === "form") return el.tagName === "FORM";
      return false;
    };
    const walk = (n) => {
      for (const c of n.children || []) {
        if (match(c)) out.push(c);
        walk(c);
      }
    };
    walk(this);
    return out;
  }
  focus() { doc.activeElement = this; }
}

const byId = new Map();
const getEl = (id) => {
  if (!byId.has(id)) {
    const el = new Element("div", id);
    if (id === "health" || id === "routing-cloud") {
      const svg = new Element("svg"); svg.append(new Element("use"));
      el.append(svg, new Element("span"));
    }
    if (id === "message") { el.append(new Element("span")); el.firstElementChild = el.children[0]; }
    byId.set(id, el);
  }
  return byId.get(id);
};
for (const id of [
  "health","message","dismiss","status-cloud","roles","numbers","facts","models",
  "model-filters","model-filter-all","model-filter-stt","model-filter-llm","model-filter-diarization",
  "diarization-summary","tokens","queue-summary","jobs","logs","all","problems","copy-logs","issue","name",
  "routing-cloud","routing-egress","stt-form","stt-primary","stt-fallbacks","stt-chain-preview",
  "gemini-stt-model","deepgram-model","stt-error","llm-form","llm-primary","llm-fallbacks",
  "llm-chain-preview","openai-model","gemini-llm-model","anthropic-model","custom-llm-section",
  "preset-opencode-go","custom-llm-url","custom-llm-model","custom-headers-list","add-custom-header",
  "custom-preset-note","acp-model","llm-error","limits-form","limits-status","max-queued-jobs",
  "max-pending-audio-minutes","limits-error","secrets","dialog","title","text","secret","copy","no","yes"
]) getEl(id);

const findInTree = (root, id) => {
  if (root.id === id) return root;
  for (const c of root.children || []) {
    const hit = findInTree(c, id);
    if (hit) return hit;
  }
  return null;
};

const modelsView = new Element("section");
modelsView.dataset.view = "models";
modelsView.append(new Element("h1"));
const doc = {
  activeElement: null,
  hidden: false,
  title: "",
  getElementById: (id) => byId.get(id) ?? findInTree(getEl("models"), id),
  createElement: (tag) => new Element(tag),
  createElementNS: (_ns, tag) => new Element(tag),
  querySelectorAll: (sel) => (sel === "[data-view]" ? [modelsView] : []),
};

const sent = [];
const snap = {
  version: "0.1.0", build: "test", health: { level: "ok", text: "정상" },
  config: {
    listen: "127.0.0.1:7443", users: ["me@example.com"], web: true, tokens: [],
    stt_model: "tinyasr", llm_model: "qwen3-4b-q4_k_m",
    stt_primary: "local", stt_fallbacks: [], llm_primary: "local", llm_fallbacks: [],
    custom_llm_headers: [],
    model_options: {
      tinyasr: { language: "ko", threads: 2 },
      cohere: { language: "", use_punct: true, use_itn: true, threads: 0 },
      sense_voice: { language: "auto", use_itn: true, threads: 0 },
      whisper: { language: "", threads: 0 },
      qwen_asr: { language: "", chunk_seconds: 25, threads: 0, hotwords: "" },
      nemotron: { latency_ms: 560, threads: 0 },
      llm: { threads: 0, disable_thinking: true, use_gpu: true, context_size: 8192 },
    },
    diarization_enabled: true, diarization_embedding_model: "campplus",
    diarization_threshold: 0.5, diarization_max_speakers: 0, diarization_threads: 0,
  },
  listen_error: null, runtime: null, active_runtime: null, active_sherpa_runtime: null,
  diarization_ready: true, diarization_detail: "준비됨 (임베딩 campplus)",
  stt: { model: "tinyasr", ready: true, detail: "준비됨" },
  llm: { model: "qwen3-4b-q4_k_m", ready: true, detail: "준비됨" },
  stt_level: "ok", llm_level: "ok", live: 0,
  models: [
    { id: "tinyasr", name: "TinyASR", family: "TinyASR", note: "초경량", size: 100, role: "Stt", group: "Stt", option_key: "tinyasr", runtime_kind: "tiny_asr", installed: true },
    { id: "qwen3-4b-q4_k_m", name: "Qwen3 4B", family: "Qwen", note: "추론", size: 200, role: "Llm", group: "Llm", option_key: "llm", runtime_kind: "llama_server", installed: true },
    { id: "pyannote-segmentation-3.0", name: "pyannote", family: "화자 분할", note: "공용", size: 50, role: null, group: "Diarization", option_key: "diarization", runtime_kind: "sherpa_onnx", installed: true },
  ],
  download: null, last_seen: [], jobs: [], logs: [],
  secrets: { gemini: false, deepgram: false, openai: false, anthropic: false, custom_llm: false },
  queue: { queued: 0, running: 0, pending_audio_ms: 0, overloaded: false },
  cloud_enabled: false,
  egress: { local_only_capable: true, stt_uses_external: false, llm_uses_external: false, llm_uses_acp: false },
  custom_llm_header_views: [],
};

const ctx = vm.createContext({
  document: doc,
  location: { hash: "#models" },
  navigator: { clipboard: { writeText: async () => {} } },
  addEventListener: () => {},
  scrollTo: () => {},
  setTimeout: () => 0,
  fetch: async (_url, init) => {
    sent.push(JSON.parse(init.body));
    return { ok: true, status: 200, json: async () => ({ snapshot: structuredClone(snap), error: null }) };
  },
  Date, Math, JSON, Number, String, Boolean, Error, Promise, RegExp, Object, Array, Set,
});
vm.runInContext(js, ctx);

(async () => {
  await new Promise((r) => setImmediate(r));
  const titles = () => getEl("models").querySelectorAll("h2").map((h) => h.textContent);
  assert.deepEqual(titles(), [
    "전사 모델 (STT)",
    "추론 · 번역 모델 (LLM)",
    "공용 화자 구분 모델 (Diarization)",
  ]);

  // 필터 전환
  getEl("model-filter-stt").onclick();
  assert.deepEqual(titles(), ["전사 모델 (STT)"]);
  getEl("model-filter-llm").onclick();
  assert.deepEqual(titles(), ["추론 · 번역 모델 (LLM)"]);
  getEl("model-filter-diarization").onclick();
  assert.deepEqual(titles(), ["공용 화자 구분 모델 (Diarization)"]);

  // 화자 구분 하위 설정 저장 명령 확인
  const emb = findInTree(getEl("models"), "opt-pyannote-segmentation-3.0-emb");
  emb.value = "titanet";
  const form = getEl("models").querySelector("form");
  await form.onsubmit({ preventDefault() {} });
  const diarCmd = sent.at(-1).set_diarization_config;
  assert.equal(diarCmd.embedding_model, "titanet");
  assert.equal(diarCmd.enabled, true);

  // STT 필터 → TinyASR 하위 설정 저장 명령 확인
  getEl("model-filter-stt").onclick();
  findInTree(getEl("models"), "opt-tinyasr-lang").value = "ja";
  findInTree(getEl("models"), "opt-tinyasr-threads").value = "4";
  await getEl("models").querySelector("form").onsubmit({ preventDefault() {} });
  const optCmd = sent.at(-1).set_model_options;
  assert.equal(optCmd.options.tinyasr.language, "ja");
  assert.equal(optCmd.options.tinyasr.threads, 4);
})().catch((e) => { console.error(e); process.exit(1); });
"##;
    let out = ProcessCommand::new("node")
        .args(["-e", script, js_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "node VM test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
