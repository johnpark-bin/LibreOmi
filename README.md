# Weft

> 이전 프로젝트명: `LibreOmi` (단계적 리브랜딩 계획은 [`docs/17-macos-desktop-plan.md`](docs/17-macos-desktop-plan.md) `DT-02`–`DT-04` 참고)

삶의 이벤트와 기록을 수집해 개인의 맥락(타임라인·메모리·태스크·지식 노트·MCP)을 엮는 로컬 우선 기록 앱입니다.
Omi 웨어러블(Friend / DevKit / CV 1), macOS, 휴대폰 등에서 들어오는 음성 전사와 요약이 핵심 수집원이며,
로컬 캘린더·메모 및 향후 다른 생활 기록 수집원으로 확장할 수 있습니다. 기록은 기기의 SQLite에 저장하고,
계정은 없으며 외부 서비스 키는 사용자가 직접 넣습니다.

이 문서는 **프로젝트 매뉴얼의 진입점**입니다. 세부 절차는 아래 "문서 지도"의 링크를 따릅니다.

## 핵심 원칙

- **로컬 우선**: 기록의 원본은 앱 전용 저장소에 있습니다. JSON으로 내보내고 가져올 수 있습니다.
- **고른 곳으로만 전송**: 오디오와 전사문은 사용자가 고른 업체나 자기 서버로만 나갑니다. 전사와 요약을 모두
  폰에서 하면 키도 네트워크도 필요 없습니다. 키는 Android Keystore로 보호합니다.
- **Android·macOS 지원**: Android 앱과 Rust·GPUI 기반 macOS 앱(`Weft.app`)을 지원합니다([`docs/17-macos-desktop-plan.md`](docs/17-macos-desktop-plan.md)). iOS는 빌드되는 상태만 유지합니다.

## 현재 상태

Flutter 앱을 Rust 코어와 네이티브 앱으로 다시 썼고 Flutter 코드는 지웠습니다. 공개 릴리스는 아직 없습니다.

| 구현 | 위치 | 상태 |
|------|------|------|
| Android 앱 | `apps/android`, `crates/core`, `crates/ffi` | 기능 구현을 마치고 실기기 검증 중 |
| macOS 앱 | `apps/macos`, `crates/core` | Rust·GPUI 전체 기능 구현·`Weft.app` 릴리스 설치 완료, 실기기 QA 잔여([`docs/17-macos-desktop-plan.md`](docs/17-macos-desktop-plan.md)) |
| 자체 서버 | `crates/server` | Apple Silicon Mac·Linux에서 도는 선택 기능. 폰과 이어 확인했습니다 |
| iOS 셸 | `apps/ios` | 코어를 링크한 최소 앱. 서명 없이 빌드만 됩니다 |

남은 일과 소유자가 정할 것은 [`SUMMARY.ko.md`](SUMMARY.ko.md)에, 작업별 상태는 문서 지도의 "계획"에 있습니다.

## 주요 기능

| 영역 | 내용 |
|------|------|
| 녹음 | Omi나 휴대폰 마이크, 실시간 자막, 자동 재연결, 화면이 꺼져도 유지, 일시 중지, 홈 화면 위젯 3종 |
| 처리 | 온디바이스 6대 STT(`TinyASR`·`SenseVoice`·`Cohere`·`Qwen3-ASR`·`Whisper`·`Nemotron`)·3대 LLM(`Gemma`·`Qwen`·`Hy-MT`)·공용 화자 구분(`pyannote`+`CAM++`/`TitaNet`), 클라우드, 자체 서버. 권장은 온디바이스 전사와 클라우드 요약 |
| 기록 | 대화, 검색 강조·점프, 캘린더, 메모리, 태스크와 리마인더, 질문하기, 이름과 용어 목록, 통계 |
| 기기 | 밀린 녹음 옮기기, 배터리·저장소 상태, 마이크 감도와 LED |
| 연동 | Obsidian용 [Markdown 노트](docs/manual/notes.md), 읽기 전용 [MCP 서버](docs/manual/mcp.md), JSON 백업 |
| 언어 | 영어, 한국어 |

