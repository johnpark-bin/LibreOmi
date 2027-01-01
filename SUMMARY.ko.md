# Weft 요약 (프로젝트 소유자용)

2027-01-01 기준입니다. 지금의 결정, 남은 일, 소유자만 할 수 있는 일을 모았습니다. 근거와 작업별 상태의 원본은
[재작성 계획](docs/12-native-rewrite-plan.md), [기능 확장 계획](docs/15-feature-expansion-plan.md),
[기록·대기열·처리 탄력성·버튼 설정 계획](docs/16-operations-ux-plan.md),
[Weft 리브랜딩·macOS 데스크톱·회의 전사·보안 모드·캘린더·다화자 계획](docs/17-macos-desktop-plan.md),
[전 플랫폼 완성도 보완·재귀 검수 계획](docs/19-polish-and-audit-loop-plan.md),
[타임스탬프·장치 영속화·권장 모델·모바일 UX 정합 계획](docs/20-ux-parity-models-timestamp-plan.md),
[설정 계층·클라우드·오디오 버그·Galaxy Fold·플랫폼 동등화·위젯 소스 계획](docs/21-parity-settings-audio-fold-plan.md),
[3종 위젯·Omi 버튼·Fold/Live 재설계·macOS ACP·권한/캘린더/검색 계획](docs/22-widgets-omi-fold-acp-search-plan.md),
[macOS·Android 온디바이스 전사/요약 모델 교체·실행 계획](docs/23-ondevice-model-switching-plan.md),
[통합 온디바이스 모델 확장·공용 화자 구분·유형별 UI 계획](docs/24-unified-ondevice-models-diarization-plan.md)이고, 다르면 그쪽이 맞습니다.

## 1. 지금의 결정

- **프로젝트명 `Weft` 및 포지셔닝 재정의(2026-12-31)**: `LibreOmi`에서 **Weft**로 단계적 완전 전환합니다(목표 앱 ID `org.weft.app`, 구 DB·프로토콜·Obsidian 마커 하위 호환 이행 포함). 삶의 이벤트와 기록을 수집해 개인의 맥락을 축적하는 로컬 우선 플랫폼으로 포지셔닝하며, 음성 전사·요약(Omi·macOS·휴대폰)은 확장 가능한 핵심 수집원 중 하나입니다.
- Flutter 앱을 Rust 코어와 Kotlin(Android)·Swift(iOS) 앱으로 다시 썼습니다. Flutter 코드는 소유자 승인으로 전체 실기기
  검증보다 먼저 지웠고, 커밋 `6631a3c`에 남아 있습니다(RW-41).
- Rust·GPUI 기반 macOS 데스크톱 앱(`apps/macos`, `Weft.app`)을 추가하기로 결정했습니다(2026-12-31, [`17`](docs/17-macos-desktop-plan.md)). macOS 자체 오디오(마이크·시스템 오디오·Gain)와 Omi BLE, 3단계 외부 통신 차단 모드·요약 끄기(macOS·Android 공통), 수동 회의 세션·전체 복사, 캘린더 뷰(선택적 로컬 캘린더), 다화자 분리, 시스템 메뉴·HIG 기본 배선·정보 페이지, 메뉴 막대·WidgetKit 위젯을 다룹니다.
- 전사와 요약은 폰, 클라우드, 자체 서버 중에서 고릅니다. 기본은 폰 전사와 클라우드 요약입니다.
- 기록의 원본은 폰의 SQLite이고, 고른 폴더에 Markdown 사본을 씁니다. Obsidian에서 고친 내용은 앱이 읽지 않습니다.
- 자체 서버는 Apple Silicon Mac 또는 Linux에서 돌리고, 폰의 MCP 서버는 Tailscale 안에서 읽기만 됩니다.
- 녹음을 끄면 다시 켤 때까지 Omi가 붙어도 녹음하지 않습니다.
- iOS는 빌드만 유지합니다.

## 2. 남은 일

구현은 대부분 끝났고 실기기 확인이 남았습니다.

