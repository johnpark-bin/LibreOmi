"use strict";
// 화면의 기준: docs/14-server-ui-guide.md. 서버가 준 글은 언제나 textContent로만 넣는다.
const $ = (id) => document.getElementById(id);
const drawn = {};
let snapshot = null;
let onlyProblems = false;

const ICONS = { ok: "circle-check", busy: "hourglass", warn: "triangle-exclamation-point", error: "circle-x", off: "circle" };

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  use.setAttribute("href", `#i-${name}`);
  svg.append(use);
  return svg;
}

function make(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  const { level, ...rest } = props;
  if (level) node.dataset.level = level;
  Object.assign(node, rest);
  node.append(...children.filter((child) => child != null));
  return node;
}

const state = (level, text) => make("span", { className: "state", level }, icon(ICONS[level]), text);

/** 목록의 한 줄. 상태는 제목 아래에, 버튼은 끝에 둔다. */
function row(title, { detail, level, text, progress, action }) {
  const words = make("div", { className: "words" }, make("b", {}, title));
  if (detail) words.append(make("small", {}, detail));
  if (text) words.append(state(level, text));
  if (progress !== undefined) {
    const bar = make("progress", { max: 1, value: progress });
    bar.setAttribute("aria-label", `${title} 진행률`);
    words.append(bar);
  }
  return make("li", {}, words, action && make("div", { className: "actions" }, action));
}

function button(text, target, onclick, { className = "", symbol } = {}) {
  const node = make("button", { className, onclick }, symbol && icon(symbol), text);
  node.setAttribute("aria-label", `${target} ${text}`);
  return node;
}

const empty = (symbol, text) => make("li", { className: "empty" }, icon(symbol), text);

// 바뀐 묶음만 다시 그리고, 초점은 같은 이름의 버튼에 돌려준다.
function draw(id, data, children) {
  const key = JSON.stringify(data);
  if (drawn[id] === key) return;
  drawn[id] = key;
  const box = $(id);
  const focused = box.contains(document.activeElement) ? document.activeElement.getAttribute("aria-label") : null;
  box.replaceChildren(...children());
  if (focused) [...box.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === focused)?.focus();
}

function ago(ms) {
  if (!ms) return "없음";
  const minutes = Math.floor((Date.now() - ms) / 60000);
  if (minutes < 1) return "방금";
  if (minutes < 60) return `${minutes}분 전`;
  if (minutes < 1440) return `${Math.floor(minutes / 60)}시간 전`;
  return new Date(ms).toLocaleDateString("ko-KR", { dateStyle: "medium" });
}

const size = (bytes) => (bytes < 1e9 ? `${Math.round(bytes / 1e6)} MB` : `${(bytes / 1e9).toFixed(1)} GB`);
const percent = (ratio) => `${Math.floor(ratio * 100)}%`;
const formatAudio = (ms = 0) => {
  const secs = Math.floor(ms / 1000);
  if (secs < 60) return `${secs}초`;
  const mins = Math.floor(secs / 60);
  const rem = secs % 60;
  if (mins < 60) return `${mins}분 ${rem}초`;
  return `${Math.floor(mins / 60)}시간 ${mins % 60}분`;
};
const optValue = (id) => {
  const trimmed = $(id).value.trim();
  return trimmed === "" ? null : trimmed;
};
const STT_PROVIDERS = ["local", "gemini", "deepgram"];
const LLM_PROVIDERS = ["local", "acp", "openai", "gemini", "anthropic", "custom"];
const OPENCODE_GO_URL = "https://opencode.ai/inference/go/openai/v1";
const OPENCODE_GO_SESSION_HEADER = "x-opencode-session";
const OPENCODE_GO_SESSION_VALUE = "weft-{{session_id}}";
const RESERVED_HEADERS = ["authorization", "host", "content-length", "transfer-encoding"];
const HTTP_TOKEN_RE = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
const HEADER_VALUE_RE = /^[\x20-\x7e]*$/;
const dirty = { stt: false, llm: false, limits: false };
let customHeadersDraft = [];

function llmUsesCustom(primary, fallbacksText) {
  if (primary === "custom") return true;
  return fallbacksText.split(",").map((s) => s.trim().toLowerCase()).includes("custom");
}

