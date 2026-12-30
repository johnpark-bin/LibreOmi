# 자체 서버

[README로 돌아가기](../../README.md)

폰에서 돌리기 어려운 전사·요약 모델을 자기 컴퓨터(Apple Silicon Mac 또는 Linux)에서 돌리는 서버다. 기본
모델 조합은 메모리 24 GB를 기준으로 골랐다. Linux에서는 NVIDIA GPU(CUDA), AMD·Intel GPU(Vulkan), CPU를 지원한다.

## 설치와 첫 실행

```bash
mise trust && mise install
./build.sh build --target server --mode release
mkdir -p ~/.local/bin && cp target/release/libreomi-server ~/.local/bin/
~/.local/bin/libreomi-server
```

관리 화면이 뜬다. `Tab`이나 숫자로 화면을 옮기고, 쓸 수 있는 키는 맨 아랫줄에 나온다.

1. **모델** 화면에서 받을 것을 고르고 `Enter`를 누른다. 처음 받은 모델은 바로 쓴다. 다 받은 모델에서
   `Enter`를 누르면 쓰거나 끈다.
2. **토큰** 화면에서 `n`을 눌러 이름을 적고 토큰을 만든다. 토큰은 이때 한 번만 보이므로 폰에 바로 옮긴다.
3. **상태** 화면에 전사와 요약이 "준비됨"으로 나오면 폰에서 주소와 토큰을 넣는다.

| 받을 것 | 크기 | |
|---------|------|--|
| llama.cpp b13678 | macOS 0.02 GB / Linux CUDA 0.68–0.85 GB, Vulkan 0.03 GB, CPU 0.02 GB | 추론 런타임. 시스템에 `llama-server`가 있으면 없어도 되지만, 확인한 버전은 이것이다. Linux NVIDIA GPU는 드라이버의 CUDA 버전에 맞는 CUDA 빌드를 고른다(`nvidia-smi`로 확인) |
| Cohere Transcribe 2 | 2.27 GB | 전사 |
| Gemma 4 26B-A4B | 14.44 GB | 요약. 앱에서 업체에 맡기거나 아래처럼 에이전트에 맡기면 필요 없다 |
| Gemma 4 12B | 6.98 GB | 요약. 다른 일도 함께 하거나 메모리가 모자랄 때 26B 대신 쓴다 |

받는 크기보다 2 GiB 넘게 비어 있어야 한다. 받다가 끊기거나 `c`로 취소해도 다음에 이어 받는다. 안 쓰는
모델은 아래 폴더의 `models/`에서 파일을 지운다.

## 요약을 Claude Code, Codex, Antigravity에 맡기기

이 컴퓨터에 설치하고 로그인해 둔 Claude Code, Codex, Antigravity가 요약하게 할 수 있다. 큰 모델을 받지 않아도 되고 구독
사용량을 쓴다. **요약할 대화 내용이 그 업체로 나간다.**

```bash
npm install -g @agentclientprotocol/claude-agent-acp   # Claude Code를 쓸 때
npm install -g @agentclientprotocol/codex-acp          # Codex를 쓸 때
agy login                                              # Antigravity를 쓸 때. 따로 설치할 것이 없다
```

**모델** 화면에서 `Claude Haiku`, `Claude Sonnet`, `OpenAI GPT-6 Luna`, `Gemini Helium` 중 하나를 고르고 `Enter`를 누른다. 빠진 것이
있으면 **상태** 화면의 요약 줄에 실행할 명령이 나온다. Codex는 서버 전용 폴더를 쓰므로 로그인을 한 번 따로 한다.
에이전트의 도구와 개인 설정은 꺼지고 대화 기록은 남지 않는다.

구독 로그인을 이렇게 쓰는 조건은 업체마다 다르다. [`../13-model-selection.md`](../13-model-selection.md) §5.1을 먼저
읽는다.

**Antigravity는 기본 설정에서 내용을 제품 개선에 쓰고 사람이 볼 수 있다.** 맡기기 전에 Antigravity 설정에서 데이터
사용을 끈다. 끄고 싶지 않으면 앱의 클라우드 구성에서 Gemini API 키를 쓴다.

## 계속 띄워 두기

관리 화면이 서버를 함께 띄운 경우에는 화면을 닫으면 서버도 끝난다. 늘 켜 두려면 macOS에서는 launchd에,
Linux에서는 systemd 사용자 서비스에 맡긴다.

### macOS (launchd)

`~/Library/LaunchAgents/org.libreomi.server.plist`를 만들고 `사용자`를 자기 계정으로 바꾼다.

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>org.libreomi.server</string>
  <key>ProgramArguments</key>
  <array>
    <string>/Users/사용자/.local/bin/libreomi-server</string>
    <string>serve</string>
  </array>
  <!-- 에이전트에 요약을 맡길 때만. `which claude codex agy node claude-agent-acp`로 나온 폴더를 넣는다. -->
  <key>EnvironmentVariables</key>
  <dict><key>PATH</key><string>/opt/homebrew/bin:/usr/bin:/bin</string></dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardErrorPath</key><string>/Users/사용자/Library/Logs/libreomi-server.log</string>
</dict>
</plist>
```

```bash
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/org.libreomi.server.plist   # 시작
launchctl bootout gui/$(id -u)/org.libreomi.server                                  # 중지
```

### Linux (systemd)

`~/.config/systemd/user/libreomi-server.service`를 만든다.

```ini
[Unit]
Description=LibreOmi Server
After=network-online.target