| 할 일 | 작업 | 절차 |
|------|------|------|
| 이탈, 재부팅, 버튼, SD 전송, 통화 중 녹음 | RW-20–RW-23, RW-26 | [`09`](docs/09-device-verification.md) §11 |
| 온디바이스 전사와 요약의 긴 측정, 모델 재선정 | RW-03, RW-24 | [`13`](docs/13-model-selection.md) §8 |
| 빈 상태에서 관리 화면만으로 서버를 설정해 폰까지 연결 | RW-31–RW-33 | [`manual/server.md`](docs/manual/server.md) |
| 일시 중지, 위젯, 저장소 표시, 무소식 알림 | FX-11–FX-13, FX-52 | `09` §12.1–12.7 |
| 폰의 Obsidian에서 노트 확인 | RW-25, FX-23 | `09` §12.8 |
| 실제 Tailscale로 MCP 연결 | FX-33 | `09` §12.9 |
| 전체 동등성 점검, 그다음 앱 id에서 `.next`를 뗄지 결정 | RW-40 | 위가 끝난 뒤. 떼면 기록을 JSON으로 옮겨야 합니다 |
| 타임라인 시분초, 대기열 진행률·ETA, 다중 서버·Fallback, Omi 버튼 설정, 온디바이스 전사(`TinyASR`·`Cohere Nano`·`SenseVoice`) | OP-10–OP-60 | [`16`](docs/16-operations-ux-plan.md) §8 (`OP-52`는 `sherpa-onnx 2.0.4` 내장 확인으로 버전 변경 없이 [`23`](docs/23-ondevice-model-switching-plan.md) `OM-04`–`OM-06`에서 완료, 실기기 확인은 `09` §13) |
| Weft 리브랜딩·확장 아키텍처, macOS(GPUI) 앱, 3단계 전송 차단·요약 끄기, 회의 세션·복사, 캘린더 뷰, 다화자 분리, 시스템 메뉴·정보 페이지, 메뉴 막대·WidgetKit 위젯 | DT-01–DT-70 | [`17`](docs/17-macos-desktop-plan.md) §8 (코드 구현·빌드·설치 완료; 실기기 QA·평가셋 `DQ-1`/`DQ-2`·서명 팀 `DQ-6` 잔여) |

## 3. 소유자 결정 확정 (2027-01-01)