function validateCustomHeaders(headers) {
  for (const header of headers) {
    const name = header.name;
    const value = header.value;
    if (!name) return "헤더 이름을 입력해야 합니다";
    if (!HTTP_TOKEN_RE.test(name)) return "헤더 이름에 사용할 수 없는 문자가 있습니다";
    if (RESERVED_HEADERS.includes(name.toLowerCase())) {
      return "Authorization, Host, Content-Length, Transfer-Encoding 예약 헤더는 사용할 수 없습니다";
    }
    if (!HEADER_VALUE_RE.test(value)) {
      return "헤더 값에 줄바꿈이나 허용되지 않는 문자가 있습니다";
    }
  }
  return null;
}

function updateCustomVisibility() {
  const section = $("custom-llm-section");
  if (!section) return;
  section.hidden = !llmUsesCustom($("llm-primary").value, $("llm-fallbacks").value);
}

function headerBadgeText(header) {
  if (!header.configured || header.isPublic) return "";
  if (header.name.trim().toLowerCase() !== header.originalName.trim().toLowerCase()) return "";
  if (header.value.length > 0) return "새 값으로 교체 예정";
  return header.hasSessionPlaceholder ? "설정됨 ({{session_id}})" : "설정됨";
}

function normalizeHeaderViews(rawViews, fallbackHeaders) {
  const source = Array.isArray(rawViews)
    ? rawViews
    : (fallbackHeaders ?? []).map((h) => ({
      name: h.name ?? "",
      public_value: h.value === OPENCODE_GO_SESSION_VALUE ? h.value : "",
      configured: Boolean(h.value),
      has_session_placeholder: String(h.value ?? "").includes("{{session_id}}"),
    }));
  return source.map((v) => {
    const isPublic = v.public_value === OPENCODE_GO_SESSION_VALUE;
    return {
      name: v.name ?? "",
      value: isPublic ? OPENCODE_GO_SESSION_VALUE : "",
      configured: Boolean(v.configured),
      hasSessionPlaceholder: Boolean(v.has_session_placeholder),
      isPublic,
      originalName: v.name ?? "",
    };
  });
}

function renderCustomHeaders() {
  const box = $("custom-headers-list");
  if (!box) return;
  if (customHeadersDraft.length === 0) {
    box.replaceChildren(
      make("small", { className: "soft header-empty" }, "추가 헤더가 없습니다. 필요하면 헤더를 추가하거나 OpenCode Go 프리셋을 적용합니다."),
    );
    return;
  }
  const nodes = customHeadersDraft.map((header, index) => {
    const nameId = `custom-header-name-${index}`;
    const valueId = `custom-header-value-${index}`;
    const isPublicValue = header.isPublic || header.value === OPENCODE_GO_SESSION_VALUE;
    const isStoredSecret = header.configured && !header.isPublic;
    const nameInput = make("input", {
      id: nameId,
      value: header.name,
      placeholder: "x-opencode-session",
      autocomplete: "off",
    });
    const valueInput = make("input", {
      id: valueId,
      type: isPublicValue ? "text" : "password",
      value: header.value,
      placeholder: isStoredSecret
        ? "새 값으로 교체(비워 두면 유지)"
        : "weft-{{session_id}} 또는 값",
      autocomplete: "off",
    });
    const badge = state("ok", headerBadgeText(header));
    const syncBadge = () => {
      const text = headerBadgeText(customHeadersDraft[index]);
      badge.hidden = !text;
      if (text) badge.replaceChildren(icon(ICONS.ok), text);
    };
    const initialBadge = headerBadgeText(header);
    badge.hidden = !initialBadge;
    const removeLabel = header.name.trim() ? `헤더 ${header.name.trim()}` : `헤더 ${index + 1}`;
    const removeBtn = button("삭제", removeLabel, () => {
      customHeadersDraft.splice(index, 1);
      dirty.llm = true;
      showFieldError("llm-error");
      renderCustomHeaders();
      const focusTarget = box.querySelectorAll("button.danger")[Math.min(index, customHeadersDraft.length - 1)]
        ?? $("add-custom-header");
      focusTarget?.focus();
    }, { className: "danger" });
    removeBtn.type = "button";
    nameInput.addEventListener("input", () => {
      customHeadersDraft[index].name = nameInput.value;
      dirty.llm = true;
      const label = nameInput.value.trim() ? `헤더 ${nameInput.value.trim()}` : `헤더 ${index + 1}`;
      removeBtn.setAttribute("aria-label", `${label} 삭제`);
      const sameName = nameInput.value.trim().toLowerCase() === customHeadersDraft[index].originalName.trim().toLowerCase();
      valueInput.placeholder = isStoredSecret && sameName
        ? "새 값으로 교체(비워 두면 유지)"
        : "weft-{{session_id}} 또는 값";
      syncBadge();
    });
    valueInput.addEventListener("input", () => {
      customHeadersDraft[index].value = valueInput.value;
      if (valueInput.value !== OPENCODE_GO_SESSION_VALUE) {
        customHeadersDraft[index].isPublic = false;
      }
      dirty.llm = true;
      syncBadge();
    });
    const nameLabel = make("label", { htmlFor: nameId }, "헤더 이름");
    const valueLabel = make("label", { htmlFor: valueId }, "헤더 값");
    const valueLabelRow = make("div", { className: "field-label-row" }, valueLabel, badge);
    return make(
      "div",
      { className: "header-row" },
      make("div", { className: "field" }, nameLabel, nameInput),
      make("div", { className: "field" }, valueLabelRow, valueInput),
      removeBtn,
    );
  });
  box.replaceChildren(...nodes);
}

