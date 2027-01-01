# 매뉴얼: Weft macOS 데스크톱 앱

Rust·GPUI 기반 macOS 앱(`apps/macos`, `Weft.app`)의 빌드, 실행, 보안 모드, 단축키 안내다.
최소 지원 환경은 macOS 14.4+ (Apple Silicon 우선)다.

## 빌드와 실행

```bash
./build.sh test --target app --platform macos          # rustfmt, clippy(-D warnings), 단위 테스트
./build.sh build --platform macos                      # target/macos/Weft.app 번들 조립 및 로컬 서명
./build.sh install --platform macos                    # dev 빌드 후 ~/Applications/Weft.app 원자적 설치·서명 검증
./build.sh install --platform macos --mode release     # release 빌드 후 ~/Applications/Weft.app 원자적 설치·서명 검증
./build.sh run --platform macos                        # 빌드 후 target/macos/Weft.app 실행
```

`install --platform macos`는 `build` 뒤 같은 파일시스템의 임시 폴더에 `ditto`로 스테이징하고, 실행 중인 기존
`~/Applications/Weft.app`에 정상 종료(`osascript`, 지연 시 대상 경로 매칭 PID 종료 폴백)를 요청한 다음 원자적으로
교체하고 `codesign --verify --deep --strict`로 재검증한다. 교체나 서명 검증에 실패하면 기존 앱을 복원한다.
설치 폴더는 `WEFT_MACOS_INSTALL_DIR`로 바꿀 수 있으며(기본 `~/Applications`, macOS 표준 사용자 앱 폴더) macOS에서는 `--device` 옵션을 받지 않는다.

## 데이터 위치 및 보안

- 앱 데이터: `~/Library/Application Support/Weft/` (`weft.db`, 구 `libreomi.db` 자동 이행)
- API 키·서버 토큰: macOS Keychain (`org.weft.app`)
- 전송 정책(회사 보안 모드):
  - `표준`: 온디바이스·자체 서버·클라우드 모두 허용
  - `사설망·로컬 전용`: 클라우드 차단, 자체 서버는 `X-Weft-Local-Only: 1` 확인 시에만 허용(Fail-Closed)
  - `기기 내 완결`: 모든 원격 전송 차단(로컬 전용)
- 요약 끄기(`사용 안 함(전사 전용)`): LLM 없이 전사·타임라인·Markdown 노트만 저장

## 주요 단축키

| 단축키 | 동작 |
|--------|------|
| `Cmd+,` | 설정 열기 |
| `Cmd+1` ~ `Cmd+5` | 실시간 / 기록 / 메모리 / 태스크 / 질문하기 |
| `Shift+Cmd+2` | 캘린더 뷰 |
| `Opt+Cmd+S` | 사이드바 보기/가리기 |
| `Shift+Cmd+R` | 녹음 시작 / 종료 |
| `Shift+Cmd+P` | 일시 중지 / 재개 |
| `Shift+Cmd+M` | 북마크·메모 추가 (`Cmd+M`은 창 최소화) |
| `Shift+Cmd+C` | 전체 대화 복사 |
| `Cmd+E` | 선택한 기록 제목·요약 편집 (캘린더 인라인 상세 포함) |
| `Cmd+F` / `Alt+Cmd+F` | 기록 검색(목록·상세 문맥 분기) / 대화 내 검색 직행 |
| `Cmd+C/V/X/A/Z`, `Shift+Cmd+Z` | 표준 편집 동작 |
| `Cmd+W`, `Cmd+M`, `Cmd+H`, `Cmd+Q`, `Ctrl+Cmd+F` | 창 닫기, 최소화, 가리기, 종료(녹음 중 확인), 전체 화면 |

## Weft 정보(About) 페이지

상단 메뉴 `Weft → Weft에 관하여`, `도움말 → Weft 정보`, 또는 `설정 → Weft 정보`에서 버전,
빌드 코드, 빌드 커밋, 빌드 일자, 번들 ID, macOS 버전, 아키텍처를 확인하고 `전체 복사`할 수 있다.

## 문제 해결 및 참고