| 질문 | 확정 결정 | ID |
|------|-----------|----|
| `sherpa-onnx` 버전 변경(`Cohere Transcribe 2 Nano`) | **버전 `2.0.4` 유지 확정(`build.gradle.kts` 미변경)** — `2.0.4` AAR에 `OfflineCohereTranscribeModelConfig`·`OfflineSenseVoiceModelConfig`가 이미 내장돼 있음을 확인해 [`23`](docs/23-ondevice-model-switching-plan.md)(`OM-04`–`OM-06`)에서 버전 변경 없이 연결 | [`16`](docs/16-operations-ux-plan.md) OQ-7 (`OP-52`) · [`23`](docs/23-ondevice-model-switching-plan.md) |
| macOS 서명·배포 방식 | **로컬 개발 서명(`Apple Development` 자동 감지 또는 Ad-hoc)** — 유료 Apple Developer 등록 보류 | [`17`](docs/17-macos-desktop-plan.md) DQ-6 (`DT-62`) |
| Android `.next` 제거 시점 | **제거 가능(릴리스 전환 시)**. 설정값·DB는 JSON 이행으로 최대한 보존 | [`12`](docs/12-native-rewrite-plan.md) RW-40 |
| Omi 펌웨어 `3.0.23+` 업그레이드 | **밀린 녹음 전체 동기화 후 가능 시 업그레이드** | [`upstream-features`](docs/specs/upstream-features.md) C-3 |
| Google AI / Claude 구독 요금제 | **웹 조사 반영 완료(2027-01-01)**: Pro $19.99($10 크레딧) · Ultra 5x $99.99($40) · Ultra 20x $199.99($100) · Claude Pro $20($0) · Max $100($100) · Ultra $200($200) | [`13`](docs/13-model-selection.md) RW-03 |
| Android `Nemotron 3.5` 유지 여부 | **유지하되 앱에서 권장 모델(`TinyASR`) 명확히 제안** | [`16`](docs/16-operations-ux-plan.md) OQ-8 (`OP-53`) |
| 오디오 보관·Pin 예외 | **기본값 `7일 보관(Keep7Days)` + 5단계 선택(`즉시 삭제`/`1일`/`7일`/`30일`/`직접 삭제`) + 대화별 Pin 보호(자동 삭제 예외)** | [`17`](docs/17-macos-desktop-plan.md) DQ-3 |
| 전 플랫폼 완성도 보완·재귀 검수 루프 | **전 플랫폼 보완 후 독립 검수 에이전트 기반 최소 3회 재귀 검수·개선(`PL-01`–`PL-10`, 완료)** | [`19`](docs/19-polish-and-audit-loop-plan.md) |
| 타임스탬프·장치 영속화·권장 모델·모바일 UX 정합 | **완료(`UX-01`–`UX-10`, `UXD-9`–`UXD-12`)**: 시작 날짜·시각/상대 시각 동시 표기, 장치/UI 영속화 및 소스 구분, macOS 고정확도 모델 설치 제안·Android Gemma 상단 노출, macOS→Android UX 이식 및 3회 재귀 검수·로컬 설치 완료 | [`20`](docs/20-ux-parity-models-timestamp-plan.md) |
| 설정 계층 분리·클라우드(OpenCode Go)·Android 오디오 버그·Galaxy Fold·플랫폼 동등화·위젯 소스 | **완료(`PF-01`–`PF-15`, `PFD-1`–`PFD-10`)**: 무요약 제목 수동 편집, Android 오디오 무음 버그 해결, `처리 구성`↔`온디바이스`/`클라우드`/`자체 서버` 분리 및 서버 편집, Custom 조건부 노출+범용 헤더/`{{session_id}}`+OpenCode Go 프리셋+전 제공자 `/models`+연결 테스트, Galaxy Fold 연속성·2패인·가로/세로, OS 비제약 전 기능 동등화, 위젯 소스 전환 및 3회 재귀 검수·설치 완료 | [`21`](docs/21-parity-settings-audio-fold-plan.md) |
| 3종 위젯·Omi 버튼 소스 분리·Fold 연속성/Live 재설계·macOS ACP/메모리·권한/캘린더/검색 | **완료(`WF-01`–`WF-15`, `WFD-1`–`WFD-13`)**: Android·macOS 3종 위젯, Omi 버튼 소스 분리·문법 통일, Fold 연속성·`LiveScreen` 단일 시선 캔버스, macOS 메모리·태스크·질문·로컬 ACP·`build.sh install`, 통합 권한·캘린더 그룹핑/인라인 상세·대화 내 검색 및 3회 재귀 검수·설치 완료 | [`22`](docs/22-widgets-omi-fold-acp-search-plan.md) |
| macOS·Android 온디바이스 전사/요약 모델 교체·실행 배선 | **완료(`OM-01`–`OM-12`, `OMD-1`–`OMD-4`)**: macOS STT(`TinyASR`·`Cohere Transcribe 2 2B`·`Whisper large-v3-turbo`) + LLM(`Gemma 4 12B`·`26B-A4B`) 선택·실행(`llama.cpp b13678` + `whisper-cli`), Android `sherpa-onnx 2.0.4` 유지 + `TinyASR`↔`Cohere Nano`↔`SenseVoice Small`(+`Nemotron` 호환) 배선 및 3회 재귀 검수·설치 완료 | [`23`](docs/23-ondevice-model-switching-plan.md) |
| 통합 온디바이스 모델 확장(6대 전사·3대 추론·공용 화자 구분) 및 유형별/모델 하위 설정 UI | **결정 확정(`UMD-1`–`UMD-5`, 구현 대기 `UM-01`–`UM-14`)**: Android·macOS·Server 전 표면 6대 STT 군(`SenseVoice Small`·`TinyASR`·`Cohere 2/Nano`·`Qwen3-ASR`·`Whisper small/large`·`Nemotron`) + 3대 LLM 군(`Gemma`·`Qwen`·`Hy-MT`, Android 심볼 격리 `libweft_llama` 추가) + 공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++` 기본/`NeMo TitaNet` 대안), 유형별 3대 그룹핑 및 모델 종속 설정의 모델 카드 하위 배선, 3회 재귀 검수 | [`24`](docs/24-unified-ondevice-models-diarization-plan.md) |
| `DQ-1`/`DQ-2`/`DQ-4`/`DQ-5`/`DQ-7`/`DQ-8`/`OQ-1`–`OQ-6`/`FQ-5`–`FQ-7` | **수용 확정** (`DQ-4` 글로벌 단축키·`DQ-8` 화상회의 배너는 기본 꺼짐·설정 토글 유지) | 각 계획 문서 |

소유자만 할 수 있는 일: 앱에 API 키 넣기, Codex의 서버 전용 로그인, 릴리스 서명 키 보관
([`08`](docs/08-dev-workflow.md) §7.2), 폰과 Omi의 손 조작, 태그와 릴리스 요청.

열린 이슈는 실기기 확인이 남은 #11(폰 마이크)과 #13(기기 설정)뿐입니다.

## 4. 알아 둘 위험

- 제조사의 절전 기능이 녹음 서비스를 멈출 수 있습니다. 배터리 최적화에서 제외해야 합니다.
- 온디바이스 모델은 메모리를 많이 씁니다. 추론 중에 모자라면 앱이 꺼질 수 있습니다.
- 서명 키를 잃으면 설치된 앱을 업데이트할 수 없습니다.
- 펌웨어 3.0.23 이상은 실기기로 확인하지 않았습니다.