[Service]
ExecStart=%h/.local/bin/libreomi-server serve
Restart=always
RestartSec=3

[Install]
WantedBy=default.target
```

```bash
systemctl --user daemon-reload
systemctl --user enable --now libreomi-server.service   # 시작 및 자동 실행
systemctl --user restart libreomi-server.service        # 다시 시작
journalctl --user -u libreomi-server.service -f         # 로그 보기
loginctl enable-linger "$USER"                          # 로그아웃 뒤에도 계속 띄워 두기
```

관리 화면을 먼저 닫고 시작한다. 그 뒤에 `libreomi-server`를 부르면 떠 있는 서비스에 붙고, 화면을 닫아도
서비스는 계속 돈다. 상태 화면에서 `i`를 누르면 서버의 버전과 빌드가 나온다. 새 파일로 바꾼 뒤 빌드가 다르다고 나오면
서비스를 중지했다가 시작한다. `libreomi-server --version`은 파일의 빌드를 보인다. 컴퓨터가 잠들면 폰이 닿지 못하므로 잠자기를 끈다.

## 폰에서 닿게 하기

처음에는 이 컴퓨터에서만 닿는다(`127.0.0.1:7443`).

### Tailscale serve (권장)

주소를 그대로 두고 Tailscale이 HTTPS로 넘기게 한다. 폰과 컴퓨터가 같은 tailnet에 로그인해 있고 관리 콘솔에서
MagicDNS와 HTTPS 인증서가 켜져 있어야 한다.

```bash
tailscale serve status                                              # 이미 쓰는 포트를 확인한다
tailscale serve --bg --https=8443 http://127.0.0.1:7443
tailscale serve --https=8443 off                                    # 끌 때
```

1. **상태** 화면에서 `u`를 눌러 받아 줄 Tailscale 로그인(예: `me@example.com`)을 적는다. 여럿이면 쉼표로 나눈다.
   그 밖의 사용자, 사용자가 없는 태그 기기, Funnel로 들어온 요청은 403을 받는다.
2. 폰에는 `https://<기기 이름>.<tailnet>.ts.net:8443`과 토큰을 넣는다. 로그인이 맞아도 토큰은 필요하다.

사용자를 적으면 주소를 `127.0.0.1` 밖으로 바꿀 수 없다. 곧바로 닿는 기기는 로그인을 지어낼 수 있기 때문이다.
인증서를 발급하면 기기 이름이 공개 인증서 기록에 남는다.

### 브라우저에서 관리하기

위의 Tailscale 사용자를 적은 뒤 **상태** 화면에서 `w`를 누르면 `https://<기기 이름>.<tailnet>.ts.net:8443/admin`이
열린다. 다시 누르면 닫힌다. 상태와 로그를 보고, 모델을 받거나 바꾸고, 토큰을 만들거나 폐기하고, 대기 작업을 지울 수
있다. 목록에 적은 사용자는 누구나 관리할 수 있다. 여는 주소, 사용자 목록, 웹 관리 화면 자체는 이 컴퓨터의 관리
화면에서만 바꾼다.

### 주소를 직접 열기

**상태** 화면에서 `a`를 눌러 주소를 바꾼다. 토큰만 확인한다.

- VPN을 쓰면 이 컴퓨터의 VPN 주소를 넣는다. 예: `100.64.0.1:7443`. 그러면 그 망에서만 닿는다.
- 같은 공유기 안에서만 쓰면 이 컴퓨터의 내부 주소나, 모든 망에 여는 `0.0.0.0:7443`을 넣는다.
- 서버는 `http`만 쓴다. VPN 밖에서는 오디오와 토큰이 암호화되지 않으므로 공유기의 포트를 인터넷에 열지
  않는다. `https`가 필요하면 앞에 직접 둔다.

## 토큰

폰마다 하나씩 만든다. 잃어버렸거나 더 쓰지 않으면 **토큰** 화면에서 `d`로 폐기한다. 서버에는 해시만 있어
토큰을 다시 볼 수 없다. 잊었으면 새로 만든다.

## 저장하는 것

macOS는 `~/Library/Application Support/libreomi-server/`, Linux는 `~/.local/share/libreomi-server/`
(`XDG_DATA_HOME`이 절대 경로면 `$XDG_DATA_HOME/libreomi-server/`)에 설정, 모델, 대기열이 있다. `--dir <폴더>`로 바꾼다.
오디오는 전사가 끝나면 바로 지우고, 결과는 폰이 가져가거나 7일이 지나면 지운다. 로그에 전사 내용과 토큰은
남지 않는다.

## 문제가 생기면

| 증상 | 할 일 |
|------|-------|
| 상태에 "초 뒤 다시 시작"이 반복된다 | 뒤에 나오는 이유를 본다. 메모리가 모자라면 12B로 바꾼다 |
| 주소를 "열지 못함" | 다른 프로그램이 포트를 쓰거나 VPN이 꺼져 있다. 풀리면 스스로 다시 연다 |
| 폰이 401을 받는다 | 토큰이 틀렸거나 폐기됐다. 새로 만든다 |
| 폰이 403을 받는다 | 폰의 Tailscale 로그인이 **상태** 화면의 목록에 없거나, `tailscale serve`를 거치지 않는 주소를 넣었다 |
| "같은 폴더를 쓰는 서버가 이미 떠 있다" | 관리 화면이나 백그라운드 서비스가 이미 돌고 있다 |