function applyOpenCodeGoPreset() {
  $("custom-llm-url").value = OPENCODE_GO_URL;
  customHeadersDraft = customHeadersDraft.filter(
    (h) => h.configured || h.name.trim() !== "" || h.value.trim() !== "",
  );
  const presetEntry = {
    name: OPENCODE_GO_SESSION_HEADER,
    value: OPENCODE_GO_SESSION_VALUE,
    configured: true,
    hasSessionPlaceholder: true,
    isPublic: true,
    originalName: OPENCODE_GO_SESSION_HEADER,
  };
  const existingIndex = customHeadersDraft.findIndex(
    (h) => h.name.trim().toLowerCase() === OPENCODE_GO_SESSION_HEADER,
  );
  if (existingIndex >= 0) {
    customHeadersDraft[existingIndex] = presetEntry;
  } else {
    customHeadersDraft.push(presetEntry);
  }
  dirty.llm = true;
  showFieldError("llm-error");
  renderCustomHeaders();
  const note = $("custom-preset-note");
  if (note) {
    note.hidden = false;
    note.textContent = "OpenCode Go 주소와 x-opencode-session 헤더를 적용했습니다. 모델명을 확인하고 저장합니다.";
  }
}

function parseProviderList(text, allowed, label) {
  const out = [];
  for (const raw of text.split(",").map((s) => s.trim().toLowerCase()).filter(Boolean)) {
    if (!allowed.includes(raw)) throw new Error(`알 수 없는 ${label} 공급자: ${raw}`);
    if (!out.includes(raw)) out.push(raw);
  }
  return out;
}

function dedupChain(primary, fallbacks) {
  return [primary, ...fallbacks.filter((p) => p !== primary)].filter((v, i, a) => a.indexOf(v) === i);
}

function showFieldError(id, text) {
  const el = $(id);
  el.hidden = !text;
  el.textContent = text ?? "";
}

function updateChainPreviews() {
  try {
    const stt = dedupChain($("stt-primary").value, parseProviderList($("stt-fallbacks").value, STT_PROVIDERS, "전사"));
    $("stt-chain-preview").textContent = `실행 순서: ${stt.join(" → ")}`;
  } catch (e) {
    $("stt-chain-preview").textContent = e.message;
  }
  try {
    const llm = dedupChain($("llm-primary").value, parseProviderList($("llm-fallbacks").value, LLM_PROVIDERS, "요약"));
    $("llm-chain-preview").textContent = `실행 순서: ${llm.join(" → ")}`;
  } catch (e) {
    $("llm-chain-preview").textContent = e.message;
  }
  updateCustomVisibility();
}

