#!/usr/bin/env python3
"""지어낸 상태로 서버의 두 관리 화면을 띄운다. 서버와 모델이 필요 없다. 기준은 docs/14-server-ui-guide.md.

사용법: python3 scripts/admin_preview.py [ready|empty|busy|broken]

웹은 http://127.0.0.1:8099/admin?state=<상태>, TUI는 이 스크립트가 알려 주는 명령으로 붙는다. TUI에는 인자로 준
상태가 나온다. 명령은 받기만 하고 상태를 바꾸지 않는다.
"""
import fcntl
import json
import socketserver
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WEB = ROOT / "crates/server/web"
STATES = ("ready", "empty", "busy", "broken")
GB = 1_000_000_000


def snapshot(state):
    now = int(time.time() * 1000)
    minute = 60_000

    def model(id, name, note, size, role, installed, family="", group="Runtime", option_key=None, runtime_kind="llama_server"):
        return dict(
            id=id, name=name, family=family, note=note, size=size, role=role,
            group=group, option_key=option_key, runtime_kind=runtime_kind, installed=installed,
        )

    def job(n, status, progress=0.0, error=None):
        return dict(id=f"{n}a7c31e0-0000", status=status, progress=progress, created_at=now - n * 7 * minute, error=error)

    has = state != "empty"
    models = [
        model("tinyasr", "Telegram TinyASR", "초경량·실시간 스트리밍 (코어 내장)", 145_000_000, "Stt", has, "TinyASR", "Stt", "tinyasr", "tiny_asr"),
        model("cohere", "Cohere Transcribe 2 (2B Q8)", "기본 고정확도", 2_266_061_120, "Stt", has, "Cohere Transcribe", "Stt", "cohere", "llama_server"),
        model("sensevoice-small", "SenseVoice Small (int8)", "다국어 고속·자동 감지", 239_549_735, "Stt", False, "SenseVoice", "Stt", "sense_voice", "sherpa_onnx"),
        model("qwen3-asr-1.7b", "Qwen3-ASR 1.7B (Q8)", "오프라인 고정확도", 2_520_744_608, "Stt", False, "Qwen3-ASR", "Stt", "qwen_asr", "llama_server"),
        model("whisper-small", "Whisper small (Q8)", "경량 다국어", 264_464_607, "Stt", False, "Whisper", "Stt", "whisper", "whisper_cli"),
        model("whisper-turbo", "Whisper large-v3-turbo (Q8)", "대안 고속", 874_188_075, "Stt", False, "Whisper", "Stt", "whisper", "whisper_cli"),
        model("nemotron-560ms", "Nemotron 3.5 Streaming (560ms)", "실시간 대안", 475_271_763, "Stt", False, "Nemotron", "Stt", "nemotron", "sherpa_onnx"),
        model("gemma", "Gemma 4 26B-A4B", "글이 이 컴퓨터 밖으로 나가지 않습니다", 14_439_363_584, "Llm", False, "Gemma", "Llm", "llm", "llama_server"),
        model("qwen3.5-9b", "Qwen3.5 9B (Q4_K_M)", "추론·요약 대안", 5_680_522_464, "Llm", False, "Qwen", "Llm", "llm", "llama_server"),
        model("hy-mt3-1.8b", "Hy-MT3 1.8B (Q4_K_M)", "번역·다국어 요약 특화", 1_348_432_160, "Llm", False, "Hy-MT", "Llm", "llm", "llama_server"),
        model("haiku", "Claude Haiku", "이 컴퓨터의 Claude Code에 맡깁니다. 글을 Anthropic으로 보냅니다", 0, "Llm", True, "ACP", "Llm", None, "acp"),
        model("codex", "OpenAI GPT-6 Luna", "이 컴퓨터의 Codex에 맡깁니다. 글을 OpenAI로 보냅니다", 0, "Llm", False, "ACP", "Llm", None, "acp"),
        model("pyannote-segmentation-3.0", "pyannote-segmentation-3.0", "화자 구간 분할", 1_540_506, None, has, "pyannote", "Diarization", "diarization", "sherpa_onnx"),
        model("speaker-embedding-campplus", "3D-Speaker CAM++", "화자 임베딩 (기본)", 28_281_165, None, has, "CAM++", "Diarization", "diarization", "sherpa_onnx"),
        model("speaker-embedding-titanet-large", "NeMo TitaNet Large", "화자 임베딩 (고정밀 대안)", 101_405_493, None, False, "NeMo TitaNet", "Diarization", "diarization", "sherpa_onnx"),
        model("llama.cpp-b13678", "llama.cpp b13678", "GGUF 추론 프로그램", 17_906_539, None, has, "런타임", "Runtime", None, "llama_server"),
        model("sherpa-onnx-v2.0.4", "sherpa-onnx v2.0.4", "ONNX 전사·화자 구분 프로그램", 30_081_908, None, has, "런타임", "Runtime", None, "sherpa_onnx"),
    ]
    off = dict(model=None, ready=False, detail="모델을 고르지 않음")
    stt = dict(model="cohere", ready=True, detail="준비됨") if has else off
    llm = dict(model="haiku", ready=True, detail="준비됨. 요약할 글을 업체로 보냅니다") if has else off
    levels = ["ok", "ok"] if has else ["off", "off"]
    health = dict(level="ok", text="폰에서 쓸 수 있습니다")
    jobs, download, error = [], None, None
    if state == "empty":
        health = dict(level="warn", text="모델 화면에서 쓸 모델을 골라야 합니다")
    if state == "busy":
        jobs = [job(1, "running", 0.42), job(2, "queued"), job(3, "queued"), job(9, "done")]
        download = dict(id="gemma", done=int(5.3 * GB), total=14_439_363_584, active=True, detail="받는 중")
    if state == "broken":
        stt = dict(model="cohere", ready=False, detail="8초 뒤 다시 시작: exit status: 1")
        levels[0] = "warn"
        error = "Address already in use (os error 48)"
        health = dict(level="error", text=f"주소를 열지 못했습니다: {error}. 다른 포트를 쓰거나 이미 실행 중인 서버를 종료해야 합니다.")
        jobs = [job(1, "queued"), job(5, "failed", error="bad_recording")]
        download = dict(id="gemma", done=GB, total=14_439_363_584, active=False, detail="실패: 디스크 공간 부족 (필요 14.4 GB, 여유 3.1 GB)")
    logs = [f"12-24 22:{i % 60:02}:07 INFO event=job_finished id={i:08x} result=ok run_ms={900 + i}" for i in range(60)]
    if state == "broken":
        logs += ["12-24 23:01:12 WARN event=inference_exited role=Stt retry_s=8", "12-24 23:01:13 ERROR event=listen_failed"]
    tokens = [dict(name="내 폰", hash="h1", created_at=now - 40 * 24 * 60 * minute),
              dict(name="아주 긴 이름을 붙인 오래된 태블릿 (거실)", hash="h2", created_at=now - 90 * minute)]
    stt_primary, stt_fallbacks = "local", []
    llm_primary, llm_fallbacks = "local", []
    max_queued_jobs, max_pending_audio_minutes = None, None
    secrets = dict(gemini=False, deepgram=False, openai=False, anthropic=False, custom_llm=False)
    queue = dict(queued=0, running=0, pending_audio_ms=0, overloaded=False)
    if state == "ready":
        llm_fallbacks = ["openai"]
        max_queued_jobs, max_pending_audio_minutes = 5, 15
        secrets.update(gemini=True, openai=True)
    elif state == "busy":
        stt_fallbacks = ["gemini"]
        max_queued_jobs, max_pending_audio_minutes = 3, 10
        secrets.update(gemini=True)
        queue = dict(queued=2, running=1, pending_audio_ms=240_000, overloaded=False)
    elif state == "broken":
        stt_fallbacks = ["deepgram"]
        max_queued_jobs, max_pending_audio_minutes = 1, 5
        queue = dict(queued=1, running=0, pending_audio_ms=360_000, overloaded=True)
    stt_uses_external = any(p != "local" for p in [stt_primary, *stt_fallbacks])
    llm_uses_external = any(p not in ("local", "acp") for p in [llm_primary, *llm_fallbacks])
    llm_uses_acp = "acp" in [llm_primary, *llm_fallbacks] or (llm_primary == "local" and llm["model"] in ("haiku", "codex"))
    cloud_enabled = stt_uses_external or llm_uses_external
    egress = dict(
        local_only_capable=True,
        stt_uses_external=stt_uses_external,
        llm_uses_external=llm_uses_external,
        llm_uses_acp=llm_uses_acp,
    )
    opencode_go_session_value = "weft-{{session_id}}"
    raw_headers = []
    custom_llm_header_views = [
        dict(
            name=h["name"],
            public_value=h["value"] if h["value"] == opencode_go_session_value else "",
            configured=bool(h["value"]),
            has_session_placeholder="{{session_id}}" in h["value"],
        )
        for h in raw_headers
    ]
    custom_llm_headers = [
        dict(name=h["name"], value=h["value"] if h["value"] == opencode_go_session_value else "")
        for h in raw_headers
    ]
    config = dict(
        listen="127.0.0.1:7443", users=["me@example.com"], web=True, tokens=tokens if has else [],
        stt_model=stt["model"], llm_model=llm["model"],
        stt_primary=stt_primary, stt_fallbacks=stt_fallbacks,
        gemini_stt_model=None, deepgram_model=None,
        llm_primary=llm_primary, llm_fallbacks=llm_fallbacks,
        openai_model=None, gemini_llm_model=None, anthropic_model=None,
        custom_llm_url=None, custom_llm_model=None, custom_llm_headers=custom_llm_headers, acp_model=None,
        max_queued_jobs=max_queued_jobs, max_pending_audio_minutes=max_pending_audio_minutes,
        model_options=dict(
            tinyasr=dict(language="", threads=0),
            cohere=dict(language="", use_punct=True, use_itn=True, threads=0),
            sense_voice=dict(language="", use_itn=True, threads=0),
            whisper=dict(language="", threads=0),
            qwen_asr=dict(language="", chunk_seconds=25, threads=0, hotwords=""),
            nemotron=dict(latency_ms=560, threads=0),
            llm=dict(threads=0, disable_thinking=True, use_gpu=True, context_size=8192),
        ),
        diarization_enabled=True,
        diarization_embedding_model="campplus",
        diarization_threshold=0.5,
        diarization_max_speakers=0,
        diarization_threads=0,
    )
    return dict(
        version="0.1.0", build="0123abcd, 2026-12-25", health=health, config=config, listen_error=error,
        runtime="llama-server" if has else None, active_runtime="llama.cpp-b13678" if has else None,
        active_sherpa_runtime="sherpa-onnx-v2.0.4" if has else None,
        diarization_ready=has,
        diarization_detail="준비됨 (CAM++)" if has else "미설치",
        stt=stt, llm=llm, stt_level=levels[0], llm_level=levels[1], live=1 if state == "busy" else 0, models=models,
        download=download, last_seen=[now - 3 * minute, None][: len(config["tokens"])], jobs=jobs,
        logs=logs if has else [], secrets=secrets, queue=queue, cloud_enabled=cloud_enabled, egress=egress,
        custom_llm_header_views=custom_llm_header_views,
    )


