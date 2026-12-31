# Weft 요약 (프로젝트 소유자용)

2027-01-01 기준입니다. 지금의 결정, 남은 일, 소유자만 할 수 있는 일을 모았습니다. 근거와 작업별 상태의 원본은
[재작성 계획](docs/12-native-rewrite-plan.md), [기능 확장 계획](docs/15-feature-expansion-plan.md),
[기록·대기열·처리 탄력성·버튼 설정 계획](docs/16-operations-ux-plan.md),
[Weft 리브랜딩·macOS 데스크톱·회의 전사·보안 모드·캘린더·다화자 계획](docs/17-macos-desktop-plan.md)이고, 다르면 그쪽이 맞습니다.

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
| 타임라인 시분초, 대기열 진행률·ETA, 다중 서버·Fallback, Omi 버튼 설정, 온디바이스 전사(`TinyASR` 1차) | OP-10–OP-60 | [`16`](docs/16-operations-ux-plan.md) §8 (`OP-52` `Cohere Nano`는 `sherpa-onnx` 승인 대기, 실기기 확인은 `09` §13) |
| Weft 리브랜딩·확장 아키텍처, macOS(GPUI) 앱, 3단계 전송 차단·요약 끄기, 회의 세션·복사, 캘린더 뷰, 다화자 분리, 시스템 메뉴·정보 페이지, 메뉴 막대·WidgetKit 위젯 | DT-01–DT-70 | [`17`](docs/17-macos-desktop-plan.md) §8 (코드 구현·빌드·설치 완료; 실기기 QA·평가셋 `DQ-1`/`DQ-2`·서명 팀 `DQ-6` 잔여) |

## 3. 소유자가 정하거나 알려 줄 것

| 질문 | 지금의 기본값 | ID |
|------|---------------|----|
| 데스크톱 클라이언트를 만드나 | **만들기로 결정(2026-12-31)**: Rust·GPUI 기반 macOS 앱([`17`](docs/17-macos-desktop-plan.md), `DT-nn`) | Q-1 / DD-1 |
| Google AI Ultra의 등급과 Claude 요금제 | 모름. 월간 크레딧이 달라집니다 | RW-03 |
| Omi의 펌웨어를 3.0.23 이상으로 올릴까 | 올리지 않음. 먼저 밀린 녹음을 모두 옮깁니다 | [`upstream-features`](docs/specs/upstream-features.md) C-3 |
| `sherpa-onnx`를 `v2.0.4` 이상으로 올릴까 (`Cohere Transcribe 2 Nano`, `OP-52`) | 정식 릴리스 대기(전용 이슈·소유자 승인 전까지 미변경) | [`16`](docs/16-operations-ux-plan.md) OQ-7 |

소유자만 할 수 있는 일: 앱에 API 키 넣기, Codex의 서버 전용 로그인, 릴리스 서명 키 보관
([`08`](docs/08-dev-workflow.md) §7.2), 폰과 Omi의 손 조작, 태그와 릴리스 요청.

열린 이슈는 실기기 확인이 남은 #11(폰 마이크)과 #13(기기 설정)뿐입니다.

## 4. 알아 둘 위험

- 제조사의 절전 기능이 녹음 서비스를 멈출 수 있습니다. 배터리 최적화에서 제외해야 합니다.
- 온디바이스 모델은 메모리를 많이 씁니다. 추론 중에 모자라면 앱이 꺼질 수 있습니다.
- 서명 키를 잃으면 설치된 앱을 업데이트할 수 없습니다.
- 펌웨어 3.0.23 이상은 실기기로 확인하지 않았습니다.