async function copy(text, node) {
  const label = node.querySelector("span");
  try {
    await navigator.clipboard.writeText(text);
    label.textContent = "복사했습니다";
  } catch {
    label.textContent = "복사하지 못했습니다";
  }
  setTimeout(() => (label.textContent = "복사"), 2000);
}

/** `secret`은 다시 볼 수 없으므로 Esc로 닫히지 않는다. */
function ask({ title, text, yes, secret }) {
  const dialog = $("dialog");
  $("title").textContent = title;
  $("text").textContent = text;
  $("secret").textContent = secret ?? "";
  $("secret").hidden = $("copy").hidden = secret === undefined;
  $("no").hidden = secret !== undefined;
  $("yes").textContent = yes;
  $("yes").className = secret === undefined ? "solid" : "main";
  dialog.returnValue = "";
  dialog.oncancel = (event) => {
    if (secret !== undefined) event.preventDefault();
  };
  dialog.showModal();
  (secret === undefined ? $("no") : $("copy")).focus();
  return new Promise((done) => {
    dialog.onclose = () => {
      // 크롬은 Esc를 두 번 누르면 막지 못하고 닫는다. 그때는 다시 연다.
      if (secret !== undefined && dialog.returnValue !== "yes") return dialog.showModal();
      $("secret").textContent = "";
      done(dialog.returnValue === "yes");
    };
  });
}

function complain(text) {
  $("message").hidden = !text;
  $("message").firstElementChild.textContent = text ?? "";
}

function health({ level, text }) {
  const box = $("health");
  const line = box.querySelector("span");
  if (line.textContent === text && box.dataset.level === level) return;
  box.dataset.level = level;
  box.querySelector("use").setAttribute("href", `#i-${ICONS[level]}`);
  line.textContent = text;
}

async function send(command) {
  if (command !== "status") complain();
  try {
    const response = await fetch("/admin/api", {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Weft-Admin": "1" },
      body: JSON.stringify(command),
    });
    if (response.status === 403) throw new Error("이 Tailscale 사용자는 관리할 수 없습니다");
    if (!response.ok) throw new Error("서버가 답하지 못했습니다. 다시 연결하는 중");
    const reply = await response.json();
    if (reply.error) complain(reply.error);
    snapshot = reply.snapshot;
    show();
    if (reply.token) {
      await ask({
        title: "새 토큰", secret: reply.token, yes: "옮겼습니다",
        text: "지금만 볼 수 있습니다. 폰의 설정 → 처리 구성에 옮긴 뒤 닫아야 합니다.",
      });
    }
    return !reply.error;
  } catch (error) {
    // 네트워크가 끊기면 fetch는 TypeError를 던진다. 마지막으로 읽은 내용은 남긴다.
    health({ level: "error", text: error instanceof TypeError ? "서버와 끊겼습니다. 다시 연결하는 중" : error.message });
    return false;
  }
}

/** 누른 버튼은 답이 올 때까지 끈다. */
const act = (command) => async (event) => {
  const node = event.currentTarget;
  node.disabled = true;
  await send(command);
  node.disabled = false;
};

const confirmed = (question, command) => async () => {
  if (await ask(question)) await send(command);
};

function egressInfo(s) {
  const e = s.egress ?? {
    local_only_capable: false,
    stt_uses_external: Boolean(s.cloud_enabled),
    llm_uses_external: Boolean(s.cloud_enabled),
    llm_uses_acp: false,
  };
  const parts = [];
  if (e.stt_uses_external) parts.push("전사 외부");
  if (e.llm_uses_external) parts.push("요약 외부");
  if (e.llm_uses_acp) parts.push("ACP");
  const hasExternal = parts.length > 0;
  const external = hasExternal ? parts.join(" · ") : "없음 (로컬 전용)";
  const localOnly = e.local_only_capable ? "로컬 전용 전환 가능" : "로컬 전용 미지원";
  const factValue = hasExternal ? `${external} · ${localOnly}` : external;
  return { e, hasExternal, external, localOnly, factValue, text: `외부 전송: ${factValue}` };
}