def answer(state, command):
    token = "lo_example-token-not-real-0123456789abcdef" if "issue_token" in command else None
    error = "지어낸 상태라 바뀌지 않습니다" if command != "status" and not token else None
    return json.dumps(dict(snapshot=snapshot(state), token=token, error=error)).encode()


class Web(BaseHTTPRequestHandler):
    def reply(self, kind, body, status=200):
        self.send_response(status)
        self.send_header("Content-Type", f"{kind}; charset=utf-8")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        file = {"/admin": ("text/html", "admin.html"), "/admin/app.js": ("text/javascript", "admin.js")}.get(self.path.split("?")[0])
        if file:
            self.reply(file[0], (WEB / file[1]).read_bytes())
        else:
            self.reply("text/plain", b"", 404)

    def do_POST(self):
        referer = self.headers.get("Referer", "")
        state = next((s for s in STATES if f"state={s}" in referer), "ready")
        command = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.reply("application/json", answer(state, command))

    def log_message(self, *_):
        pass


def main(state="ready"):
    if state not in STATES:
        sys.exit(__doc__)
    with tempfile.TemporaryDirectory(prefix="weft-preview-") as folder:
        # 잠금이 걸린 폴더에서는 TUI가 서버를 띄우지 않고 소켓에 붙는다.
        with open(Path(folder) / "lock", "w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)

            class Admin(socketserver.StreamRequestHandler):
                def handle(self):
                    for line in self.rfile:
                        self.wfile.write(answer(state, json.loads(line)) + b"\n")

            admin = socketserver.ThreadingUnixStreamServer(str(Path(folder) / "admin.sock"), Admin)
            admin.daemon_threads = True
            threading.Thread(target=admin.serve_forever, daemon=True).start()
            print(f"웹  http://127.0.0.1:8099/admin?state={state}\nTUI cargo run -p weft-server -- --dir {folder}", flush=True)
            try:
                ThreadingHTTPServer(("127.0.0.1", 8099), Web).serve_forever()
            except KeyboardInterrupt:
                pass


if __name__ == "__main__":
    main(*sys.argv[1:2])