## 요구사항

- **macOS나 Linux**와 [mise](https://mise.jdx.dev). JDK 17, Rust, cargo-ndk의 버전은 `mise.toml`에
  고정돼 있습니다.
- **Android SDK와 NDK**: 설치는 [`docs/04-android-platform-notes.md`](docs/04-android-platform-notes.md) §1.
- **Android 폰**(8.0 이상, 12 이상 권장)과 **Omi 기기**: 에뮬레이터로는 실제 BLE를 확인할 수 없습니다.
- 선택: 자체 서버는 Apple Silicon Mac 또는 Linux, iOS 빌드는 Xcode가 필요합니다.

## 빠른 시작

```bash
mise trust && mise install
./build.sh run                   # 연결된 폰에 빌드·설치·실행
./build.sh test                  # 전체 테스트
```

나머지 명령은
[`docs/manual/build.md`](docs/manual/build.md)에 있습니다.

## 앱 사용법

1. **첫 실행**: 개인정보와 권한 안내를 확인하고 요청하는 권한을 허용합니다.
2. **처리하는 곳**: `설정` → `처리 구성`에서 전송 정책·경로·Fallback을 고릅니다. 각 백엔드의 세부 설정은
   `온디바이스 모델`, `클라우드 모델`(업체별 API 키·모델 조회·Custom 헤더·연결 테스트),
   [자체 서버](docs/manual/server.md)(다중 서버 편집·우선순위·토큰)에서 관리합니다. 대기열·질문 Fallback과
   서버의 클라우드 경로·과부하 상한은 사용자가 켠 때에만 동작합니다. 요약 키가 없어도 녹음과 전사, 수동 제목 입력은 됩니다.
3. **연결**: `실시간` 탭의 `기기 찾기`로 Omi에 연결하면 녹음이 저절로 시작됩니다. Omi가 없으면 휴대폰
   마이크로 녹음합니다.
4. **대화**: 2분 동안 말이 없거나 Omi를 두 번 누르면 저장됩니다. 한 번 누르면 질문이 시작되고, 다시 누르면
   답이 알림으로 옵니다.
5. **끄기**: `듣기 중지`를 누르면 다시 켤 때까지 Omi가 붙어도 녹음하지 않습니다. 위젯으로도 켜고 끕니다.
6. **백그라운드**: 배터리 최적화에서 제외하는 것을 권합니다.

## 문제 해결

- **기기가 보이지 않음**: 블루투스 권한과, Omi에 이미 연결된 다른 앱이 있는지 봅니다. Android 11 이하는 스캔에
  위치 권한이 필요합니다.
- **화면을 끄면 멈춤**: 배터리 최적화 예외와 제조사의 절전 설정을 확인합니다. 앱의 배터리 안내에 단계가 있습니다.
- **요약이 없음**: `설정` → `처리 대기열`에서 멈춘 이유를 보고, 키나 모델을 고친 뒤 다시 시도합니다.
- **폐쇄망·보안 프록시(`invalid peer certificate`)**: Weft는 OS 시스템 인증서를 자동 신뢰합니다. 추가 사내 CA(PEM)는 `WEFT_CA_BUNDLE`/`SSL_CERT_FILE` 환경변수로 주입하며, 빌드 타임 Gradle 안내는 [`docs/manual/build.md`](docs/manual/build.md)에 있습니다.
- **이전 `org.libreomi.app` 기록 이행**: `org.weft.app`은 Android에서 별도 앱으로 설치됩니다. 기존 앱에서 JSON v1 백업을 내보낸 뒤 새 Weft 앱에서 가져오세요.
- 노트, MCP, 서버, 빌드의 문제는 각 매뉴얼 끝에 있습니다. 실기기 점검 절차는
  [`docs/09-device-verification.md`](docs/09-device-verification.md)입니다.

## 문서 지도

**매뉴얼**: [빌드·실행·테스트](docs/manual/build.md) · [macOS 앱](docs/manual/macos.md) · [자체 서버](docs/manual/server.md) ·
[Markdown 노트](docs/manual/notes.md) · [AI 도구 연결(MCP)](docs/manual/mcp.md)

| 계획과 요구사항 | 내용 |
|------|------|
| [`SUMMARY.ko.md`](SUMMARY.ko.md) | 지금의 결정, 남은 일, 소유자가 할 일 |
| [`docs/12-native-rewrite-plan.md`](docs/12-native-rewrite-plan.md) | 재작성의 요구, 수용 기준, 작업 상태(RW-nn) |
| [`docs/15-feature-expansion-plan.md`](docs/15-feature-expansion-plan.md) | 새 기능의 요구, 수용 기준, 작업 상태(FX-nn) |
| [`docs/16-operations-ux-plan.md`](docs/16-operations-ux-plan.md) | 타임라인·대기열·다중 서버 Fallback·버튼 설정·온디바이스 전사 이원화 계획과 작업 상태(OP-nn) |
| [`docs/17-macos-desktop-plan.md`](docs/17-macos-desktop-plan.md) | Weft 리브랜딩·확장 이벤트 아키텍처·macOS(GPUI) 앱·보안 모드·회의 전사·캘린더·다화자 계획(DT-nn) |
| [`docs/19-polish-and-audit-loop-plan.md`](docs/19-polish-and-audit-loop-plan.md) | 전 플랫폼 완성도 보완 및 최소 3회 재귀적 검수·개선 루프 계획(PL-nn) |
| [`docs/20-ux-parity-models-timestamp-plan.md`](docs/20-ux-parity-models-timestamp-plan.md) | 타임스탬프·장치 영속화·권장 모델(Gemma/Cohere)·모바일 UX 정합 및 3회 재귀 검수(UX-nn) |
| [`docs/21-parity-settings-audio-fold-plan.md`](docs/21-parity-settings-audio-fold-plan.md) | 설정 계층 분리·클라우드(OpenCode Go)·오디오 버그·Galaxy Fold·플랫폼 동등화·위젯 소스 및 3회 재귀 검수(PF-nn) |
| [`docs/22-widgets-omi-fold-acp-search-plan.md`](docs/22-widgets-omi-fold-acp-search-plan.md) | 3종 위젯·Omi 버튼 소스 분리·Fold 연속성/Live 재설계·macOS ACP/메모리·권한/캘린더/검색 및 3회 재귀 검수(WF-nn) |
| [`docs/23-ondevice-model-switching-plan.md`](docs/23-ondevice-model-switching-plan.md) | macOS·Android 온디바이스 전사/요약 모델 교체·실행 배선 및 3회 재귀 검수(OM-nn) |
| [`docs/24-unified-ondevice-models-diarization-plan.md`](docs/24-unified-ondevice-models-diarization-plan.md) | 6대 전사·3대 추론·공용 화자 구분(`pyannote`) 온디바이스 확장 및 유형별/모델 하위 설정 UI 개편(UM-nn) |
| [`docs/25-corporate-tls-system-certs-plan.md`](docs/25-corporate-tls-system-certs-plan.md) | 폐쇄망·Zscaler 시스템 인증서(TLS) 대응 및 3회 재귀 검수(TLS-nn) |

| 스펙 (동작 계약) | 내용 |
|------|------|
| [`storage`](docs/specs/storage.md), [`rebranding`](docs/specs/rebranding.md), [`timeline-events`](docs/specs/timeline-events.md) | 저장소·대기열·JSON v1, Weft 리브랜딩 이행, 수집원·타임라인 |
| [`processing-backends`](docs/specs/processing-backends.md) | 전사·LLM 백엔드, 전송 정책, 온디바이스 모델 |
| [`meeting-session`](docs/specs/meeting-session.md), [`calendar-view`](docs/specs/calendar-view.md), [`diarization`](docs/specs/diarization.md), [`macos-audio-ble`](docs/specs/macos-audio-ble.md) | 수동 회의·마커·복사, 캘린더, 화자 분리, macOS 오디오·BLE |
| [`markdown-vault`](docs/specs/markdown-vault.md) | 대화 노트, 날짜 노트, 경로 틀 |
| [`device-status`](docs/specs/device-status.md), [`widget`](docs/specs/widget.md), [`button-actions`](docs/specs/button-actions.md) | 기기 상태의 값과 표시, 홈 화면 위젯, Omi 버튼 동작 매핑 |
| [`replacements`](docs/specs/replacements.md) | 전사 교정 사전, 원본 보존, 요약 제안, TinyASR 바이어싱 |
| [`mcp`](docs/specs/mcp.md) | 폰이 여는 읽기 전용 MCP 서버 |
| [`server-protocol`](docs/specs/server-protocol.md), [`server`](docs/specs/server.md) | 폰과 서버의 프로토콜, 서버와 관리 화면 |
| [`build-entrypoint`](docs/specs/build-entrypoint.md) | `build.sh` |
| [`rewrite-audit`](docs/specs/rewrite-audit.md), [`upstream-features`](docs/specs/upstream-features.md) | 조사 기록: 기존 구현 감사, 업스트림 기능 후보 |

| 설계와 작업 기준 | 내용 |
|------|------|
| [`AGENTS.md`](AGENTS.md), [`docs/08-dev-workflow.md`](docs/08-dev-workflow.md) | 작업 규칙, 브랜치·커밋·병합·릴리스 |
| [`docs/03-architecture.md`](docs/03-architecture.md) | 코어, 바인딩, 앱, 서버의 구조와 경계 |
| [`docs/10-design-principles.md`](docs/10-design-principles.md) | 실행 구조, 기술 선택, 검증 계층 |
| [`docs/11-ui-guide.md`](docs/11-ui-guide.md), [`14-server-ui-guide.md`](docs/14-server-ui-guide.md), [`18-desktop-ui-guide.md`](docs/18-desktop-ui-guide.md) | 앱, 서버, macOS 데스크톱 화면 기준 |
| [`docs/04-android-platform-notes.md`](docs/04-android-platform-notes.md) | SDK 준비, 권한, 포그라운드 서비스, iOS 빌드 |
| [`docs/05-omi-ble-protocol.md`](docs/05-omi-ble-protocol.md) | Omi BLE GATT 레퍼런스 |
| [`docs/09-device-verification.md`](docs/09-device-verification.md) | 실기기 검증 런북 |
| [`docs/13-model-selection.md`](docs/13-model-selection.md) | 전사·LLM 모델과 업체의 선정과 측정 |

지운 Flutter 구현의 기록: [`docs/01-upstream-analysis.md`](docs/01-upstream-analysis.md)(업스트림 분석),
[`docs/02-tech-stack-decision.md`](docs/02-tech-stack-decision.md)(기술 선택, `docs/12`가 대체),
[`docs/03-architecture-flutter.md`](docs/03-architecture-flutter.md)(구조),
[`docs/06-roadmap.md`](docs/06-roadmap.md)(마일스톤과 열린 이슈), [`docs/07-backlog.ko.md`](docs/07-backlog.ko.md)(항목별 완료 기준)

## 기여

이슈와 PR은 한국어로 씁니다. 병합 전 검사는 로컬에서 합니다([`docs/08-dev-workflow.md`](docs/08-dev-workflow.md) §2).

## 출처와 라이선스

MIT 라이선스이며 업스트림 저작권 고지를 유지합니다([`LICENSE`](LICENSE)). 처음의 Flutter 코드는
[kbdevs/omibutfree](https://github.com/kbdevs/omibutfree)의 커밋 `98b912f4e46f03bcad818646b51c8f10f35563fe`에서
히스토리 없이 가져왔고, 이 해시가 출처 기록입니다.

Android 앱의 아이콘은 [Lucide](https://lucide.dev)입니다. ISC 라이선스이고 Feather에서 온 것은 MIT입니다. 고지는
[`lucide.txt`](apps/android/app/src/main/assets/licenses/lucide.txt)에 있고 APK에도 들어갑니다.