function show() {
  const s = snapshot;
  const { config, download } = s;
  const q = s.queue ?? { queued: 0, running: 0, pending_audio_ms: 0, overloaded: false };
  const cloud = Boolean(s.cloud_enabled);
  const egress = egressInfo(s);
  const secrets = s.secrets ?? { gemini: false, deepgram: false, openai: false, anthropic: false, custom_llm: false };
  health(s.health);
  $("status-cloud").hidden = !cloud;
  const count = (status) => s.jobs.filter((j) => j.status === status).length;
  const named = (id) => s.models.find((m) => m.id === id)?.name ?? id ?? "고르지 않음";

  draw("roles", [s.stt, s.llm, s.stt_level, s.llm_level], () =>
    [["전사", "audio-lines", s.stt, s.stt_level], ["요약", "file-text", s.llm, s.llm_level]].map(([name, symbol, role, level]) =>
      make("div", {}, make("p", { className: "label" }, icon(symbol), name), make("b", {}, named(role.model)), state(level, role.detail))));

  draw("numbers", [s.live, s.jobs.map((j) => j.status)], () =>
    [["실시간", s.live], ["대기", count("queued")], ["전사 중", count("running")], ["실패", count("failed")]].map(([name, n]) =>
      make("div", { level: name === "실패" && n ? "error" : "off" }, make("dt", {}, name), make("dd", {}, String(n)))));

  const seen = Math.max(0, ...s.last_seen);
  const queueFact = `대기 ${q.queued} · 실행 ${q.running} · 오디오 ${formatAudio(q.pending_audio_ms)}${q.overloaded ? " (과부하)" : ""}`;
  draw("facts", [config.listen, config.users, s.version, s.build, ago(seen), config.tokens.length, queueFact, egress.text], () =>
    [["주소", `http://${config.listen}`], ["사용자", config.users.join(", ")], ["폰", `토큰 ${config.tokens.length}개, 마지막 요청 ${ago(seen)}`],
      ["대기열", queueFact], ["외부 전송", egress.factValue],
      ["버전", s.version], ["빌드", s.build || "알 수 없음"]].map(([name, value]) => make("div", {}, make("dt", {}, name), make("dd", {}, value))));

  draw("models", [s.models, config.stt_model, config.llm_model, s.active_runtime, download], () =>
    [["전사", "Stt"], ["요약", "Llm"], ["실행 프로그램", null]].flatMap(([title, role]) => [
      make("h2", {}, title),
      make("ul", { className: "group" }, ...s.models.filter((m) => m.role === role).map(modelRow)),
    ]));

  draw("tokens", [config.tokens, s.last_seen.map(ago)], () =>
    config.tokens.length ? config.tokens.map((t, i) => row(t.name, {
      detail: `만든 때 ${ago(t.created_at)}, 마지막 요청 ${ago(s.last_seen[i])}`,
      action: button("폐기", t.name, confirmed({
        title: "토큰을 폐기할까요?", yes: "폐기", text: `'${t.name}' 토큰을 쓰는 폰은 더 연결하지 못합니다. 되돌릴 수 없습니다.`,
      }, { revoke_token: t.hash }), { className: "danger" }),
    })) : [empty("key-round", "아직 토큰이 없습니다. 위에서 폰에 넣을 토큰을 만들 수 있습니다.")]);

  const maxJobsText = config.max_queued_jobs ? `${config.max_queued_jobs}건` : "무제한";
  const maxAudioText = config.max_pending_audio_minutes ? `${config.max_pending_audio_minutes}분` : "무제한";
  const summaryBox = $("queue-summary");
  summaryBox.hidden = false;
  summaryBox.replaceChildren(
    make("span", {}, `대기 ${q.queued} (상한 ${maxJobsText}) · 실행 ${q.running} · 오디오 ${formatAudio(q.pending_audio_ms)} (상한 ${maxAudioText})`),
    state(q.overloaded ? "warn" : "ok", q.overloaded ? "과부하" : "정상"),
  );

  draw("jobs", s.jobs.map((j) => [j, ago(j.created_at)]), () =>
    s.jobs.length ? s.jobs.map(jobRow) : [empty("list-checks", "처리할 녹음이 없습니다. 폰이 보내면 여기에 나옵니다.")]);

  showRouting(config, q, cloud, secrets, egress, s.custom_llm_header_views);
  showLogs();
}