- **시스템 오디오·마이크 권한**: 시스템 설정 → 개인정보 보호 및 보안에서 `Weft` 권한을 확인한다.
- **폐쇄망·Zscaler 보안 프록시(`invalid peer certificate`)**: 모델·런타임·`TinyASR` 다운로드 및 클라우드·자체 서버 HTTPS/WSS 통신은 `rustls-platform-verifier`(macOS에서 `Security.framework`/Keychain 위임)로 시스템 인증서를 자동 신뢰하며, `127.0.0.1` loopback 호출만 프록시를 우회(`proxy(None)`)한다. Keychain에 없는 사내 루트 CA가 있으면 `WEFT_CA_BUNDLE=/path/to/corp-ca.pem`(또는 `SSL_CERT_FILE`) 환경변수로 실행한다(OS 저장소와 병합, 손상·누락 시 fail-closed, 검증 비활성화 우회 없음).
- **기존 `LibreOmi` 데이터 이행**: `weft.db`가 없는 폴더에 `libreomi.db`가 있으면 첫 실행 시 자동 이행한다.
- **앱 표시 언어**: `설정 → 일반`에서 `시스템 기본 (OS)` / `English` / `한국어`를 바꾸면 메뉴 막대·본문·입력 안내·위젯 스냅샷(`app_language`)이 즉시 전환된다.
- **설정 계층 분리 및 서버·클라우드·ACP 편집**: `처리 구성`(전송 정책·1순위·활성 온디바이스 모델 선택기·자동 요약·Fallback 순서·전사 언어·오디오 보관), `온디바이스 모델`(6대 전사·3대 추론·공용 화자 구분 선택 및 `로컬 추론 런타임` 설치/감지, TinyASR 스레드 `자동(0)/1/2/4/6/8` 포함), `클라우드 모델`(제공자별 Keychain 키·선택 모델·`/models` 조회·`Custom` 조건부 `OpenCode Go`/커스텀 헤더·연결 테스트), `로컬 ACP`(`SettingsTab::Acp`, `claude-haiku`/`claude-sonnet`/`codex`/`antigravity`/`opencode`/`custom` 6종 프리셋·자동 진단·비블로킹 연결 테스트, `Standard` 정책 전용), `자체 서버`(이름·URL·토큰·활성·우선순위 편집 및 연결 시험)를 같은 계층 탭으로 분리해 관리한다.
- **권한 관리**: `설정 → 데이터 · 앱 → 권한 관리`(`SettingsTab::Permissions`)에서 마이크(필수)·블루투스·로컬 캘린더·시스템 오디오(Process Tap)·알림 상태를 확인하고 직접 요청하거나 시스템 설정으로 바로 이동한다.
- **메모리·태스크·질문하기**: 빈 입력 시 포커스·안내 토스트와 IME 가드 `Enter` 제출을 지원하며, 메모리 인라인 수정, 태스크 제목·기한(`YYYY-MM-DD[ HH:MM]`, `내일 09:00`, `기한 해제`) 편집·정렬·지남 표시, 질문 응답 로딩·실시간 반영·미설정/정책 차단 바로가기 및 원본 대화 이동을 제공한다.
- **캘린더 계정 그룹핑·인라인 상세**: `로컬 캘린더`에서 계정(`source_name`)별 `N/M` 헤더와 전체 선택/해제 토글을 제공하며, `캘린더` 뷰에서 대화를 클릭해도 좌측 6주 월간 격자를 유지한 채 우측 패널이 `아젠다 ↔ 인라인 대화 상세`로 전환된다.
- **기록 편집·교정·검색·Omi 기기 제어**: `기록`에서 빈 제목 `제목 입력` 빠른 버튼·`Cmd+E` 편집·빈 요약 전사 발췌·목록 검색 스니펫 강조·대화 내 검색(`Cmd+F`/`Alt+Cmd+F`, `N / M` 건수·`Enter`/`Shift+Enter`·`↑`/`↓` 점프·첫 매칭 스크롤)·`다시 요약`·전사 조각 편집/원문 복원/교정 제안/메모리 추가·다중 선택 일괄 삭제를 지원한다. `오디오 · 기기`에서 Omi BLE 버튼 매핑·마이크 게인(`0–8`)·LED 밝기(`0–100%`)·SD 카드 동기화를 다룬다.
- **비정상 종료 복구**: 녹음 중 앱이 종료되면 `.recovery_session.meta`와 `.recovery_session.pcm`으로 재시작 시 동일 대화에 원음을 자동 연결하거나 `실시간` 화면 상단 복구 배너에 표시한다.
- **타임스탬프 및 입력 소스 구분**: `실시간`·`기록` 화면은 OS 로컬 타임존 기준 시작 날짜·시각(`YYYY-MM-DD HH:mm:ss`)과 발언별 절대/상대 시각(`HH:mm:ss (+MM:SS)`, 1시간 이상 `+H:MM:SS`)을 함께 표시한다. `실시간` 상단 입력 소스 트랙은 `Mac 오디오`(마이크·시스템 소리·혼합)와 `외부 기기`(`Omi BLE`)를 수직 구분선으로 나눠 표시한다.
- **상태 영속화 및 장치 회귀**: 선택한 입력 마이크(`selected_mic_uid`/`selected_mic_name`), 캡처 모드, 입력 게인, 사이드바 펼침, 확대/축소 배율, Omi 진단 펼침 상태는 앱 재기동 후에도 유지된다(시작 화면은 `실시간` 고정). 저장된 장치가 목록에서 사라지면 시스템 기본 입력 장치로 안전하게 회귀하고 토스트로 알린다.
- **온디바이스 6대 STT · 3대 LLM · 공용 화자 구분 (`UM-06`–`UM-07`)**: `설정 → 온디바이스 모델`은 **`전체 | 전사 | 추론 | 화자 구분`** 필터와 3대 그룹(`전사 모델 (STT)` / `추론 · 번역 모델 (LLM)` / `공용 화자 구분 모델`)으로 구성되며, 모델별 종속 설정(`TinyASR` 언어 고정·스레드·38개 언어팩 포함, `Cohere` 언어/구두점/ITN, `SenseVoice` 언어/ITN, `Whisper` 언어/스레드, `Qwen3-ASR` 언어/청크/hotwords, `Nemotron` 지연 청크, `LLM` 스레드/`--reasoning off`/GPU/컨텍스트, `pyannote` 켜기/끄기/`CAM++` vs `TitaNet`/임계값/최대 화자 수)은 각 모델 카드 하위 패널에서 관리한다.
  - **STT 6대 군**: `TinyASR`(코어), `SenseVoice Small`(`sherpa-onnx`), `Cohere Transcribe 2 2B`(`llama-server`)/`Nano`(`sherpa-onnx`), `Qwen3-ASR 0.6B`(`sherpa-onnx`)/`1.7B`(`llama-server`), `Whisper small`/`large-v3-turbo`(`whisper-cli`), `Nemotron 3.5 Streaming`(`sherpa-onnx`).
  - **LLM 3대 군(`llama-server`)**: `Gemma 4 12B / 26B-A4B`, `Qwen3 4B/8B/14B`·`Qwen3.5 4B/9B`, `Hy-MT3 1.8B`.
  - **공용 화자 구분**: `pyannote-segmentation-3.0` + `3D-Speaker CAM++`(기본) / `NeMo TitaNet Large`(대안)를 `sherpa-onnx v2.0.4` CLI(`osx-arm64-shared-no-tts`, SHA-256 검증 1클릭 설치)로 자동 배선한다. 파일 전사·가져오기(`TinyASR` 포함)와 **모든 실시간 캡처 모드(`MicOnly`, `SystemOnly`, `MicAndSystem`, `OmiBle`) 종료 시** 전체 PCM 백그라운드 재화자구분(`retained_audio_anchors` 매핑, `화자 1, 2, …` 압축, 수동 화자 이름 충돌 방지)이 동작하며, 기록 상세 툴바의 **`화자 다시 구분`** 버튼으로 기존 원음(16 kHz 모노 `.wav`)에도 언제든 재실행할 수 있다.
  - **`llama.cpp b13678` (17.9 MB, `Cohere 2B`·`Qwen3-ASR 1.7B`·`Gemma`/`Qwen`/`Hy-MT`용)**: 앱에 번들하지 않으며 `WEFT_LLAMA_SERVER` → `~/Library/Application Support/Weft/runtime/llama.cpp-b13678` → `weft-server/runtime/llama.cpp-b13678` → `PATH` 순으로 탐지한다. 미설치 시 `로컬 추론 런타임` 카드에서 **1클릭 다운로드**(이어받기·취소·SHA-256 검증, `기기 내 완결` 모드에서도 명시 클릭 허용)로 설치한다. 실행 시 `127.0.0.1` loopback + `--offline` + stdin 워치독 + 유휴 120초 자동 해제로 동작해 외부 네트워크 연결이 0회다.
  - **`whisper-cli` (`Whisper large-v3-turbo Q8`용)**: `WEFT_WHISPER_CLI` → `~/Library/Application Support/Weft/runtime/whisper-cli` → `PATH`·`/opt/homebrew/bin`·`/usr/local/bin` 순으로 탐지한다. 미설치 시 `brew install whisper-cpp` 명령 복사와 새로고침을 제공하며, Homebrew `whisper.cpp`의 Metal 가속(`libggml-metal.so`)을 외부 서브프로세스로 활용한다.
  - **`실시간` 화면 미설치 배너**: 선택한 STT 모델의 준비 상태에 따라 `TinyASR` 팩 받기 / `Cohere` `llama.cpp` 1클릭 설치 / `Whisper` 명령 복사 / `온디바이스 모델` 탭 이동 버튼을 바로 띄운다. `weft-server` 감지 상태도 같은 런타임 카드에서 확인한다.
- **메뉴 막대·데스크톱 위젯(`WeftWidget.appex`)**: 3종 WidgetKit(`WeftStatusWidget`, `WeftQueueWidget`, `WeftQuickRecordWidget`)과 메뉴 막대 `입력 소스` 서브메뉴, `설정 → 일반`의 `위젯 기본 입력 소스`로 소스 전환·대기열 진행률/ETA 모니터링·빠른 녹음을 제공한다. 로컬 Ad-hoc 서명 빌드는 `pluginkit`에 등록되지만 macOS 27 `chronod`가 캐시에서 제외(`isApple? false`)하므로 메뉴 막대 위젯을 바로 사용하거나, `WEFT_SIGNING_TEAM`·`WEFT_SIGNING_IDENTITY`로 서명해 빌드한다.
- **글로벌 단축키·화상회의 감지 배너**: `설정 → 일반`에서 기본 꺼짐 선호 상태를 저장할 수 있으며, 전역 리스너와 CoreAudio 마이크 점유 모니터는 후속 런타임에서 연결한다.
