"use strict";
const $ = (id) => document.getElementById(id);
const drawn = {};

// 서버가 준 글은 언제나 textContent로만 넣는다.
function make(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function row(title, detail, ...buttons) {
  const item = make("li");
  const words = make("div", title);
  if (detail) words.append(make("small", detail));
  item.append(words, ...buttons);
  return item;
}

function button(text, name, onClick, className) {
  const node = make("button", text, className);
  node.setAttribute("aria-label", `${name} ${text}`);
  node.addEventListener("click", onClick);
  return node;
}

// 바뀐 목록만 다시 그려 누르려던 버튼이 사라지지 않게 한다.
function draw(id, data, rows, empty) {
  const key = JSON.stringify(data);
  if (drawn[id] === key) return;
  drawn[id] = key;
  const items = rows();
  $(id).replaceChildren(...(items.length ? items : [row(empty)]));
}

function ask(text, secret) {
  $("text").textContent = text;
  $("secret").textContent = secret ?? "";
  $("no").hidden = secret !== undefined;
  const dialog = $("dialog");
  dialog.returnValue = "";
  dialog.showModal();
  return new Promise((done) => {
    dialog.onclose = () => {
      $("secret").textContent = "";
      done(dialog.returnValue === "yes");
    };
  });
}

const time = (ms) => (ms ? new Date(ms).toLocaleString("ko-KR", { dateStyle: "short", timeStyle: "short" }) : "없음");
const gb = (bytes) => `${(bytes / 1e9).toFixed(2)} GB`;

async function send(command) {
  try {
    const response = await fetch("/admin/api", {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-LibreOmi-Admin": "1" },
      body: JSON.stringify(command),
    });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const reply = await response.json();
    if (reply.error || command !== "status" || drawn.lost) $("message").textContent = reply.error ?? "";
    drawn.lost = false;
    show(reply.snapshot);
    if (reply.token) await ask("새 토큰. 지금만 볼 수 있으니 폰에 옮긴다.", reply.token);
  } catch (error) {
    drawn.lost = true;
    $("message").textContent = `서버에 닿지 않는다 (${error.message})`;
  }
}

async function confirmed(text, command) {
  if (await ask(text)) await send(command);
}

function show(s) {
  const { config, download } = s;
  const role = (name, r) => row(`${name}: ${r.model ?? "고르지 않음"}`, r.detail);
  draw("status", [s.version, s.stt, s.llm, s.runtime, s.live, config.users], () => [
    role("전사", s.stt),
    role("요약", s.llm),
    row("추론 런타임", s.runtime ?? "없음. 아래에서 받는다"),
    row(`실시간 연결 ${s.live}`, `버전 ${s.version}, 허용한 사용자 ${config.users.join(", ")}`),
  ]);

  draw("models", [s.models, config.stt_model, config.llm_model, download], () =>
    s.models.map((m) => {
      const used = m.id === config.stt_model || m.id === config.llm_model;
      const mine = download?.id === m.id && (download.active || !m.installed) ? download : null;
      const size = m.size ? gb(m.size) : "이 Mac에 설치한 프로그램";
      const state = mine
        ? `${mine.detail} ${Math.floor((mine.done * 100) / Math.max(mine.total, 1))}%`
        : used ? "쓰는 중" : m.installed ? "쓸 수 있음" : m.size ? "받지 않음" : "설치 필요";
      const buttons = [];
      if (mine?.active) buttons.push(button("취소", m.name, () => send("cancel_download")));
      else if (!m.installed) buttons.push(button(m.size ? "받기" : "설치 방법", m.name, () => send({ download: m.id })));
      else if (m.role) buttons.push(button(used ? "끄기" : "쓰기", m.name, () => send({ toggle_model: m.id }), used ? "" : "main"));
      return row(m.name, `${size}, ${state}`, ...buttons);
    }), "모델이 없다");

  draw("tokens", [config.tokens, s.last_seen], () =>
    config.tokens.map((t, i) =>
      row(t.name, `만든 때 ${time(t.created_at)}, 마지막 요청 ${time(s.last_seen[i])}`,
        button("폐기", t.name, () =>
          confirmed(`'${t.name}' 토큰을 폐기할까? 이 토큰을 쓰는 폰은 끊긴다.`, { revoke_token: t.hash }), "danger"))),
    "토큰이 없다");

  const states = { queued: "대기", running: "전사 중", done: "끝남. 폰이 가져가기를 기다림", failed: "실패" };
  draw("jobs", s.jobs, () =>
    s.jobs.map((j) => {
      const progress = j.status === "running" ? ` ${Math.round(j.progress * 100)}%` : "";
      return row(time(j.created_at), `${states[j.status]}${progress} ${j.error ?? ""}`,
        button("지우기", time(j.created_at), () =>
          confirmed("이 작업의 오디오와 결과를 지울까?", { remove_job: j.id }), "danger"));
    }), "대기 중인 작업이 없다");

  const logs = $("logs");
  const text = s.logs.join("\n");
  if (logs.textContent !== text) {
    const bottom = logs.scrollTop + logs.clientHeight >= logs.scrollHeight - 8;
    logs.textContent = text;
    if (bottom) logs.scrollTop = logs.scrollHeight;
  }
}

$("yes").addEventListener("click", () => $("dialog").close("yes"));
$("no").addEventListener("click", () => $("dialog").close());
$("issue").addEventListener("submit", (event) => {
  event.preventDefault();
  const name = $("name").value.trim();
  if (!name) return;
  $("name").value = "";
  send({ issue_token: name });
});

async function poll() {
  if (!document.hidden) await send("status");
  setTimeout(poll, 2000);
}
poll();