function showRouting(config, q, cloud, secrets, egress, rawHeaderViews) {
  const banner = $("routing-cloud");
  banner.dataset.level = cloud ? "warn" : "off";
  banner.querySelector("use").setAttribute("href", `#i-${ICONS[cloud ? "warn" : "off"]}`);
  banner.querySelector("span").textContent = cloud
    ? "클라우드가 활성화돼 있습니다. 오디오나 전사문이 외부 업체로 전송되고 비용이 발생할 수 있습니다."
    : "로컬 전용입니다. 클라우드 경로를 고르기 전에는 데이터가 밖으로 나가지 않습니다.";
  const egressBox = $("routing-egress");
  egressBox.hidden = false;
  const externalStatus = egress.hasExternal
    ? make("span", { className: "egress-group" }, state("warn", "외부 전송 중"), make("span", { className: "soft" }, egress.external))
    : state("ok", "로컬 전용으로 동작 중");
  const capabilityStatus = egress.hasExternal
    ? [state(egress.e.local_only_capable ? "ok" : "off", egress.localOnly)]
    : [];
  egressBox.replaceChildren(externalStatus, ...capabilityStatus);

  const sttForm = $("stt-form");
  if (!dirty.stt && !sttForm.contains(document.activeElement)) {
    $("stt-primary").value = config.stt_primary ?? "local";
    $("stt-fallbacks").value = (config.stt_fallbacks ?? []).join(", ");
    $("gemini-stt-model").value = config.gemini_stt_model ?? "";
    $("deepgram-model").value = config.deepgram_model ?? "";
  }
  const llmForm = $("llm-form");
  if (!dirty.llm && !llmForm.contains(document.activeElement)) {
    $("llm-primary").value = config.llm_primary ?? "local";
    $("llm-fallbacks").value = (config.llm_fallbacks ?? []).join(", ");
    $("openai-model").value = config.openai_model ?? "";
    $("gemini-llm-model").value = config.gemini_llm_model ?? "";
    $("anthropic-model").value = config.anthropic_model ?? "";
    $("custom-llm-url").value = config.custom_llm_url ?? "";
    $("custom-llm-model").value = config.custom_llm_model ?? "";
    $("acp-model").value = config.acp_model ?? "";
    const incomingHeaders = normalizeHeaderViews(rawHeaderViews, config.custom_llm_headers);
    const headerKey = JSON.stringify(incomingHeaders);
    if (drawn["custom-headers"] !== headerKey) {
      drawn["custom-headers"] = headerKey;
      customHeadersDraft = incomingHeaders;
      renderCustomHeaders();
    }
    const note = $("custom-preset-note");
    if (note) {
      note.hidden = true;
      note.textContent = "";
    }
  }
  const limitsForm = $("limits-form");
  if (!dirty.limits && !limitsForm.contains(document.activeElement)) {
    $("max-queued-jobs").value = config.max_queued_jobs ? String(config.max_queued_jobs) : "";
    $("max-pending-audio-minutes").value = config.max_pending_audio_minutes ? String(config.max_pending_audio_minutes) : "";
  }
  $("limits-status").textContent = `현재 대기 ${q.queued}건 · 실행 ${q.running}건 · 오디오 ${formatAudio(q.pending_audio_ms)} · ${q.overloaded ? "과부하" : "정상"}`;
  updateChainPreviews();

  const items = [
    ["gemini", "Gemini (전사·요약 공용)", secrets.gemini],
    ["deepgram", "Deepgram (전사)", secrets.deepgram],
    ["openai", "OpenAI (요약)", secrets.openai],
    ["anthropic", "Anthropic (요약)", secrets.anthropic],
    ["custom_llm", "Custom LLM (선택)", secrets.custom_llm],
  ];
  draw("secrets", items, () =>
    items.map(([key, label, ok]) => row(label, {
      detail: `키 이름: ${key}`,
      level: ok ? "ok" : "off",
      text: ok ? "설정됨" : "미설정",
    })));
}

