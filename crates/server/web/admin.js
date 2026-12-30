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
      headers: { "Content-Type": "application/json", "X-LibreOmi-Admin": "1" },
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
        text: "지금만 볼 수 있습니다. 폰의 설정 → 처리 구성에 옮긴 뒤 닫으세요.",
      });
    }
  } catch (error) {
    // 네트워크가 끊기면 fetch는 TypeError를 던진다. 마지막으로 읽은 내용은 남긴다.
    health({ level: "error", text: error instanceof TypeError ? "서버와 끊겼습니다. 다시 연결하는 중" : error.message });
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

function show() {
  const s = snapshot;
  const { config, download } = s;
  health(s.health);
  const count = (status) => s.jobs.filter((j) => j.status === status).length;
  const named = (id) => s.models.find((m) => m.id === id)?.name ?? id ?? "고르지 않음";

  draw("roles", [s.stt, s.llm, s.stt_level, s.llm_level], () =>
    [["전사", "audio-lines", s.stt, s.stt_level], ["요약", "file-text", s.llm, s.llm_level]].map(([name, symbol, role, level]) =>
      make("div", {}, make("p", { className: "label" }, icon(symbol), name), make("b", {}, named(role.model)), state(level, role.detail))));

  draw("numbers", [s.live, s.jobs.map((j) => j.status)], () =>
    [["실시간", s.live], ["대기", count("queued")], ["전사 중", count("running")], ["실패", count("failed")]].map(([name, n]) =>
      make("div", { level: name === "실패" && n ? "error" : "off" }, make("dt", {}, name), make("dd", {}, String(n)))));

  const seen = Math.max(0, ...s.last_seen);
  draw("facts", [config.listen, config.users, s.version, s.build, ago(seen), config.tokens.length], () =>
    [["주소", `http://${config.listen}`], ["사용자", config.users.join(", ")], ["폰", `토큰 ${config.tokens.length}개, 마지막 요청 ${ago(seen)}`],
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
    })) : [empty("key-round", "아직 토큰이 없습니다. 위에서 폰에 넣을 토큰을 만드세요.")]);

  draw("jobs", s.jobs.map((j) => [j, ago(j.created_at)]), () =>
    s.jobs.length ? s.jobs.map(jobRow) : [empty("list-checks", "처리할 녹음이 없습니다. 폰이 보내면 여기에 나옵니다.")]);

  showLogs();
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
  document.title = `${view.querySelector("h1").textContent} · LibreOmi 서버`;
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
addEventListener("hashchange", () => showView(true));

async function poll() {
  if (!document.hidden) await send("status");
  setTimeout(poll, 2000);
}
showView(false);
poll();