function modelRow(m) {
  const { config, download, active_runtime } = snapshot;
  const used = m.role ? (m.id === config.stt_model || m.id === config.llm_model) : (m.id === active_runtime);
  const mine = download?.id === m.id ? download : null;
  const detail = [m.size ? size(m.size) : null, m.note].filter(Boolean).join(" · ");
  if (mine?.active) {
    const done = mine.done / Math.max(mine.total, 1);
    return row(m.name, {
      detail, level: "busy", text: `${mine.detail} ${percent(done)} (${size(mine.done)})`, progress: done,
      action: button("취소", m.name, act("cancel_download")),
    });
  }
  if (!m.installed) {
    const action = download?.active && m.size ? null
      : button(m.size ? "받기" : "설치 방법", m.name, act({ download: m.id }), m.size ? { symbol: "download" } : {});
    return row(m.name, { detail, level: mine ? "warn" : "off", text: mine ? mine.detail : m.size ? "받지 않음" : "설치 필요", action });
  }
  return row(m.name, {
    detail, level: used ? "ok" : "off", text: used ? "쓰는 중" : "쓸 수 있음",
    action: m.role
      ? button(used ? "끄기" : "쓰기", m.name, act({ toggle_model: m.id }), { className: used ? "" : "main" })
      : (!used ? button("쓰기", m.name, act({ toggle_model: m.id }), { className: "main" }) : null),
  });
}

function jobRow(j) {
  const [level, text] = {
    queued: ["off", "대기"], running: ["busy", `전사 중 ${percent(j.progress)}`],
    done: ["ok", "끝남. 폰이 가져가기를 기다림"], failed: ["error", `실패 ${j.error ?? ""}`],
  }[j.status];
  const title = `${ago(j.created_at)} 올라온 녹음`;
  return row(title, {
    level, text, progress: j.status === "running" ? j.progress : undefined,
    action: button("지우기", title, confirmed({
      title: "작업을 지울까요?", yes: "지우기", text: "서버에 있는 오디오와 결과를 지웁니다. 폰이 아직 가져가지 않았으면 처음부터 다시 보냅니다.",
    }, { remove_job: j.id }), { className: "danger" }),
  });
}

const levelOf = (line) => ({ WARN: "warn", ERROR: "error" })[line.split(" ")[2]];
const shownLogs = () => snapshot.logs.filter((line) => !onlyProblems || levelOf(line));

function showLogs() {
  const box = $("logs");
  const bottom = box.scrollTop + box.clientHeight >= box.scrollHeight - 8;
  const lines = shownLogs();
  draw("logs", lines, () =>
    lines.length ? lines.map((line) => make("div", { level: levelOf(line) }, line)) : [onlyProblems ? "문제가 없습니다" : "아직 로그가 없습니다"]);
  if (bottom) box.scrollTop = box.scrollHeight;
}

function showView(focus) {
  const views = [...document.querySelectorAll("[data-view]")];
  const view = views.find((v) => `#${v.dataset.view}` === location.hash) ?? views[0];
  for (const v of views) v.hidden = v !== view;
  for (const link of document.querySelectorAll("nav a")) {
    if (link.hash === `#${view.dataset.view}`) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  document.title = `${view.querySelector("h1").textContent} · Weft 서버`;
  scrollTo(0, 0);
  if (focus) view.querySelector("h1").focus();
  if (view.dataset.view === "logs-view") $("logs").scrollTop = $("logs").scrollHeight;
}

$("yes").onclick = () => $("dialog").close("yes");
$("no").onclick = () => $("dialog").close();
$("copy").onclick = () => copy($("secret").textContent, $("copy"));
$("copy-logs").onclick = () => copy(shownLogs().join("\n"), $("copy-logs"));
$("dismiss").onclick = () => complain();
for (const [id, value] of [["all", false], ["problems", true]]) {
  $(id).onclick = () => {
    onlyProblems = value;
    $("all").setAttribute("aria-pressed", String(!value));
    $("problems").setAttribute("aria-pressed", String(value));
    if (snapshot) showLogs();
  };
}
$("issue").onsubmit = async (event) => {
  event.preventDefault();
  const name = $("name").value.trim();
  if (!name) return;
  $("name").value = "";
  await send({ issue_token: name });
};
for (const [formId, key] of [["stt-form", "stt"], ["llm-form", "llm"], ["limits-form", "limits"]]) {
  $(formId).addEventListener("input", () => {
    dirty[key] = true;
    updateChainPreviews();
  });
  $(formId).addEventListener("change", () => {
    dirty[key] = true;
    updateChainPreviews();
  });
}
$("stt-form").onsubmit = async (event) => {
  event.preventDefault();
  showFieldError("stt-error");
  try {
    const primary = $("stt-primary").value;
    const fallbacks = parseProviderList($("stt-fallbacks").value, STT_PROVIDERS, "전사");
    const ok = await send({
      set_stt_routing: {
        primary,
        fallbacks,
        gemini_model: optValue("gemini-stt-model"),
        deepgram_model: optValue("deepgram-model"),
      },
    });
    if (ok) {
      dirty.stt = false;
      show();
    }
  } catch (e) {
    showFieldError("stt-error", e.message);
  }
};
$("preset-opencode-go").onclick = applyOpenCodeGoPreset;
$("add-custom-header").onclick = () => {
  customHeadersDraft.push({
    name: "",
    value: "",
    configured: false,
    hasSessionPlaceholder: false,
    isPublic: false,
    originalName: "",
  });
  dirty.llm = true;
  showFieldError("llm-error");
  renderCustomHeaders();
  $(`custom-header-name-${customHeadersDraft.length - 1}`)?.focus();
};
$("llm-form").onsubmit = async (event) => {
  event.preventDefault();
  showFieldError("llm-error");
  try {
    const primary = $("llm-primary").value;
    const fallbacks = parseProviderList($("llm-fallbacks").value, LLM_PROVIDERS, "요약");
    const usesCustom = primary === "custom" || fallbacks.includes("custom");
    let customUrl = snapshot?.config?.custom_llm_url ?? optValue("custom-llm-url");
    let customModel = snapshot?.config?.custom_llm_model ?? optValue("custom-llm-model");
    let customHeaders = null;
    if (usesCustom) {
      customUrl = optValue("custom-llm-url");
      if (customUrl && !(customUrl.startsWith("http://") || customUrl.startsWith("https://"))) {
        throw new Error("Custom LLM 주소는 http:// 또는 https://로 시작해야 합니다");
      }
      customModel = optValue("custom-llm-model");
      const trimmedHeaders = customHeadersDraft.map((h) => ({
        name: h.name.trim(),
        value: h.value,
      }));
      const headerError = validateCustomHeaders(trimmedHeaders);
      if (headerError) throw new Error(headerError);
      customHeaders = trimmedHeaders;
    }
    const ok = await send({
      set_llm_routing: {
        primary,
        fallbacks,
        openai_model: optValue("openai-model"),
        gemini_model: optValue("gemini-llm-model"),
        anthropic_model: optValue("anthropic-model"),
        custom_url: customUrl,
        custom_model: customModel,
        custom_headers: customHeaders,
        acp_model: optValue("acp-model"),
      },
    });
    if (ok) {
      dirty.llm = false;
      drawn["custom-headers"] = null;
      show();
    }
  } catch (e) {
    showFieldError("llm-error", e.message);
  }
};
function parseLimitInput(id) {
  const raw = $(id).value.trim();
  if (raw === "") return null;
  if (!/^\d+$/.test(raw)) throw new Error("0 이상의 정수를 입력해야 합니다");
  const value = Number(raw);
  return value > 0 ? value : null;
}
$("limits-form").onsubmit = async (event) => {
  event.preventDefault();
  showFieldError("limits-error");
  try {
    const max_queued_jobs = parseLimitInput("max-queued-jobs");
    const max_pending_audio_minutes = parseLimitInput("max-pending-audio-minutes");
    const ok = await send({
      set_overload_limits: { max_queued_jobs, max_pending_audio_minutes },
    });
    if (ok) {
      dirty.limits = false;
      show();
    }
  } catch (e) {
    showFieldError("limits-error", e.message);
  }
};
addEventListener("hashchange", () => showView(true));

async function poll() {
  if (!document.hidden) await send("status");
  setTimeout(poll, 2000);
}
showView(false);
poll();
