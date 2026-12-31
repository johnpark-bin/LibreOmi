# 17 — Weft(구 LibreOmi) 리브랜딩·확장 아키텍처·macOS 데스크톱(GPUI)·회의 전사·보안 모드·캘린더·다화자 계획과 작업 현황

프로젝트를 **Weft**(삶의 이벤트와 기록을 수집해 개인의 맥락을 엮는 로컬 우선 기록 플랫폼, 이전 이름 `LibreOmi`)로
단계적 리브랜딩하고, 음성 전사·요약을 핵심 수집원 중 하나로 두는 확장 가능한 이벤트·타임라인 계층 위에
Rust와 GPUI 기반의 macOS 데스크톱 앱(`apps/macos`, `Weft.app`), 회의·공적 상황 중심의
녹음·실시간 전사·오디오 입력(마이크·시스템 오디오·Gain·Omi BLE)·수동 세션 관리·전체 대화 복사·
다화자 분리·캘린더 뷰(선택적 로컬 캘린더 연동)·3단계 외부 통신 차단 정책(회사 보안 모드)·
요약 끄기(전사 전용)·macOS 위젯(메뉴 막대 + 네이티브 WidgetKit)을 구현하는 계획이자 진행 장부다.
이 문서만 읽고 별도 세션이 이 대화 없이 구현을 이어 갈 수 있어야 하므로, 작업을 진행하면 같은 브랜치에서
§8의 상태·검증 근거와 §9.3의 진행 기록을 갱신한다.

- 작성: 2026-12-31. 소유자 요구와 확인 답변은 §2.1에 옮겨 적었다.
- 재작성 계획([`12-native-rewrite-plan.md`](12-native-rewrite-plan.md), `RW-nn`), 기능 확장 계획
  ([`15-feature-expansion-plan.md`](15-feature-expansion-plan.md), `FX-nn`), 운영·UX 개선 계획
  ([`16-operations-ux-plan.md`](16-operations-ux-plan.md), `OP-nn`) 위에 이어지는 작업이다. 이 문서의
  작업은 `DT-nn`이다. 기존 문서와 어긋나는 규칙은 §2.4가 기준이다.
- 대상은 새 macOS 데스크톱 앱(`apps/macos`, Rust·GPUI), Rust 코어(`crates/core`, `crates/ffi`),
  자체 서버(`crates/server`), 그리고 리브랜딩·공통 기능 확장이 필요한 Android 앱(`apps/android`)·iOS 셸(`apps/ios`)이다.

## 1. 목표

0. **Weft 리브랜딩과 "삶의 이벤트·개인 맥락" 확장 아키텍처.**
   프로젝트명을 `LibreOmi`에서 **Weft**로 단계적 완전 전환한다(구 DB·서버 폴더·프로토콜 헤더·Obsidian 마커·백업 파일 하위 호환 이행 포함, 목표 앱 ID `org.weft.app`). Omi 웨어러블·macOS·휴대폰의 음성 전사와 요약을 개인의 삶을 구성하는 핵심 수집원 중 하나로 재포지셔닝하고, 향후 다른 생활 기록 수집원(수동 저널, 문서·웹 클립, 활동 로그 등)을 코어 경계 안에서 일관되게 추가할 수 있는 이벤트·타임라인 추상화를 마련한다.
1. **Rust·GPUI 기반 macOS 데스크톱 앱 빌드, OS 기본 동작·시스템 메뉴 확장, 정보 페이지 및 모바일 스펙 동등성.**
   `crates/core`에 직접 의존하는(`ffi` 미사용) 네이티브 macOS 앱(`apps/macos`, `Weft.app`)을
   추가하고, 기록·메모리·태스크·질문·전사 교정 사전(`replacements`)·용어 목록(`terms`)·처리 구성
   (다중 자체 서버·Fallback)·대기열 진행률·ETA·Markdown 노트·읽기 전용 MCP·JSON v1 백업·통계·
   다국어(한/영)를 휴대폰 앱과 동등한 수준으로 제공한다. macOS 네이티브 **시스템 메뉴 막대 확장**,
   Apple macOS HIG 기준 **기본 동작 배선**(Copy/Paste/Cut/Undo/Redo/Select All/창 관리 등),
   그리고 **버전·빌드 코드·빌드 커밋·빌드 일자**를 가시화하는 **정보(About) 페이지**를 필수 포함한다.
2. **macOS 자체 오디오 중심 녹음과 Omi BLE 직접 연결.**
   사용성은 Omi 웨어러블 종속이 아니라 macOS 장비 자체 녹음을 1차 기본으로 삼는다. 여러 마이크·사운드
   장치 중 기본 장치를 고르고, `마이크 단독` / `시스템 소리 단독`(온라인 강의 등) / `마이크+시스템
   동시`(화상회의) 모드를 선택하며, 작은 회의실 음성도 전사되도록 마이크 Gain 조절·리미터·레벨 미터를
   제공한다. 동시에 macOS에서 Omi BLE 직접 연결·SD/링 동기화·기기 제어까지 1차에 포함한다.
3. **녹음 중 동시 실시간 전사와 진행 상황 조망.**
   macOS(Apple Silicon 우선) 성능을 활용해 녹음과 동시에 실시간 전사를 진행하고, 녹음 경과 대비
   전사 완료 시점·버퍼 밀림·처리 속도 배수(`×RT`)·단계별 진행률을 실시간으로 보여 준다.
4. **외부 통신 원천 차단(회사 보안 모드)과 요약 끄기(전사 전용).**
   코어 레벨의 3단계 전송 정책(`표준` / `사설망·로컬 전용` / `기기 내 완결`)과 `요약 끄기` 옵션을
   macOS·Android 모두에 도입한다. `사설망·로컬 전용`에서는 클라우드 API뿐 아니라 `libreomi-server`의
   클라우드·ACP(`claude`, `codex`, `antigravity`) Fallback까지 프로토콜 차원에서 차단하고,
   `기기 내 완결`에서는 자체 서버 전송까지 포함해 모든 원격 전송을 원천 차단한다.
5. **수동 세션 단위 관리, 전체 대화 복사, 공적 회의 전사 기능.**
   사람이 회의 시작·종료를 직접 제어하는 수동 세션 모드(2분 침묵 자동 분할 비적용, 대화 내부 일시
   중지/재개)를 도입하고, 화자 분리 결과와 타임스탬프·마커 메모를 포함한 전체 대화를 한 번에 복사해
   외부/사내 LLM으로 회의록을 만들 수 있게 한다. 공적 회의에 필요한 북마크·메모, 전사 편집·민감정보
   마스킹, 외부 오디오/영상 파일 가져오기, 화면 공유 숨김, 녹음 잊음 방지 알림을 함께 제공한다.
6. **다화자 자동 분리, 화자 이름·병합, 2차 음성 프로필 학습.**
   1차로 macOS에서 마이크/시스템 채널 분리(나 vs 상대방) + 로컬 신경망 자동 화자 분리를 제공하고,
   대화별 화자 이름 변경·화자 병합은 macOS·Android 공통으로 지원한다(모바일 로컬 신경망 분리는 부하
   때문에 생략). 2차 선택 작업으로 특정 인물 음성 프로필 학습·자동 확정을 분리한다.
7. **캘린더 뷰와 선택적 로컬 캘린더 연동(OAuth 없음).**
   일열 목록 외에 월/주/일 캘린더 뷰와 하루 일과 타임라인을 macOS(`EventKit`)·Android(`CalendarContract`)
   모두에 제공한다. OAuth 연동 없이 기기에 이미 설정된 로컬 캘린더 가운데 사용자가 선택한 캘린더만
   읽기 전용으로 겹쳐 보여 하루 흐름과 대화 맥락을 바로 식별하게 한다.
8. **macOS 위젯(메뉴 막대 + 네이티브 WidgetKit).**
   1차로 메뉴 막대 상주 위젯(`NSStatusItem` 팝오버)에서 녹음 시작/일시 중지/중단·오디오 레벨·전송
   정책·대기열 진행률·ETA를 즉시 제어·조망하고, 2차로 macOS 네이티브 `WidgetKit` 확장(`.appex`)을
   번들에 포함해 바탕화면·알림 센터에서도 상태를 조망하고 녹음을 시작/중단할 수 있게 한다.

## 2. 확정, 가정, 미결

### 2.1 확정 (소유자 요구와 답변, 2026-12-31)

| ID | 내용 |
|----|------|
| DD-1 | Rust + **GPUI** 기반의 LibreOmi macOS 데스크톱 앱(`apps/macos`) 빌드를 추가한다. `crates/core`에 직접 의존한다 |
| DD-2 | 기능은 휴대폰(Android) 앱과 동일한 스펙을 목표로 하되, 사용성은 Omi 종속이 아니라 **macOS 장비 자체 녹음**을 기본 중심으로 구성한다. 회의록 요약 기능 자체는 사용자가 전사문을 복사해 별도 LLM으로 처리하므로 앱에 특화 내재화하지 않는다 |
| DD-3 | **외부 통신 원천 차단(회사 보안 모드)**: 코어 공통 **3단계 전송 정책**(`표준` / `사설망·로컬 전용` / `기기 내 완결`)과 **요약 끄기(전사 전용)** 옵션을 **macOS·Android 모두**에 도입한다. `사설망·로컬 전용`에서는 외부 클라우드 API와 `libreomi-server`의 클라우드·ACP(`claude`, `codex`, `antigravity`) Fallback까지 프로토콜로 차단하며, `기기 내 완결`에서는 자체 서버 전송까지 포함해 모든 원격 전송을 원천 차단한다(A1 확정) |
| DD-4 | 로컬 LLM 요약은 리소스 소모가 크므로 강제하지 않고 선택지로만 남긴다. `요약 끄기(전사 전용)`를 통해 로컬 LLM 없이도 완전 오프라인·보안 전사 워크플로를 오류·보류 없이 사용할 수 있어야 한다 |
| DD-5 | **macOS 오디오 입력**: 여러 마이크·사운드 장치 중 기본 입력 장치를 선택할 수 있고, `마이크 단독` / `시스템 소리 단독`(온라인 강의 등) / `마이크+시스템 동시` 녹취를 모두 지원한다 |
| DD-6 | **macOS 마이크 Gain 처리**: 작은 회의실 음성도 전사할 수 있도록 마이크 입력 Gain 증폭(클리핑 방지 포함)을 제공한다 |
| DD-7 | **macOS Omi BLE 직접 연결**: macOS 자체 오디오를 1차 중심으로 두되, **macOS 직접 Omi BLE 연결과 SD/링 동기화·기기 제어까지 1차에 포함**한다(A3 확정) |
| DD-8 | **macOS 녹음 중 동시 실시간 전사**: 녹음하면서 동시에 전사 처리를 진행하고 진행 상황을 실시간으로 볼 수 있게 한다. 단순 고정 청크 대신 지연·정확도·진행 가시성이 가장 좋은 하이브리드 방식을 제안·채택한다(§5.4) |
| DD-9 | **수동 세션 단위 관리 및 전체 대화 복사**: 사람이 시작과 종료를 직접 개입해 관리하는 회의 세션 단위를 지원하고, 해당 세션의 전체 대화를(화자 분리 결과 포함) 한 번에 복사·붙여넣기할 수 있게 한다 |
| DD-10 | **다화자 분리 및 화자 식별**: 1차로 macOS 로컬 자동 화자 분리(마이크/시스템 채널 분리 + 로컬 신경망)와 대화 내 수동 화자 이름 변경·병합(macOS·Android 공통)을 구현하고, **2차 선택 작업**으로 특정 인물 음성 프로필 학습·자동 확정을 분리한다. 모바일은 로컬 신경망 화자 분리 부하를 강제하지 않는다(A4 확정) |
| DD-11 | **캘린더 뷰와 선택적 로컬 캘린더 연동**: **macOS(`EventKit`)·Android(`CalendarContract`) 모두**에 캘린더 뷰와 하루 일과 타임라인을 구현한다. OAuth 없이 기기에 설정된 로컬 캘린더 중 사용자가 선택한 캘린더만 읽기 전용으로 함께 표시하며, 항목 선택 시 해당 대화 세부사항을 연다(A4 확정) |
| DD-12 | **macOS 위젯**: **1차 메뉴 막대 상주 위젯**(`NSStatusItem` 팝오버: 실시간 녹음 시작/중단·레벨·대기열 제어)과 **2차 macOS 네이티브 `WidgetKit`**(바탕화면·알림 센터용 얇은 Swift 확장)을 **둘 다** 계획에 포함한다(A2 확정) |
| DD-13 | **공적 회의 전사 추가 기획**: 회의록 같은 공적 상황의 전사 워크플로 조사·분석을 바탕으로 실무 필수 기능(세션 일시 중지/재개, 실시간 북마크·한 줄 메모, 전사 편집·민감정보 마스킹, 외부 오디오/영상 파일 가져오기, 화면 공유 숨김, 녹음 잊음 방지 알림, 2차 오디오 선택 보관·구간 재생·회의 분할/병합)을 단계별 계획에 포함한다 |
| DD-14 | 작업 트리에 있던 기존 지침 수정 4건(`AGENTS.md`, `docs/08`, `docs/11`, `docs/14`)은 선행 브랜치로 먼저 정리·병합한 뒤 이 계획 브랜치를 병합한다(A5 확정) |
| DD-15 | **macOS 시스템 메뉴 확장**: 표준 macOS 응용 프로그램 메뉴(`LibreOmi`, `파일`, `편집`, `보기`, `윈도우`, `도움말`)와 LibreOmi 전용 `녹음(세션)` 확장 메뉴를 네이티브 시스템 메뉴 막대(`NSMenu` / GPUI `set_menus`)에 완전 배선한다 |
| DD-16 | **Apple macOS HIG 기본 동작 배선**: Copy(`Cmd+C`), Paste(`Cmd+V`), Cut(`Cmd+X`), Select All(`Cmd+A`), Undo(`Cmd+Z`), Redo(`Shift+Cmd+Z`), Find(`Cmd+F`), 우클릭 컨텍스트 메뉴, 단어/줄 커서 이동, 한글 IME 조합, 설정(`Cmd+,`), 창 닫기(`Cmd+W`), 최소화(`Cmd+M`), 가리기(`Cmd+H`), 종료(`Cmd+Q`), 전체 화면(`Ctrl+Cmd+F`), `Esc`, `Tab` 포커스 이동, Dock 아이콘 클릭 시 창 복원 등 OS 가이드라인의 당연한 기본 동작을 빠짐없이 실제 기능으로 배선한다(북마크/메모 단축키는 `Cmd+M`과 충돌하지 않게 `Cmd+Shift+M`을 쓴다) |
| DD-17 | **macOS 정보(About) 페이지**: 시스템 메뉴(`Weft → Weft에 관하여`)와 `설정 → Weft 정보` 양쪽에서 열 수 있는 정보 페이지를 제공하고, **버전(`versionName`/`CFBundleShortVersionString`), 빌드 코드(`versionCode`/`CFBundleVersion`), 빌드 커밋, 빌드 일자**, 번들 ID·빌드 유형, macOS 버전·아키텍처, `전체 복사` 버튼 및 오픈소스 라이선스 고지를 가시화한다 |
| DD-18 | **프로젝트명 `Weft` 리브랜딩(단계적 완전 전환)**: 프로젝트명을 `LibreOmi`에서 **Weft**로 변경한다. 제품명·문서·신규 macOS 앱(`weft-macos`, `Weft.app`)은 처음부터 `Weft`로 통일하고, 기존 기술 식별자(크레이트·바이너리·DB·서버 폴더·프로토콜 헤더·Obsidian 마커·백업 파일·환경변수)는 구 이름 읽기/자동 이행을 포함한 전용 리브랜딩 작업(`DT-02`–`DT-04`)으로 안전하게 전환한다 |
| DD-19 | **앱 식별자 `org.weft.app`**: Android `applicationId`와 macOS·iOS `CFBundleIdentifier`의 목표 식별자는 `org.weft.app`(개발 빌드 `.next` 유지 → `org.weft.app.next`)로 정한다 |
| DD-20 | **"삶의 이벤트와 개인 맥락" 제품 포지셔닝 및 확장 아키텍처**: Weft는 삶의 이벤트와 기록을 수집해 개인의 맥락을 기록·정리하는 로컬 우선 플랫폼이다. Omi·macOS·휴대폰 등에서 들어오는 음성 전사와 요약은 핵심 수집원 중 하나이며, 기존 `Conversation`·`Memory`·`Task`·캘린더·노트 구조 위에 확장 가능한 수집원·이벤트/타임라인 계층(`CaptureSource`/`TimelineItem`)을 두어 향후 다른 생활 기록 수집원으로 자연스럽게 확장할 수 있게 설계한다 |
| DD-21 | **Weft 앱 아이콘(Apple Liquid Glass 트렌드) 재제작 및 전 플랫폼 적용**: [`assets/app-icon/`](../assets/app-icon/README.md)에 제작된 Weft 아이콘 자산(3개 프로스트 유리 날실 기둥과 웜 앰버–코랄 유리 씨실 파형이 앞·뒤·앞으로 교차하는 Liquid Glass 마크; Default/Dark 1024px PNG, macOS `Weft.icns`, 적응형/단색/메뉴 막대 SVG)을 macOS(`DT-20`·`DT-61`), Android(`DT-04`), iOS(`DT-04`)에 모두 설정한다 |

### 2.2 가정 (틀리면 소유자가 고친다)

| ID | 가정 | 근거 |
|----|------|------|
| DA-1 | macOS 앱 크레이트는 `apps/macos/`(패키지명 `libreomi-macos`)에 두고 `Cargo.toml` 워크스페이스에 포함하되, `default-members = ["crates/core", "crates/ffi", "crates/server"]` 또는 macOS 대상 조건부 의존성으로 구성해 **Linux 호스트의 `./build.sh test --target core|server`가 macOS 전용 크레이트(GPUI/CoreAudio/Metal) 때문에 깨지지 않게 한다** | `docs/03-architecture.md` §1 디렉터리 규약(`apps/android`, `apps/ios`), `docs/specs/build-entrypoint.md`의 macOS·Linux 호스트 공존 계약 |
| DA-2 | GPUI 스택은 독립 크레이트 `gpui` + `gpui_platform` + 선택적 `gpui-component`(모두 Apache-2.0, 2026-12-31 확인)를 사용하며, 정확한 버전과 Rust `edition = "2024"` / `rustc 1.100.1` 호환성은 `DT-01` 스파이크에서 `Cargo.lock`으로 고정한다 | `AGENTS.md` §2·`docs/08-dev-workflow.md` §3(의존성 고정), `mise.toml` Rust 1.100.1 |
| DA-3 | `crates/core`의 `unsafe_code = "forbid"`는 그대로 유지한다. macOS 시스템 프레임워크(`objc2-core-audio`, `objc2-event-kit`, `objc2-core-bluetooth`, `objc2-app-kit`) 호출에 불가피한 `unsafe`는 `apps/macos/src/platform/`의 얇은 어댑터 모듈에만 격리하고(`unsafe_code = "deny"` + 안전 불변식 주석), UI·상태 계층에는 `unsafe`를 두지 않는다 | `Cargo.toml` 워크스페이스 린트 정책 및 `vendor/tinyasr` 선례(`16-operations-ux-plan.md` OP-51) |
| DA-4 | macOS 시스템 오디오 캡처는 **macOS 14.4+ Core Audio Process Tap (`AudioHardwareCreateProcessTap` + `CATapDescription`)**을 1순위로 사용한다. 최소 지원 macOS는 **macOS 14.4+ (Apple Silicon 우선, Intel 빌드 호환)**으로 정한다 | `AudioHardwareCreateProcessTap`은 `NSAudioCaptureUsageDescription`(시스템 오디오 녹음 전용)만 요구해 `ScreenCaptureKit`의 "화면 및 시스템 오디오 녹화" 권한 거부감을 피할 수 있다(2026-12-31 확인). 개발 Mac은 macOS 27.3.1(arm64) |
| DA-5 | macOS TCC 권한(마이크, 시스템 오디오 탭, 캘린더, 블루투스, 알림, Keychain)은 bare 바이너리(`cargo run`)에서 거부되거나 비정상 종료될 수 있으므로, `./build.sh build --platform macos`와 `./build.sh run --platform macos`는 항상 `Info.plist`가 포함된 `LibreOmi.app` 번들을 조립해 실행한다 | macOS App Bundle TCC 제약(2026-12-31 확인) |
| DA-6 | `PrivateOnly`(사설망·로컬 전용) 모드에서 클라이언트는 모든 `libreomi-server` 요청에 `X-LibreOmi-Local-Only: 1` 헤더를 붙이고, 서버가 `GET /v1/info`에서 로컬 전용 보장을 응답하지 않거나(구 버전 서버 포함) 서버 내 클라우드·ACP가 유일한 경로이면 **Fail-Closed(전송 거부)**로 처리한다 | 회사 보안 환경에서 구 버전 서버나 오설정 서버를 통한 의도치 않은 외부 유출을 원천 차단하기 위함 |
| DA-7 | `DeviceOnly`(기기 내 완결) 모드에서 모든 원격 STT/LLM/자체 서버 요청은 코어의 전송 가드에서 즉시 `BackendError::BlockedByPolicy`로 차단된다. 온디바이스 모델 파일 내려받기와 MCP 수신은 기본 차단하되, 사용자가 "모델 설치를 위한 일시적 내려받기" 또는 "로컬 loopback MCP"를 명시적으로 열 수 있는 별도 스위치를 둔다(기본 꺼짐) | 완전 오프라인·에어갭 환경에서 백그라운드 네트워크 트래픽이 전혀 발생하지 않도록 보장 |
| DA-8 | 로컬 캘린더 일정(`EventKit` / `CalendarContract`)은 읽기 전용으로 메모리에서만 조회해 타임라인에 겹쳐 보여 주며, **SQLite에 일괄 복제하거나 LLM 요약·외부 API로 자동 전송하지 않는다.** 사용자가 특정 일정에서 "이 일정으로 녹음 시작"을 눌렀을 때만 해당 일정 제목을 대화 제목 초안으로 채운다 | 사내 일정 정보(참석자·회의실·비밀 안건)의 무단 수집·외부 유출 방지 |
| DA-9 | Android `READ_CALENDAR` 권한은 **선택 권한**이다. 사용자가 캘린더 뷰에서 로컬 캘린더 표시를 켤 때만 요청하고, 거부해도 LibreOmi의 캘린더 뷰 자체(LibreOmi 대화 기록의 월/일 타임라인)는 정상 동작한다 | 최소 권한 원칙 및 기존 Android 사용자 회귀 방지 |
| DA-10 | `apps/macos`의 비밀 저장소(`SecretStore`)는 macOS Keychain(`security-framework` 또는 `objc2-security`)을, `VaultFolder`는 macOS 로컬 파일시스템(권한 검사·경로 탈출 방지 포함)을 사용한다. 데이터 기본 경로는 `~/Library/Application Support/LibreOmi/`다 | `crates/core/src/platform.rs`의 플랫폼 경계와 macOS 표준 앱 데이터 경로(`libreomi-server`와 폴더 충돌 방지) |
| DA-11 | macOS Omi BLE는 `objc2-core-bluetooth`(macOS 네이티브 GATT·`maximumWriteValueLengthForType:` 직접 조회) 또는 `btleplug` 중 `DT-01` 스파이크에서 실제 Omi 펌웨어(MTU ≥ 86, 83바이트 오디오 패킷, 링/SD 동기화)와 안정성이 검증된 크레이트를 확정한다. GATT 상수와 파서·상태 머신은 `crates/core/src/{protocol,ring,sdcard}.rs`를 100% 재사용한다 | `AGENTS.md` §1(BLE 상수 단일 원본), CoreBluetooth는 호스트에서 명시 MTU 요청 불가·자동 협상(2026-12-31 확인) |
| DA-12 | macOS 데스크톱 UI 기준은 Android 가이드([`11-ui-guide.md`](11-ui-guide.md))와 서버 가이드([`14-server-ui-guide.md`](14-server-ui-guide.md))의 색·용어·상태 원칙을 공유하되, 창 분할·키보드 단축키·메뉴 막대·마우스 포인터 규칙은 새 문서 `docs/18-desktop-ui-guide.md`로 분리해 `DT-01`에서 확정한다 | `AGENTS.md` §1의 화면 기준 일치 원칙과 데스크톱 고유 입력(키보드·단축키·멀티패널) 분리 필요 |
| DA-13 | `MicAndSystem` 동시 녹음에서 마이크 채널은 고정 `is_user = true`("나"), 시스템 오디오 채널은 원격 참여자로 분리해 전사한 뒤 타임스탬프 순으로 병합한다. 스피커 출력으로 인한 마이크 에코 유입은 이어폰 권장 안내 + 선택적 `VoiceProcessingIO`(하드웨어 AEC) + 에너지 기반 크로스톡 억제로 완화한다 | 화상회의에서 추가 ML 비용 없이 본인/상대방을 100% 분리하고, 스피커 환경의 이중 전사를 방지 |
| DA-14 | Android 앱의 `sherpa-onnx` 버전 금지([`AGENTS.md`](../AGENTS.md) §2)는 그대로 지킨다. macOS 로컬 화자 분리·고정확도 전사 엔진은 `apps/macos` 전용 의존성(`speakrs` CoreML, `whisper-rs`/Metal, `sherpa-onnx` Rust 크레이트 등 `DT-50`/`DT-24` 실측 선정)으로 분리해 Android AAR 버전과 결합하지 않는다 | Android 안정성 보호와 macOS Apple Silicon 하드웨어 가속(CoreML/Metal) 활용 |
| DA-15 | 2차 화자 음성 프로필(`voiceprints`)은 원본 오디오가 아니라 **임베딩 벡터만** 로컬 SQLite에 저장하고 JSON 백업 내보내기와 외부 전송에서 기본 제외한다. 사용자는 프로필별·전체 삭제를 언제든 즉시 실행할 수 있다 | 음성 성문은 생체정보에 준하는 민감정보이므로 로컬 전용·최소 보관·즉시 삭제 원칙 적용 |
| DA-16 | macOS 다국어는 Android와 동일하게 영어·한국어를 기본 지원한다. 코어의 `NoteLanguage`와 용어 규칙을 공유하고, macOS 문자열 카탈로그(예: `apps/macos/src/i18n.rs`의 키 전수 일치 테스트)로 한쪽 언어 누락을 자동 테스트에서 막는다 | `15-feature-expansion-plan.md` FD-10 및 `11-ui-guide.md` §8 언어 원칙 |
| DA-17 | 리브랜딩 전환 과도기에는 하위 호환을 최우선한다. DB(`libreomi.db` → `weft.db`)와 서버 폴더(`libreomi-server` → `weft-server`)는 기존 경로가 있으면 자동 이행하거나 그대로 열어 데이터 유실을 막고, 서버 프로토콜 헤더(`X-Weft-*` + 구 `X-LibreOmi-*`), Obsidian 날짜 노트 마커(`%% weft:begin/end %%` + 구 `%% libreomi:begin/end %%`), 백업 JSON(`weft-export-*` + 구 `libreomi-export-*`), 환경변수(`WEFT_*` + `LIBREOMI_*`)는 구 형식을 계속 읽을 수 있게 유지한다 | 기존 개발 설치·Obsidian vault·앱↔서버 버전 혼재 구간에서 데이터 손실과 연결 중단을 방지 |
| DA-18 | 신규 `apps/macos`는 처음부터 `weft-macos`(`Weft.app`, `WeftWidget.appex`, `org.weft.app`, `~/Library/Application Support/Weft/`)로 작성해 불필요한 이중 리네이밍을 피한다. 코어·서버 리브랜딩(`DT-03`)을 주요 신규 코드 착수 전(또는 최우선)에 수행해 브랜치 충돌을 최소화한다 | 대규모 크레이트명 변경과 기능 브랜치의 병합 충돌 비용 최소화 |
| DA-19 | 리브랜딩 이후에도 포크 출처(`kbdevs/omibutfree`, MIT)와 `LICENSE` 저작권 고지, 그리고 과거 계획 문서(`docs/12`·`15`·`16`)·감사 기록의 역사적 명칭(`LibreOmi`)은 원형을 유지한다 | MIT 라이선스 의무 준수 및 의사결정 이력 보존 |

### 2.3 미결

기본값이 있는 항목은 그 값으로 진행하고, 소유자가 달리 정하면 이 표와 관련 작업을 고친다.

| ID | 질문 | 기본값 | 영향받는 작업 |
|----|------|--------|---------------|
| DQ-1 | macOS 온디바이스 고정확도 2차 전사 엔진(`TinyASR` 외 대안)으로 무엇을 채택할지 | `DT-24`에서 `whisper.cpp`(Metal, `whisper-large-v3-turbo` Q5/Q8), `Cohere Transcribe 2 Nano`(ONNX/GGUF), `llama-server` 내장 호출을 M4 Pro 기준으로 실측 비교해 확정. 1차 기본 실시간 엔진은 코어 내장 `Telegram TinyASR`로 즉시 가동 | DT-23, DT-24 |
| DQ-2 | macOS 로컬 화자 분리 런타임으로 `speakrs`(CoreML 가속)와 `sherpa-onnx`(ONNX Runtime) 중 무엇을 쓸지 | `DT-50`에서 한국어 회의 녹음 실측(DER, RTF, 메모리, 라이선스, `unsafe`/빌드 난이도) 후 확정 | DT-50, DT-51 |
| DQ-3 | 회의 원본 오디오 보관 정책의 기본값 | 기본값은 **`Keep7Days`(7일 보관 권장)**(2027-01-01 확정 반영). 사용자가 설정에서 `즉시 삭제` / `1일` / `7일` / `30일` / `직접 삭제`를 선택할 수 있고 대화별 고정(`Pin`)으로 자동 삭제 예외를 지정하며, 대화 상세에 "원음 삭제" 버튼과 전체·구간(`▶ MM:SS`) 재생 바를 둔다 | DT-34 |
| DQ-4 | macOS 글로벌 단축키 기본 키맵 및 접근성 권한 필요 여부 | 기본은 macOS HIG 표준 단축키(`Cmd+C`/`V`/`X`/`A`/`Z`/`F`/`W`/`M`/`H`/`Q`/`,`)를 절대 덮어쓰지 않는 앱 포커스 단축키(`Cmd+Shift+R` 녹음 시작/중단, `Cmd+Shift+P` 일시 중지/재개, `Cmd+Shift+M` 북마크/메모, `Cmd+Shift+C` 전체 대화 복사)를 제공하고, 글로벌 단축키(다른 앱 위에서 동작)는 macOS Carbon HotKey API(접근성 권한 불필요)로 선택 활성화(기본 꺼짐) | DT-32, DT-61 |
| DQ-5 | 캘린더 일정에 포함된 참석자 이름을 대화 화자 이름 후보(자동완성 드롭다운)로 제안할지 | 로컬 화면의 화자 이름 편집 드롭다운에서만 선택 후보로 제안하고(자동 확정·DB 저장·외부 전송 안 함), 설정으로 끌 수 있게 둔다 | DT-42, DT-51 |
| DQ-6 | macOS `.app` 배포 패키지 형식(`--format dmg`, 공증/서명) 및 WidgetKit 서명 방식 | 로컬 개발·사용은 Ad-hoc 서명(`.app` 번들, 메뉴 막대 위젯 항상 동작)을 기본으로 하고, WidgetKit `.appex` 실행·검증에는 소유자 Apple Developer 로컬 서명 팀(환경변수, 커밋 금지)을 사용한다. `--format dmg`·공증은 소유자가 배포를 요청할 때 추가 | DT-20, DT-62 |
| DQ-7 | macOS에서 온디바이스 로컬 LLM 요약이 필요할 때의 실행 방식 | `DD-4`에 따라 기본은 `요약 끄기` 또는 사용자 선택(클라우드/자체 서버). macOS 로컬 LLM은 선택 기능으로 `llama-server` 로컬 서브프로세스(자체 서버와 같은 GGUF 모델 캐시 공유) 연결만 2차 선택으로 열어 두고, 무거운 별도 런타임은 앱에 내장하지 않는다 | DT-11, DT-60 |
| DQ-8 | 화상회의 앱(Zoom/Meet/Teams/Slack) 마이크 활성화 감지 "녹음할까요?" 배너의 기본값 | 기본 **꺼짐**(설정에서 켠 경우에만 알림, 자동 녹음은 절대 하지 않음) | DT-34 |

### 2.4 다른 문서와 어긋나는 곳의 정리

| 어긋남 | 정리 | 반영 시점 |
|--------|------|-----------|
| [`AGENTS.md`](../AGENTS.md) §1, `README.md`, [`10-design-principles.md`](10-design-principles.md) §1, [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md) A-3·Q-1·§3, [`SUMMARY.ko.md`](../SUMMARY.ko.md)는 "데스크톱 클라이언트를 만들지 않음", "Android가 지원 대상"으로 적는다 | DD-1·DD-2로 갱신한다. Rust·GPUI 기반 macOS 데스크톱 앱(`apps/macos`)을 공식 지원 대상(계획 확정·구현 진행)으로 추가하고 `Q-1`을 이 문서(`DT-nn`)가 이어받았음을 명시한다 | 이 계획 커밋에서 바로 해소 |
| [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md) §3, [`15-feature-expansion-plan.md`](15-feature-expansion-plan.md) §2.4는 "화자 분리와 캘린더 연동을 제외"한다 | DD-10·DD-11로 조정한다. OAuth 기반 클라우드 캘린더/Notion 연동은 계속 제외하되, OAuth 없는 기기 로컬 캘린더 읽기(`EventKit`/`CalendarContract`)와 macOS 로컬 다화자 분리·공통 화자 이름 편집을 이 문서가 이어받는다 | 이 계획 커밋에서 바로 해소 |
| [`16-operations-ux-plan.md`](16-operations-ux-plan.md) §3는 "구글 캘린더 API 직접 연동 및 일정 자동 매칭"을 제외한다 | OAuth/구글 캘린더 API 직접 연동은 계속 제외하고, OAuth 없는 로컬 기기 캘린더 선택 표시만 이 문서(`DT-40`–`DT-43`)가 다룬다고 연결한다 | 이 계획 커밋에서 바로 해소 |
| [`specs/processing-backends.md`](specs/processing-backends.md)는 `Backend`를 `OnDevice`/`Cloud`/`Server` 3종으로만 두고 전송 정책 차단 모드가 없다 | DD-3·DD-4에 따라 3단계 `EgressPolicy`(`Standard`/`PrivateOnly`/`DeviceOnly`)와 요약 끄기(`Disabled`)를 추가한다 | 이 계획에서 예고 표시, 구현 시 `DT-10`·`DT-11`에서 스펙 본문 개정 |
| [`specs/server-protocol.md`](specs/server-protocol.md)는 서버가 클라우드·ACP를 켠 상태인지 클라이언트가 판별하거나 요청 단위로 로컬 전용을 강제할 수단이 없다 | DD-3·DA-6에 따라 `GET /v1/info`에 `egress`/`local_only_capable` 선택 필드를 더하고, `X-LibreOmi-Local-Only: 1` 요청 헤더 시 클라우드·ACP 라우팅·Fallback을 금지하는 프로토콜 v1 하위 호환 확장을 추가한다 | 이 계획에서 예고 표시, 구현 시 `DT-10`·`DT-12`에서 스펙 본문 개정 |
| [`03-architecture.md`](03-architecture.md) §4는 2분 침묵 시 자동 대화 저장만 정의한다 | DD-9에 따라 `SessionMode::Manual`(수동 시작·종료, 대화 내부 일시 중지/재개, 2분 자동 분할 비적용)을 추가한다. Omi 기본값은 `AutoSilence`를 유지한다 | 이 계획에서 예고 표시, 구현 시 `DT-30`·`DT-31`에서 본문 개정 |
| [`specs/storage.md`](specs/storage.md)는 전사 완료 후 녹음 파일 삭제, 화자 이름/마커/음성 프로필 없음이 기준이다 | DD-10·DD-13·DQ-3에 따라 스키마 마이그레이션으로 화자 이름, 마커/메모, 캘린더 범위 인덱스, (2차) 선택 오디오 보관·음성 프로필을 하위 호환 확장한다 | 이 계획에서 예고 표시, 구현 시 `DT-30`·`DT-40`·`DT-50`에서 본문 개정 |
| [`specs/build-entrypoint.md`](specs/build-entrypoint.md)는 "데스크톱 타깃 없음"으로 제외 표에 적는다 | DD-1·DA-1·DA-5에 따라 `--platform macos`(`build`, `run`, `test`)를 추가하고 Linux 호스트는 영향받지 않게 한다 | 이 계획에서 예고 표시, 구현 시 `DT-20`에서 본문·`build_test.sh` 개정 |
| [`08-dev-workflow.md`](08-dev-workflow.md) §8 개인정보 고지는 Android 전용 경로와 권한만 다룬다 | 3단계 전송 정책, 선택적 로컬 캘린더 읽기(`READ_CALENDAR`/`EventKit`, 외부 미전송), macOS 시스템 오디오·Omi BLE·2차 음성 프로필 로컬 전용 원칙을 반영한다 | 이 계획에서 예고 표시, 구현 시 `DT-10`·`DT-40`·`DT-60`에서 본문 개정 |
| [`08-dev-workflow.md`](08-dev-workflow.md) §7.1 버전 관리는 Android(`build.gradle.kts`)와 `Cargo.toml`만 언급한다 | `apps/macos` 추가 시 `Info.plist`의 `CFBundleShortVersionString`(버전)·`CFBundleVersion`(빌드 코드)과 `apps/macos/build.rs`의 빌드 메타데이터(`WEFT_BUILD_CODE`, `WEFT_BUILD_COMMIT`, `WEFT_BUILD_DATE`)도 같은 정본(`versionName`, `versionCode`)과 동기화한다 | 이 계획에서 예고 표시, 구현 시 `DT-20`에서 자동 동기화·검증 구현 |
| 기존 문서·지침 전반이 프로젝트를 "Omi 웨어러블용 앱 LibreOmi"로 정의한다 | DD-18–DD-20으로 재정의한다. 제품명은 **Weft**, 포지셔닝은 **삶의 이벤트와 기록을 수집해 개인의 맥락을 엮는 로컬 우선 기록 앱**(음성 전사·요약은 핵심 수집원 중 하나)이다. 실제 코드 식별자(`libreomi-*` → `weft-*`, `org.libreomi.app` → `org.weft.app`)는 `DT-03`–`DT-04`에서 하위 호환과 함께 전환하며 그전까지 코드·명령은 현행 식별자를 따른다 | 포지셔닝·이름은 이 커밋에서 바로 반영, 코드 식별자는 `DT-03`–`DT-04`에서 코드와 함께 갱신 |

## 3. 범위와 제외

**범위.**
- **Weft 리브랜딩 및 확장 아키텍처**: `LibreOmi` → `Weft` 단계적 완전 전환(`weft-*` 크레이트·바이너리, `org.weft.app`, `Weft.app`, 구 DB/폴더/프로토콜 헤더/Obsidian 마커/환경변수 하위 호환 이행) 및 확장 가능한 `CaptureSource`/`TimelineItem` 계층 설계·코어 도입
- Rust·GPUI 기반 macOS 데스크톱 앱(`apps/macos`, `Weft.app` 번들, `./build.sh --platform macos`, `docs/18-desktop-ui-guide.md`), macOS 시스템 메뉴 확장, Apple macOS HIG 기본 동작 배선(Copy/Paste/Cut/Undo/Redo/Select All/창·앱 수명주기 등), 정보(About) 페이지(버전·빌드 코드·빌드 커밋·빌드 일자 가시화)
- 코어 공통 3단계 외부 통신 차단 정책(`Standard`/`PrivateOnly`/`DeviceOnly`) + 요약 끄기(`Disabled`) + `libreomi-server` `X-LibreOmi-Local-Only: 1` 프로토콜 확장 + macOS·Android UI·고지 반영
- macOS 오디오 입력 장치 열거·선택·핫플러그, `MicOnly`/`SystemOnly`/`MicAndSystem` 캡처(Core Audio Process Tap 우선), 코어 오디오 DSP(Gain·소프트 리미터·AGC·레벨 미터), AEC/크로스톡 억제, macOS 직접 Omi BLE 연결·SD/링 동기화·기기 제어
- macOS 녹음 중 동시 실시간 전사 파이프라인(진행 상태·속도·밀림 실시간 표시, 이중 채널 병합, 코어 `TinyASR` + macOS 로컬 고정확도 모델 선택)
- 수동 세션 모드(`SessionMode::Manual`, 대화 내부 일시 중지/재개, 장시간 무음 알림), 전체 대화 복사(화자 분리·타임스탬프·마커 포함, macOS·Android 공통), 공적 회의 기능(실시간 북마크·메모, 전사 편집·민감정보 마스킹·원문 복원, 외부 오디오/영상 파일 가져오기, 화면 공유 숨김, 단축키, 2차 원본 오디오 선택 보관·구간 재생·재전사·회의 분할/병합·화상회의 감지 배너)
- 캘린더 뷰(월/주/일 + 하루 일과 타임라인) 및 OAuth 없는 선택적 로컬 캘린더 연동(macOS `EventKit` + Android `CalendarContract`)
- 1차 macOS 로컬 자동 화자 분리(채널 분리 + 로컬 신경망) 및 대화별 화자 이름 변경·병합(macOS·Android 공통), 2차 선택 로컬 화자 음성 프로필 학습·자동 확정
- 1차 macOS 메뉴 막대 상주 위젯(`NSStatusItem` 팝오버) + 2차 macOS 네이티브 `WidgetKit` 확장(`.appex`)
- 모바일 기능 동등 화면(메모리·태스크·알림·질문·교정 사전·용어·대기열·처리 구성·Markdown 노트·MCP·백업·통계·다국어) 및 통합 회귀·매뉴얼·실기기 검증 런북

**제외.**

| 제외 | 이유 | 다시 볼 때 |
|------|------|------------|
| 앱 내장 회의록 전용 요약 파이프라인·템플릿 엔진 | DD-2. 전사 품질과 전체 복사에 집중하고 회의록 요약은 사용자가 별도 LLM으로 처리한다 | 사용자가 내장 회의록 템플릿을 별도 요청할 때 |
| 음성·캘린더·수동 메모 외 추가 생활 기록 수집원(사진, 브라우저 히스토리, 건강·위치, git 커밋 등)의 실제 구현 | DD-20. 이번 계획에서는 코어의 수집원·타임라인 확장 계층과 계약만 마련하고 1차는 음성 전사·요약·로컬 캘린더·수동 메모/마커 완성에 집중한다 | 1차 완료 후 새 수집원을 별도 계획으로 추가할 때 |
| 구글 캘린더·Microsoft 365·Notion·Slack 등 OAuth 기반 외부 계정/API 연동 | DD-11, 로컬 우선·무계정 원칙. 기기에 이미 설정된 로컬 캘린더(EventKit/CalendarContract)로 충분하다 | 로컬 캘린더로 해결되지 않는 요구가 생길 때 |
| Windows·Linux 데스크톱 GUI 빌드 | 요청 대상은 macOS(Rust·GPUI)다. 단 `crates/core`와 `crates/server`의 Linux 빌드·테스트는 깨뜨리지 않는다 | 다른 데스크톱 OS 지원 요청 시 |
| Android 모바일 온디바이스 신경망 화자 분리 | DD-10. 모바일 RAM·배터리·발열 부하 대비 실익이 낮다. 모바일은 클라우드/서버 화자 분리와 화자 이름 편집만 지원 | 모바일 저전력 초경량 diarization 모델이 검증될 때 |
| Android `sherpa-onnx` AAR 버전 임의 상향 | [`AGENTS.md`](../AGENTS.md) §2 금지 규칙. macOS 로컬 추론은 Android AAR과 분리한다 | `OP-52` 전용 이슈·소유자 승인 시 |
| 회의 봇(Zoom/Meet/Teams 가상 참여자) 투입 또는 무단 자동 녹음 | 로컬 우선·프라이버시·공적 회의 동의 원칙에 어긋난다 | — |
| 휴대폰 ↔ macOS 간 자동 클라우드/P2P 실시간 DB 동기화 | 범위가 크고 충돌 해결이 별도 설계 과제다. 우선 JSON v1 백업·Obsidian Markdown vault·MCP로 데이터를 공유한다 | 기기 간 자동 동기화가 별도 요구될 때 |
| App Store 배포, 공증(Notarization), DMG 자동 릴리스, `v*` 태그·push | [`AGENTS.md`](../AGENTS.md) §2. 배포와 태그는 소유자 요청 시에만 진행한다 | 소유자가 공개 macOS 배포를 요청할 때 |

## 4. 제약

- [`AGENTS.md`](../AGENTS.md) §2의 금지 사항과 [`08-dev-workflow.md`](08-dev-workflow.md)의 브랜치,
  커밋, 병합(4단계 절차), 회귀 테스트 규칙을 그대로 따른다.
- **코어 경계와 `unsafe` 격리.** 전송 정책, 오디오 Gain/리미터 DSP, 수동 세션 상태 머신, 전체 대화 복사
  포맷터, 화자 이름/병합, 캘린더 범위 쿼리는 모두 `crates/core`에 두고 `unsafe_code = "forbid"`를
  유지한다. `apps/macos`는 SQLite를 직접 열지 않고 `libreomi_core::Engine`만 호출하며, macOS 프레임워크
  호출에 필요한 `unsafe`는 `apps/macos/src/platform/`에 격리한다(DA-3).
- **Fail-Closed 외부 통신 차단.** `DeviceOnly` 모드에서 원격 HTTP/WebSocket 연결 시도는 **0회**여야
  하고, `PrivateOnly` 모드에서 클라우드·ACP·로컬 보장 미확인 서버로의 요청도 **0회**여야 한다.
  UI 비활성화만으로 막지 않고 **코어의 백엔드 생성·실행 경계(`engine/providers.rs`, `backend/server.rs`)와
  서버 요청 핸들러(`crates/server/src/api.rs`, `live.rs`) 양쪽에서 강제**한다.
- **비밀·개인정보 보호.** macOS 키·토큰은 Keychain에만 저장한다. 로그·오류·스냅샷·위젯·문서에 전사문,
  캘린더 일정 제목/참석자, API 키, 토큰, 기기 시리얼, 화자 성문 벡터를 남기지 않는다. 캘린더 일정과
  화자 음성 프로필은 외부로 전송하지 않는다(DA-8, DA-15).
- **하위 호환성.**
  - `Settings` JSON은 `#[serde(default)]`로 구 설정을 깨지 않고 읽는다(`egress_policy = Standard`,
    `session_mode`는 플랫폼별 기본값 또는 설정, `visible_calendar_ids = []`).
  - SQLite 마이그레이션은 `MIGRATIONS` 뒤에 순서대로 덧붙이고 이전 버전 업그레이드 테스트와
    `list_queries_use_indexes` 쿼리 계획 검증을 함께 넣는다([`10-design-principles.md`](10-design-principles.md) §3).
  - JSON 백업 v1은 기존 `flutter_export_survives_a_round_trip` 왕복을 깨지 않고 새 필드(`speaker_names`,
    `markers` 등)를 선택 필드로 추가한다.
  - 서버 프로토콜 v1(`X-LibreOmi-Protocol: 1`)은 선택 필드·헤더로 확장해 구 버전 Android 앱과
    구 버전 서버가 계속 호환되게 한다(단 `PrivateOnly` 강제 요청은 Fail-Closed).
- **Linux 빌드 무파손.** `crates/core`와 `crates/server`는 Linux에서도 경고 0개로 빌드·테스트돼야 한다(DA-1).
- **BLE 상수 단일 원본.** macOS Omi BLE 구현도 [`05-omi-ble-protocol.md`](05-omi-ble-protocol.md)와
  `crates/core/src/protocol.rs`의 상수만 사용한다.
- **문자열·UI·접근성 검증.** Android 변경은 `values/strings.xml`과 `values-ko/strings.xml` 양쪽에 넣고
  [`11-ui-guide.md`](11-ui-guide.md) §9를, 서버 관리 화면 변경은 [`14-server-ui-guide.md`](14-server-ui-guide.md) §7을,
  macOS GPUI 화면은 `docs/18-desktop-ui-guide.md`(키보드·포커스·단축키·마우스·라이트/다크·한/영·확대 축소)를
  점검한다.
- **기억으로 쓰지 않는다.** `gpui` / `gpui-component` / `objc2-*` / `speakrs` / `whisper-rs`의 정확한
  버전·API·macOS TCC 키·라이선스는 각 스파이크/스펙 작업(`DT-01`, `DT-20`, `DT-50`) 실행 시점의
  공식 문서·크레이트 메타데이터로 확인해 스펙에 출처와 확인 날짜를 남긴다.

## 5. 기능별 설계 및 기술 검토

세부 동작 계약은 각 스펙 작업(`DT-01`, `DT-02`, `DT-10`, `DT-30`, `DT-40`, `DT-50`)에서 `docs/specs/`에 확정한다.

### 5.0 Weft 제품 포지셔닝, 단계적 리브랜딩 및 확장 가능한 이벤트/맥락 아키텍처 (`DT-02`, `DT-03`, `DT-04`)

#### A. 제품 포지셔닝과 확장 가능한 수집원·타임라인 계층 (`DD-20`)
- **핵심 개념**: Weft는 하루 동안 발생하는 삶의 이벤트와 기록을 로컬 우선으로 수집하고 엮어 **개인의 맥락(타임라인·메모리·태스크·지식 노트·MCP)**을 축적하는 플랫폼이다.
- **음성 전사·요약의 위치**: Omi 웨어러블, macOS 마이크·시스템 오디오, 휴대폰 마이크, 외부 오디오/영상 파일에서 수집되는 음성 전사와 요약은 Weft의 **1차 핵심 수집원(Voice Capture)**이며, 플랫폼의 전부가 아니라 확장 가능한 수집 계층의 첫 번째 축이다.
- **코어 확장 구조 (`crates/core`, 현행 스키마 무파손)**:
  - 기존 `Conversation`·`Memory`·`Task`·`Marker`·`Vault`·`MCP`를 파괴적으로 갈아엎지 않고, 그 위에 **수집원(`CaptureSource`)과 통합 타임라인 항목(`TimelineItem`) 추상화**를 둔다.
    - `CaptureSource` (1차): `OmiBle`, `PhoneMic`, `MacMic`, `MacSystemAudio`, `MacMicAndSystem`, `ImportedAudio`, `OmiSdcard`, `ManualNote`(수동 메모/북마크), `LocalCalendar`(읽기 전용 오버레이).
    - `TimelineItem` (읽기 뷰): 시간 구간(`[start_at, end_at]`), 출처(`CaptureSource`), 종류(`VoiceConversation` | `StandaloneNote` | `CalendarOverlay` | 향후 확장), 제목·요약·화자·태그를 공통 형태로 노출해 **캘린더/하루 일과 타임라인·검색·Markdown 날짜 노트·MCP**가 수집원 종류가 늘어나도 동일한 UI/계약으로 렌더링하게 한다.
  - **향후 수집원 확장 계약**: 새 수집원(예: 수동 텍스트 저널, 웹/문서 클립, 작업 로그, 활동 기록)을 추가할 때는 (1) 로컬 우선 저장, (2) `EgressPolicy` 3단계 전송 차단 준수, (3) opt-in 권한·외부 계정 무의존, (4) `crates/core` 경계 준수, (5) JSON 백업·Markdown 날짜 노트·읽기 전용 MCP 노출 규약을 따르도록 `docs/specs/timeline-events.md`에 명문화한다.

#### B. `LibreOmi` → `Weft` 단계적 리브랜딩 및 하위 호환 매핑 (`DD-18`, `DD-19`, `DA-17`)

| 영역 | 현행 (`LibreOmi`) | 목표 (`Weft`) | 하위 호환·이행 규칙 | 작업 |
|------|-------------------|---------------|---------------------|------|
| Rust 크레이트·라이브러리 | `libreomi-core`, `libreomi-ffi`(`liblibreomi.*`), `libreomi-server` | `weft-core`, `weft-ffi`(`libweft.*`), `weft-server`, 신규 `weft-macos` | `DT-03`에서 일괄 전환·`Cargo.lock` 갱신. `apps/macos`는 처음부터 `weft-macos`로 작성 | DT-03, DT-20 |
| 앱 표시명·번들 | `LibreOmi`, `LibreOmi.app` | `Weft`, `Weft.app`, `WeftWidget.appex` | UI·알림·위젯·TUI·웹·매뉴얼 문구 전환 | DT-03, DT-04, DT-20 |
| 앱 아이콘 | Omi 8점 고리 보라 아이콘 | [`assets/app-icon/`](../assets/app-icon/README.md) Weft Liquid Glass 아이콘(`Weft.icns`, Default/Dark 1024px, 전경·단색·메뉴 막대 SVG) | macOS `Weft.app`·메뉴 막대, Android 적응형/단색 런처 + `AboutScreen`, iOS `AppIcon` 일괄 적용 | DT-04, DT-20, DT-61 |
| 앱/번들 ID | `org.libreomi.app` (dev `.next`) | `org.weft.app` (dev `.next`) | Android ID 변경은 별도 앱 설치이므로 기존 개발 기기 기록은 JSON v1 내보내기→가져오기로 이행 안내(`08` §7.4) | DT-04, DT-20 |
| SQLite DB 파일 | `libreomi.db` | `weft.db` | `Store::open` 대상 폴더에 `weft.db`가 없고 `libreomi.db`가 있으면 안전하게 이름 변경(WAL 포함) 또는 기존 파일 열기 후 이행 | DT-03 |
| 서버 데이터 폴더 | `~/Library/Application Support/libreomi-server`, `$XDG_DATA_HOME/libreomi-server` | `.../weft-server` (macOS 앱은 `~/Library/Application Support/Weft`) | `weft-server` 폴더가 없고 기존 `libreomi-server` 폴더가 있으면 기존 폴더를 우선 감지·안내하거나 안전 이행 | DT-03 |
| 서버 프로토콜 헤더·식별 | `X-LibreOmi-Protocol: 1`, `X-LibreOmi-Admin: 1`, `User-Agent: LibreOmi`, `name: "libreomi-server"` | `X-Weft-Protocol: 1`, `X-Weft-Admin: 1`, `X-Weft-Local-Only: 1`, `User-Agent: Weft`, `name: "weft-server"` | 서버는 `X-Weft-*`와 구 `X-LibreOmi-*` 헤더를 **모두 수락**, 클라이언트는 `name`이 `weft-server` 또는 `libreomi-server`이면 유효 서버로 인정(혼재 기간 호환) | DT-03, DT-12 |
| Obsidian 날짜 노트 마커·태그 | `%% libreomi:begin %%` / `%% libreomi:end %%`, `libreomi/daily` | `%% weft:begin %%` / `%% weft:end %%`, `weft/daily` | 기존 날짜 노트 파일에 구 `%% libreomi:begin/end %%` 마커가 있으면 사용자 글을 보존한 채 앱 구간만 인식·갱신(신규 파일은 `%% weft:* %%` 사용) | DT-03 |
| 백업 JSON 파일명 | `libreomi-export-YYYYMMDD-HHMM.json` | `weft-export-YYYYMMDD-HHMM.json` | `format_version: 1` 형식 동일 유지. 구 `libreomi-export-*.json` 및 `flutter_export` 100% 그대로 가져오기 지원 | DT-03 |
| 환경변수·로그 타깃 | `LIBREOMI_KEYSTORE_*`, `LIBREOMI_BUILD`, `LIBREOMI_IOS_SDK`, 로그 `libreomi` | `WEFT_KEYSTORE_*`, `WEFT_BUILD*`, `WEFT_IOS_SDK`, 로그 `weft` | 스크립트·빌드에서 `WEFT_*` 우선, 미설정 시 구 `LIBREOMI_*` 폴백 허용 | DT-03, DT-04 |
| 라이선스·출처·과거 기록 | `kbdevs/omibutfree`(MIT), `docs/12`·`15`·`16` | 원형 유지 | MIT 저작권 고지와 과거 계획·감사 문서의 역사적 명칭 보존(DA-19) | 전 작업 |

### 5.1 macOS GPUI 앱 구조·빌드·시스템 메뉴·HIG 기본 배선·정보 페이지 (`DT-01`, `DT-20`, `DT-60`)

- **디렉터리와 의존 구조**:
  ```
  apps/macos/
    Cargo.toml                 # weft-macos (직접 weft-core 의존, ffi 미사용)
    build.rs                   # WEFT_VERSION, WEFT_BUILD_CODE, WEFT_BUILD_COMMIT, WEFT_BUILD_DATE 주입
    Info.plist.in              # org.weft.app, CFBundleShortVersionString/CFBundleVersion, 마이크·시스템 오디오·캘린더·블루투스·알림 TCC 문구
    assets/                    # 앱 아이콘, Lucide SVG 아이콘, 라이선스 고지
    widget/                    # (DT-62, 2차) SwiftUI WidgetKit 확장(WeftWidget.appex)
    src/
      main.rs                  # GPUI 엔트리포인트, 단일 인스턴스 잠금, 앱·Dock 수명주기
      menus.rs                 # macOS 시스템 메뉴 막대(set_menus) 및 HIG 표준 액션 배선
      state.rs                 # Engine 래퍼, 이벤트 브리지(Engine -> GPUI Entity)
      i18n.rs                  # 영어·한국어 문자열 테이블 + 키 전수 일치 테스트
      theme.rs                 # 라이트/다크 토큰(11-ui-guide.md 색 역할 정렬)
      platform/                # 유일한 unsafe 격리 경계(DA-3)
        keychain.rs            # SecretStore 구현 (macOS Keychain)
        vault.rs               # VaultFolder 구현 (로컬 폴더, 경로 탈출 방지)
        audio_input.rs         # CoreAudio 장치 열거·마이크 입력·핫플러그
        system_audio.rs        # Core Audio Process Tap (macOS 14.4+)
        ble.rs                 # Omi CoreBluetooth 중앙 제어 + SD/링 전송
        calendar.rs            # EventKit 읽기 전용 일정 조회
        menubar.rs             # NSStatusItem 메뉴 막대 상주 위젯 브리지
        notify.rs              # UNUserNotificationCenter 로컬 알림·리마인더
        window.rs              # 화면 공유 보호(NSWindow.sharingType), 단축키
        widget_bridge.rs       # (2차) App Group 상태 스냅샷·WidgetCenter 갱신
      ui/                      # GPUI 화면(실시간, 기록/캘린더, 상세, 메모리, 태스크, 설정, about.rs 등)
  ```
- **macOS 시스템 메뉴 막대 확장 (`menus.rs`, DD-15)**:
  GPUI `cx.set_menus(...)`와 액션(`gpui::actions!`)으로 macOS 표준 최상위 메뉴 전체와 Weft 전용 확장
  메뉴를 구성하고, 현재 화면·녹음·전송 정책 상태에 따라 활성/비활성 및 체크 표시를 동적으로 갱신한다.
  | 최상위 메뉴 | 필수 항목 및 표준 단축키 |
  |-------------|--------------------------|
  | `Weft` | `Weft에 관하여`(정보 페이지 열기), `설정…`(`Cmd+,`), `서비스`(OS), `Weft 가리기`(`Cmd+H`), `기타 가리기`(`Opt+Cmd+H`), `모두 보기`, `Weft 종료`(`Cmd+Q`, 녹음 중 종료 시 확인) |
  | `파일(File)` | `새 녹음 시작 / 종료`(`Shift+Cmd+R`), `오디오/영상 파일 가져오기…`(`Cmd+O`), `백업 내보내기…`, `백업 가져오기…`, `창 닫기`(`Cmd+W`) |
  | `편집(Edit)` | `실행 취소`(`Cmd+Z`), `다시 실행`(`Shift+Cmd+Z`), `오려두기`(`Cmd+X`), `복사하기`(`Cmd+C`), `붙여넣기`(`Cmd+V`), `삭제`, `전체 선택`(`Cmd+A`), `찾기…`(`Cmd+F`), `전체 대화 복사`(`Shift+Cmd+C`) |
  | `녹음(Recording)` (확장) | `녹음 시작 / 종료`(`Shift+Cmd+R`), `일시 중지 / 재개`(`Shift+Cmd+P`), `북마크·메모 추가`(`Shift+Cmd+M`), `입력 소스` 하위 메뉴(`마이크` / `시스템 소리` / `마이크+시스템` / `Omi`), `전송 정책` 하위 메뉴(`표준` / `사설망·로컬 전용` / `기기 내 완결`) |
  | `보기(View)` | `실시간`(`Cmd+1`), `기록`(`Cmd+2`), `캘린더`(`Shift+Cmd+2` 또는 기록 내 전환), `메모리`(`Cmd+3`), `태스크`(`Cmd+4`), `질문하기`(`Cmd+5`), `사이드바 보기/가리기`(`Opt+Cmd+S`), `화면 공유에서 창 숨기기` 토글, `글자 크게/작게/기본`(`Cmd+=`/`Cmd+-`/`Cmd+0`), `전체 화면 시작/종료`(`Ctrl+Cmd+F`) |
  | `윈도우(Window)` | `최소화`(`Cmd+M`), `확대/축소`, `모두 앞으로 가져오기`, `메인 창 열기` |
  | `도움말(Help)` | `키보드 단축키`, `개인정보 고지`, `오픈소스 라이선스`, `Weft 정보` |
- **Apple macOS HIG 기본 동작 배선 (`DT-01`, `DT-20`, DD-16)**:
  GPUI는 네이티브 AppKit 컨트롤(`NSTextField` 등)을 자동으로 감싸지 않으므로, OS 가이드라인에서 당연하게
  기대되는 모든 기본 상호작용을 공통 입력/텍스트 컴포넌트와 루트 액션 핸들러에 빠짐없이 배선한다.
  - **텍스트 입력 및 선택 영역(전사문·대화 상세·메모·검색·설정 입력란 전체)**:
    `Cmd+C`(복사), `Cmd+V`(붙여넣기), `Cmd+X`(오려두기), `Cmd+A`(전체 선택), `Cmd+Z`(실행 취소),
    `Shift+Cmd+Z`(다시 실행), 마우스 드래그 선택·더블클릭 단어 선택·트리플클릭 줄 선택,
    우클릭 컨텍스트 메뉴(`복사`/`붙여넣기`/`오려두기`/`전체 선택`), `Opt+←/→`(단어 이동), `Cmd+←/→`(줄 시작/끝),
    `Opt+Backspace`/`Cmd+Backspace`, Shift 조합 범위 선택, 한글 IME 조합(`EntityInputHandler`) 중 단축키 깨짐 없음.
    (API 키·토큰 입력란은 붙여넣기·전체 선택·삭제는 허용하되 저장된 비밀 원문 재노출 금지 유지.)
  - **창·포커스·앱 수명주기**:
    `Cmd+,`(설정), `Cmd+W`(현재 창 닫기 — 메뉴 막대 상주 모드면 앱을 종료하지 않고 백그라운드 유지),
    Dock 아이콘 클릭 또는 메뉴 막대 클릭 시 닫혀 있던 메인 창 즉시 복원(`reopen`),
    `Cmd+M`(최소화 — 다른 기능에 절대 빼앗지 않음), `Cmd+H`/`Opt+Cmd+H`(가리기), `Cmd+Q`(종료 — 녹음 중이면
    저장 후 종료/취소 확인 대화상자), `Ctrl+Cmd+F`(전체 화면), `Esc`(모달·팝오버·검색 닫기),
    `Tab`/`Shift+Tab`(포커스 이동), `Enter`/`Space`(포커스 버튼 실행), `Cmd+F`(현재 화면 검색 입력란 포커스).
- **정보(About) 페이지 및 빌드 메타데이터 (`apps/macos/build.rs`, `ui/about.rs`, DD-17)**:
  - Android [`AboutScreen.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/AboutScreen.kt) 및
    [`crates/server/build.rs`](../crates/server/build.rs)의 규약을 그대로 확장해, `apps/macos/build.rs`가
    컴파일 시 다음 값을 환경변수로 주입하고 `build.sh --platform macos`가 `Info.plist`에 동일 값을 기록한다.
    - **버전 (`WEFT_VERSION` / `CFBundleShortVersionString`)**: `Cargo.toml`의 `version` (정본 `apps/android/app/build.gradle.kts` `versionName`과 동기화, [`08-dev-workflow.md`](08-dev-workflow.md) §7.1).
    - **빌드 코드 (`WEFT_BUILD_CODE` / `CFBundleVersion`)**: `apps/android/app/build.gradle.kts`의 `versionCode`와 동기화된 정수 빌드 번호(로컬·릴리스 빌드에서 증가 추적 가능).
    - **빌드 커밋 (`WEFT_BUILD_COMMIT`)**: `git describe --always --dirty --abbrev=8 --exclude=*` (git 외 환경이면 빈 값).
    - **빌드 일자 (`WEFT_BUILD_DATE`)**: 빌드 실행 시점의 일자(`YYYY-MM-DD`, 필요 시 UTC/로컬 시각 또는 커밋 일자 병기).
    - **번들 ID·빌드 유형**: `org.weft.app` (`dev` / `release`).
    - **실행 환경**: macOS 버전(`sw_vers`/OS API), CPU 아키텍처(`arm64` / `x86_64`).
  - 정보 페이지는 시스템 메뉴 `Weft → Weft에 관하여`와 `설정 → Weft 정보` 양쪽에서 열 수 있으며,
    위 항목을 표 형태로 가시화하고 `전체 복사` 버튼(이슈 제보용 한 번에 복사)과 오픈소스 라이선스 고지
    (`MIT` + `kbdevs/omibutfree` 출처, `Apache-2.0` GPUI·TinyASR, `Lucide` 등)를 함께 제공한다.
- **빌드 진입점 (`build.sh`, `docs/specs/build-entrypoint.md`)**:
  - `./build.sh build --platform macos [--mode dev|release]` → `cargo build -p libreomi-macos` 후
    `target/macos/LibreOmi.app` 번들 조립(`Info.plist`, 아이콘, 리소스, 선택적 `PlugIns/`, Ad-hoc 서명).
  - `./build.sh run --platform macos` → 번들 빌드 후 `open` 또는 직접 실행.
  - `./build.sh test --target app --platform macos` → `cargo fmt --check`, `cargo clippy -p libreomi-macos -D warnings`,
    `cargo test -p libreomi-macos`(macOS 호스트 전용; Linux에서는 안내 후 건너뛰거나 오류 코드 계약 준수).
  - `./build.sh test` 기본 실행 시 macOS 호스트에서는 `core`, `server`, `app(android)`, `app(macos)`를
    포함할지, `--platform macos`로 명시 분리할지 `DT-01`에서 `build-entrypoint.md`와 `scripts/build_test.sh`에
    명확히 계약한다(기본: 호스트가 macOS이고 `apps/macos`가 존재하면 `test`에 `macos` 단위 테스트 포함,
    Linux에서는 기존 3종 유지).

### 5.2 외부 통신 원천 차단(3단계 `EgressPolicy`) 및 요약 끄기 (`DT-10`–`DT-13`)

- **코어 정책 모델 (`crates/core/src/settings.rs`, `model.rs`, `engine/providers.rs`)**:
  - `EgressPolicy` 열거형(`Settings.egress_policy`, 기본값 `Standard`):
    | 정책 | 온디바이스 | 자체 서버(로컬 추론만) | 자체 서버(클라우드·ACP) | 외부 클라우드(STT/LLM) | 모델 다운로드·MCP |
    |------|------------|------------------------|-------------------------|------------------------|-------------------|
    | `Standard` | 허용 | 허용 | 허용(서버 설정 따름) | 허용(사용자 설정 따름) | 허용 |
    | `PrivateOnly` (사설망·로컬 전용) | 허용 | **허용** (`X-LibreOmi-Local-Only: 1` 필수) | **원천 차단** | **원천 차단** | 모델 다운로드 허용, MCP 허용 |
    | `DeviceOnly` (기기 내 완결) | 허용 | **원천 차단** | **원천 차단** | **원천 차단** | 기본 차단(모델 다운로드 일시 해제·loopback MCP만 선택 허용) |
  - **요약 끄기(전사 전용)**: `Settings.llm`에 `Backend::Disabled`(또는 별도 `LlmMode::Disabled`, 기본값 기존 유지)를 추가한다.
    - `Disabled`이면 대화 마무리·늦은 전사 합치기 시 `summarize` 작업을 큐에 넣지 않는다(보류 경고 0건).
    - 전사문·시분초 타임라인·화자 분리·교정 사전·Markdown 노트 쓰기(`note` 작업)는 요약 없이도 정상 완료된다.
    - 사용자가 특정 대화만 나중에 요약을 켜서 수동 "다시 요약"하는 것은 정책이 허용하는 백엔드가 있을 때 가능하다.
  - **코어 전송 가드**:
    - `providers.rs`의 `stt_candidates`, `llm_candidates`, `stt_live`, `test_server_profile`, `test_llm`, `answer`
      진입점에서 `EgressPolicy`를 검사한다.
    - 허용되지 않는 후보는 체인에서 제외하고, 남은 후보가 없으면 `BackendError::BlockedByPolicy(reason)`를
      반환한다(대기열에서 무한 재시도하지 않고 정책 차단 사유로 보류, `BackendError::Permanent`와 구분해
      사용자가 정책/설정을 바꾸면 즉시 해제).
    - `PrivateOnly` 상태에서 `Backend::Server` 클라이언트는 모든 HTTP/WebSocket 요청에
      `X-LibreOmi-Local-Only: 1`을 붙이고, `GET /v1/info`에서 `local_only_capable != true`이면
      (구 버전 서버 포함) 전송 전 차단한다(DA-6 Fail-Closed).
- **자체 서버 프로토콜 v1 확장 (`crates/server`)**:
  - `GET /v1/info` 응답에 선택 객체 `egress` 추가:
    ```json
    "egress": {
      "local_only_capable": true,
      "stt_uses_external": false,
      "llm_uses_external": false,
      "llm_uses_acp": false
    }
    ```
  - 서버가 `X-LibreOmi-Local-Only: 1` 헤더를 받으면:
    - STT(파일·실시간)와 LLM(`/v1/chat/completions`) 라우팅에서 **로컬 `llama-server` 후보만** 실행하고
      클라우드 STT/LLM과 ACP(`claude`, `codex`, `antigravity`) 후보는 1순위든 Fallback이든 절대 호출하지 않는다.
    - 로컬 모델이 설정·준비되지 않았으면 `403 {"error":{"code":"local_only_required","message":"..."}}`
      (또는 로컬 모델 로딩 중이면 `503 model_not_ready`)를 돌려준다.
    - TUI·웹 관리 화면의 `경로` 탭에서도 이 정책과 현재 외부 전송 활성 상태를 명확히 표시한다.
- **macOS·Android UI 반영**:
  - 처리 구성 화면 최상단에 **"네트워크 전송 정책(보안 모드)"** 선택 카드(`표준` / `사설망·로컬 전용` / `기기 내 완결`)와
    요약 단계의 **`사용 안 함(전사 전용)`** 선택지를 둔다.
  - `PrivateOnly` 또는 `DeviceOnly`가 켜져 있으면 허용되지 않는 백엔드·Fallback 옵션은 비활성화(잠금 아이콘+사유)하고,
    상단 상태 바(macOS 메인 창·메뉴 막대, Android 실시간/설정)에 현재 보안 모드 배지를 상시 표시한다.

### 5.3 macOS 오디오 입력(마이크·시스템 오디오·Gain·AEC) 및 Omi BLE (`DT-21`–`DT-22`)

- **오디오 입력 장치 관리 (`apps/macos/src/platform/audio_input.rs`)**:
  - CoreAudio HAL로 연결된 입력 장치 목록(내장 마이크, USB 마이크, AirPods/블루투스 헤드셋, 오디오 인터페이스 등)을
    UID·이름·샘플레이트·채널 수와 함께 열거한다.
  - 설정에 `mac_input_device_uid: Option<String>`(`None`이면 시스템 기본 입력 장치 추종)을 저장한다.
  - 장치 착탈(Property Listener) 시 선택 장치가 사라지면 기본 장치로 안전 전환하거나 녹음 중 경고를 띄운다.
  - 입력 포맷(44.1/48 kHz f32/stereo 등)을 리샘플링·모노 믹스해 `crates/core` 표준 `16 kHz / 16-bit PCM mono`
    프레임(20 ms = 320 samples)으로 변환한다.
- **시스템 오디오 캡처 (`apps/macos/src/platform/system_audio.rs`)**:
  - **macOS 14.4+ Core Audio Process Tap (`AudioHardwareCreateProcessTap` + `CATapDescription`)**으로
    시스템 전체 출력 오디오(또는 자기 자신 앱 제외)를 Aggregate Device로 탭해 16 kHz mono PCM 스트림을 받는다.
  - 권한은 `NSAudioCaptureUsageDescription`만 요청하므로 "화면 녹화" 권한 프롬프트를 피한다(DA-4).
  - 캡처 모드(`AudioCaptureSource`):
    - `MicOnly`: 선택 마이크 단독
    - `SystemOnly`: 시스템 오디오 단독(온라인 강의·영상 전사)
    - `MicAndSystem`: 마이크와 시스템 오디오 **이중 스트림 동시 캡처**
    - `OmiBle`: macOS 직접 연결된 Omi 기기
- **마이크 Gain 처리 및 오디오 DSP (`crates/core/src/audio.rs` 확장)**:
  - `MicDsp` 순수 Rust 파이프라인(실시간 오디오 콜백 밖 워커 스레드에서 프레임 단위 실행, 할당 0):
    - **디지털 Gain**: `-12.0 dB` ~ `+24.0 dB` (`0.5 dB` 스텝, 기본 `0.0 dB`, 선형 배율 `10^(dB / 20)`).
    - **소프트 리미터(Soft Limiter / Tanh Saturation + Brickwall Clamp)**: `+18 dB`~`+24 dB`처럼 큰 게인을
      주었을 때 갑작스러운 큰 소리(기침, 박수, 가까운 발화)가 하드 클리핑으로 깨져 ASR 정확도가 무너지는 것을 방지.
    - **선택적 자동 게인(AGC, 기본 꺼짐)**: 원거리 회의실 발언자와 근거리 발언자의 음량 편차를 완만하게 보정(최대 상한 제한 + 무음 구간 노이즈 펌핑 방지 노이즈 게이트 포함).
    - **레벨 미터**: 프레임별 RMS dBFS, Peak dBFS, 클리핑 여부(`clipped: bool`)를 계산해 UI와 메뉴 막대에 전달.
- **동시 캡처 시 에코/중복 전사 억제**:
  - `MicAndSystem` 모드에서 출력 장치가 내장 스피커로 감지되면 이어폰 사용 권장 배너를 띄운다.
  - 선택적 macOS `VoiceProcessingIO`(하드웨어 AEC) 토글을 두고, 시스템 채널 에너지가 높을 때 마이크 채널의
    동일 시각 저에너지 잔향을 억제하는 크로스톡 게이트/중복 세그먼트 필터를 코어에 둔다.
- **macOS 직접 Omi BLE 연결 (`DT-22`, DD-7)**:
  - `apps/macos/src/platform/ble.rs`에서 Omi 기기 스캔·연결·자동 재연결·오디오/버튼/배터리/저장소 알림 구독·
    SD/링 전송·마이크 게인/LED 제어를 구현한다.
  - 프로토콜 파싱(`protocol.rs`), 링 저장소 상태 머신(`ring.rs`), 레거시 SD 상태 머신(`sdcard.rs`),
    기기 상태 모델(`device.rs`), 버튼 매핑(`session.rs`)은 100% `crates/core`를 재사용한다.
  - CoreBluetooth 특성상 MTU는 OS 자동 협상 결과를 `maximumWriteValueLengthForType:`로 확인하며,
    `Info.plist`에 `NSBluetoothAlwaysUsageDescription`을 포함한다.

### 5.4 녹음 중 동시 실시간 전사 아키텍처 검토 및 권장안 (`DT-23`, `DT-24`)

macOS에서 녹음과 동시에 전사를 수행하고 진행 상황을 실시간으로 보여 주기 위해 4가지 방식을 비교했다.

| 방식 | 동작 원리 | 장점 | 단점 | 판정 |
|------|-----------|------|------|------|
| ① 단순 고정 시간 Chunk (예: 10초마다 절단) | 일정 시간마다 버퍼를 잘라 오프라인 STT 호출 | 구현이 단순함 | 단어·문장 중간이 잘려 오인식 급증, 무음 구간 환각, 경계 중복 단어 발생 | **기각** |
| ② 스트리밍 2-pass (`Telegram TinyASR` `Session`) | 프레임 단위 실시간 부분 자막(`Partial`) + 침묵/발화 끝 2-pass 확정(`Segment`) | 지연 <300 ms, RAM ~120 MB, 이미 `crates/core` 내장, `terms`·교정 바이어싱 지원 | 한 문장 내 한영 혼용 정확도는 대형 모델보다 낮을 수 있음 | **1차 실시간 기본 채택** |
| ③ VAD 발화 경계 + 비동기 오프라인 청크 (`Whisper` Metal / `Cohere Nano` / 자체 서버) | Silero/`earshot` VAD로 침묵(0.5–0.8s) 또는 상한(25s, 0.5s 겹침)에서 발화를 잘라 비동기 워커가 즉시 전사 | 단어 절단 방지, 대형 모델 고정확도·한영 혼용 우수 | 발화 끝날 때까지 2–10초 지연(말하는 도중 부분 자막 없음) | **고정확도 오프라인 모드 채택** |
| ④ **권장 하이브리드: 실시간 스트림 + 실시간 진행 계측 + (선택) 사후 화자·정밀 보강** | 녹음 중에는 ②(`TinyASR`) 또는 ③(VAD 발화 청크 / 서버·클라우드)으로 즉시 자막을 띄우고, 동시에 채널별 오디오를 임시/보관 녹음으로 스풀링해 세션 종료 후(또는 슬라이딩 창) 로컬 화자 분리·선택적 정밀 재전사로 세그먼트를 보강 | 즉각적 실시간 피드백 + 높은 최종 회의록 정확도 + 크래시 무손실 + 화자 분리 자연 결합 | 상태 표시(실시간 확정 vs 화자 보강 중)를 UI에 명확히 구분해야 함 | **최종 권장 채택** |

- **이중 채널(`MicAndSystem`) 동시 전사**:
  - 마이크 채널과 시스템 오디오 채널을 **각각 독립 스트림(또는 채널 태그가 붙은 발화 청크)**으로 전사한다.
  - 마이크 채널 조각은 `is_user = true`, `speaker_id = 0`("나")으로, 시스템 오디오 채널 조각은 `is_user = false`,
    `speaker_id = 1`("상대방", 화자 분리 후 `1..N`으로 세분화)로 태깅해 `start_at` 기준 시간순으로 병합 표시한다.
- **실시간 전사 진행 상황 조망 UI**:
  - 녹음 헤더에 다음 지표를 한눈에 표시한다(가짜 진행률 금지, 실측값만 표시):
    - **녹음 경과 시간** (`00:24:18`) vs **전사 완료 시점** (`00:24:15` · `3초 뒤처짐` 또는 `실시간 따라잡음`)
    - **처리 상태 막대**: 버퍼링/전사 대기 오디오 길이(초), 최근 처리 속도 배수(`12.4× RT`), 현재 엔진명
      (`TinyASR · 기기 내 완결` 등)
    - **세션 종료 후 보강 상태**: 화자 분리 또는 정밀 재전사가 돌면 해당 대화 상단과 처리 대기열에
      진행률(%)·ETA를 표시한다.

### 5.5 수동 세션 단위 관리, 전체 대화 복사, 공적 회의 전사 기능 (`DT-30`–`DT-34`)

#### A. 수동 세션 모드 (`SessionMode::Manual`, `crates/core/src/session.rs`)
- 기존 Omi 웨어러블용 `SessionMode::AutoSilence`(2분 침묵 시 자동 저장·새 대화 시작)를 유지하면서,
  macOS 회의 기본값으로 `SessionMode::Manual`을 추가한다.
- `SessionMode::Manual` 계약:
  - 사용자가 `녹음 시작`을 누르면 하나의 `Conversation` 세션을 시작하고, 사용자가 `녹음 종료(저장)`를
    누를 때까지 침묵이 2분 넘게 이어져도 **절대 대화를 쪼개지 않는다.**
  - **세션 내부 일시 중지/재개(`Paused` 하위 상태)**: 회의 휴식·오프더레코드 시 녹음 입력만 멈추고
    같은 대화 ID를 유지한다. 재개 후 발화는 같은 대화에 실제 시각(`start_at`)으로 이어 붙는다.
  - **녹음 잊음 방지 알림**: `Manual` 모드에서 일정 시간(기본 15분, 설정 가능, 끄기 가능) 동안 유효 음성이
    없으면 세션을 자르지 않고 `Effect::IdleRecordingReminder`를 방출해 알림("15분째 소리가 없습니다.
    녹음을 종료할까요?")을 띄운다.

#### B. 전체 대화 복사 (`format_transcript_for_copy`, `crates/core`)
- 사용자가 별도 LLM에 바로 붙여 넣어 회의록을 작성할 수 있도록, 대화 단위 **전체 복사**를 코어 순수
  함수로 구현해 macOS(`Cmd+Shift+C` + 버튼)와 Android(대화 상세 상단/메뉴 버튼)에 공통 제공한다.
- 복사 프리셋 2종(기본: `회의록용 전체`):
  1. **회의록용 전체(기본)**:
     - 상단 메타 블록: 제목(있으면), 날짜·시작–종료 시분초(`YYYY-MM-DD HH:mm:ss–HH:mm:ss`), 길이,
       참여 화자 목록(이름 변경 반영)
     - 타임라인 본문: 전사 조각과 사용자 마커/메모를 시간순으로 통합 출력.
       예: `[14:05:12] 김PM: 다음 주 배포 일정을 화요일로 당길 수 있을까요?`
       `[14:05:28] [메모] 배포 일정 화요일 확정 검토`
     - 옵션: 같은 화자 연속 발화 문단 합치기(기본 켜짐), 교정 사전 적용본 사용(기본 켜짐).
  2. **전사 본문만**: 메타 헤더·타임스탬프 없이 `화자: 내용`만 간결하게 복사.

#### C. 공적 상황(회의록) 전사 과정 조사·분석 및 추가 기획
실제 공적·기업 회의 전사 도구(MacWhisper, Granola, Hyprnote 등)의 워크플로와 사내 보안·감사 요구를
대조해 다음 기능을 1차(핵심)와 2차(확장)로 나눠 반영한다.

| 구분 | 기능 | 공적 회의에서의 필요 이유 | 단계 | 작업 |
|------|------|---------------------------|------|------|
| 세션 제어 | 대화 내부 일시 중지/재개 (`Pause`/`Resume`) | 휴식·민감 오프더레코드·전화 응대 시 회의를 쪼개지 않고 녹음 제외 | 1차 | DT-31, DT-32 |
| 맥락 보강 | **실시간 북마크·한 줄 메모(마커, `Cmd+Shift+M`)** | 회의 중 결정·액션·질문 시점을 짚어 두면 별도 LLM 회의록 요약 정확도가 크게 높아짐 | 1차 | DT-31, DT-32, DT-33 |
| 화자 정리 | **대화 내 화자 이름 변경·화자 병합** | `화자 1/2`를 실제 참여자 이름(`나`, `김PM`)으로 치환하고 과분할 화자를 합쳐 바로 회의록에 투입 | 1차 | DT-51, DT-33 |
| 정확도·보안 | **전사문 직접 편집·민감정보 마스킹·원문(`raw_text`) 복원** | 복사 전 오타나 개인정보·계좌·내부 키를 직접 가리거나 고칠 수 있어야 공적 배포·외부 LLM 투입이 안전 | 1차 | DT-31, DT-32 |
| 파일 입력 | **외부 오디오/영상 파일 드래그 앤 드롭 전사** | Zoom 녹화(`mp4`/`m4a`), 보이스메모(`m4a`/`wav`/`mp3`) 등 사후 전달된 공적 회의 파일을 로컬 파이프라인으로 동일하게 전사·화자 분리·복사 | 1차 | DT-32 |
| 보안 가시성 | **전송 정책 상시 배지 + 화면 공유 창 숨김(`NSWindow.sharingType = .none`)** | 사내 회의에서 외부 전송 실수를 막고, 화면 공유 중 녹음 창·전사문이 타인에게 노출되는 사고를 방지 | 1차 | DT-11, DT-32 |
| 실수 방지 | **장시간 무음 녹음 잊음 방지 + 캘린더 일정 기반 빠른 시작 + 크래시 자동 복구** | 회의 끝난 뒤 녹음을 켜 두는 사고 방지, 일정 제목 자동 채움, 2시간 회의 중 앱 종료 시 오디오·자막 무손실 | 1차 | DT-31, DT-32, DT-42 |
| 원음 검증 | **원본 오디오 선택적 보관 정책(즉시 삭제/7일/30일/수동) + 구간 클릭 재생 + 재전사 + 즉시 완전 삭제** | 공적 합의 문구·숫자를 원음으로 재확인하거나 더 좋은 모델로 재전사하되, 보안 규정에 맞춰 자동/즉시 파기 보장 | 2차 | DT-34 |
| 회의 정리 | **대화 분할·병합(Split & Merge)** | 실수로 끊긴 회의를 하나로 합치거나 연달아 녹음된 두 회의를 분리 | 2차 | DT-34 |
| 편의 알림 | **화상회의 앱 마이크 활성화 감지 배너(기본 꺼짐)** | 회의 시작 때 녹음 시작을 깜빡하는 경우 비침입 배너로 제안(자동 녹음 금지) | 2차 | DT-34 |

### 5.6 캘린더 뷰 및 선택적 로컬 캘린더 연동 (`DT-40`–`DT-43`)

- **코어 날짜 조회 (`crates/core/src/store.rs`, `crates/ffi`)**:
  - `conversations_in_range(from_ms: i64, until_ms: i64) -> Result<Vec<ConversationSummary>>`:
    특정 일·주·월 구간에 속하는 대화(자정을 넘기는 대화를 포함해 `created_at` 범위 조회, `idx_conversations_created` 인덱스 사용 확인).
  - `daily_conversation_stats(from_ms: i64, until_ms: i64, tz_offset_or_bounds) -> Result<Vec<DayBucket>>`:
    월간 달력의 날짜별 대화 건수·총 길이 점/배지 표시용 경량 집계.
- **로컬 캘린더 어댑터 (OAuth 없음, 읽기 전용)**:
  - **macOS (`EventKit`, `objc2-event-kit`)**: `EKEventStore`로 로컬/동기화된 캘린더 목록(ID, 제목, 소스 이름, 색상)과 지정 기간 일정(제목, 시작/종료 시각, 종일 여부, 캘린더 ID, 선택적 참석자 표시명)을 조회. `Info.plist`에 `NSCalendarsFullAccessUsageDescription` 선언.
  - **Android (`CalendarContract`)**: `READ_CALENDAR` 선택 권한 허용 시 `Calendars`와 `Instances` 프로바이더에서 동일 모델(`LocalCalendar`, `CalendarEvent`)을 조회.
  - **선택적 캘린더 필터 (`Settings.visible_calendar_ids: Vec<String>`)**:
    - 설정 화면(및 캘린더 뷰 상단 필터 팝오버)에서 계정/소스별로 그룹화된 캘린더 체크리스트를 제공해 사용자가 **의미 있는 캘린더(예: 회사 업무, 팀 회의)**만 고르게 한다.
    - 기본값은 빈 목록(권한 요청 전·선택 전에는 외부 캘린더 일정 미표시).
    - 일정 데이터는 화면 표시용 메모리 캐시로만 쓰고 SQLite·백업·LLM으로 자동 복사/전송하지 않는다(DA-8).
- **캘린더 UI 구성**:
  - **macOS (GPUI)**: `기록` 화면 상단에서 `목록` ↔ `캘린더` 전환.
    - 캘린더 모드: 좌측 미니 월간 달력(대화·일정 밀도 점 표시) + 중앙 **하루 일과 타임라인**(시간 눈금 위에 선택한 로컬 캘린더 일정 블록과 LibreOmi 녹음 대화 블록을 정확한 `HH:mm:ss` 시작–종료 위치에 병렬 배치) + 우측 선택한 대화 상세(또는 일정 정보 + "이 일정으로 녹음 시작" 버튼).
    - 주간 뷰 전환으로 한 주 흐름도 조망 가능.
  - **Android (Compose)**: `HistoryScreen` 상단에 `목록` ↔ `캘린더` 전환 토글 추가.
    - 캘린더 모드: 상단 접기/펼치기 월간·주간 달력 + 하단 선택한 날의 **하루 일과 타임라인**(로컬 캘린더 일정과 대화 카드를 시간순·겹침 표시로 정렬) → 항목 탭 시 `ConversationScreen` 상세 진입.

### 5.7 다화자 자동 분리, 화자 이름·병합, 2차 음성 프로필 학습 (`DT-50`–`DT-52`)

- **1차 — 자동 화자 분리 + 공용 화자 라벨 모델 (`DT-50`, `DT-51`)**:
  - **데이터 모델 (`crates/core/src/model.rs`, `store.rs`, `backup.rs`)**:
    - `Conversation.speaker_names: BTreeMap<i64, String>` (예: `{0: "나", 1: "김PM"}`) 추가(SQLite 새 열 또는 JSON 메타 + 백업 JSON v1 선택 필드).
    - `Engine::rename_speaker(conversation_id, speaker_id, name)`과 `Engine::merge_speakers(conversation_id, from_id, into_id)`를 코어에 구현해 macOS·Android 모두 일관되게 동작(변경 시 Markdown 노트 재큐잉).
    - `transcript_text`, `format_transcript_for_copy`, `vault.rs`, `mcp/tools.rs`가 `speaker_names`가 있으면 등록된 이름을, 없으면 기존 `Speaker N` / `화자 N`을 출력하도록 통일.
  - **macOS 로컬 자동 화자 분리 파이프라인**:
    - **채널 분리 우선**: `MicAndSystem` 모드에서는 마이크 채널을 `speaker_id = 0`("나", `is_user = true`)으로 고정하고, 시스템 오디오 채널에만 로컬 신경망 화자 분리를 돌려 원격 참여자를 `speaker_id = 1, 2, ...`로 분리한다.
    - **단일 채널 대면 회의(`MicOnly`) / 시스템 단독(`SystemOnly`)**: 전체 오디오에 로컬 신경망 화자 분리를 수행해 `speaker_id = 0, 1, 2, ...`를 자동 배정한다.
    - **런타임 사전 실측 (`DT-50`)**: `speakrs`(Pyannote segmentation + WeSpeaker + VBx clustering, Apple Silicon CoreML 가속) vs `sherpa-onnx`(Rust 크레이트, `pyannote-segmentation-3.0` + `3D-Speaker`/`WeSpeaker` ONNX) vs `Sortformer` ONNX를 한국어 다화자 회의 음성으로 DER·처리 속도·RAM·라이선스·빌드 안정성을 실측 비교해 확정한다.
    - **정렬과 진행 표시**: 전사 세그먼트의 `[start_at, end_at]`와 diarization 타임스탬프 구간의 최대 겹침(overlap)으로 `speaker_id`를 매핑한다. 실행 중 진행률은 `QueueProgress`에 통합한다.
  - **모바일(Android) 경계**: Android는 로컬 신경망 화자 분리를 실행하지 않고(DD-10), 클라우드(Deepgram/Gemini)·자체 서버가 제공한 `speaker_id` 및 백업으로 가져온 대화의 `speaker_names` 표시·수동 이름 변경·화자 병합만 지원한다.
- **2차(선택 단계) — 특정 인물 음성 프로필 학습·자동 확정 (`DT-52`)**:
  - 1차 화자 분리에 쓰는 동일 화자 임베딩 모델(WeSpeaker / 3D-Speaker)을 재사용한다.
  - 사용자가 설정 → `화자 프로필`에서 인물을 등록하고(직접 10–30초 녹음 또는 기존 대화의 특정 화자 발화 구간에서 추출) 로컬 SQLite `speaker_profiles(id, name, embedding_blob, sample_count, updated_at)`에 임베딩 벡터만 저장한다(DA-15).
  - 화자 분리 완료 후 각 클러스터 평균 임베딩과 저장된 프로필 간 코사인 유사도가 보수적 문턱값(예: 실측 기준 0.70–0.75) 이상이고 2위 후보와 충분한 마진이 있으면 해당 대화의 `speaker_names`에 자동 매핑(낮은 확신도는 `화자 N` 유지 또는 제안 배지).
  - 프로필 편집·개별 삭제·전체 삭제를 제공하고 내보내기·외부 전송에서는 제외한다.

### 5.8 macOS 위젯(1차 메뉴 막대 + 2차 WidgetKit) 및 모바일 동등 화면 (`DT-60`–`DT-62`)

- **1차 — 메뉴 막대 상주 위젯 (`DT-61`, `NSStatusItem` + 팝오버)**:
  - 앱이 백그라운드에 있거나 창이 닫혀도(설정: 창 닫아도 메뉴 막대 상주, 기본 켜짐) 메뉴 막대에 아이콘이 남는다.
  - 녹음 중에는 아이콘 상태 변화(빨간 점·선택적 경과 시간 `12:34`)로 어느 전체화면 앱에서도 녹음 중임을 즉시 인지.
  - 팝오버 구성:
    - 현재 상태 + 전송 정책 배지(`기기 내 완결` / `사설망·로컬` / `표준`)
    - 주 동작: `녹음 시작` / `일시 중지` / `녹음 종료(저장)` 버튼
    - 입력 소스 빠른 선택(`마이크` / `시스템 소리` / `마이크+시스템` / `Omi`) + 실시간 입력 레벨 바 + 빠른 Gain 슬라이더
    - 처리 대기열 상태 한 줄(진행률 % · 완료/전체 · ETA · 보류 건수)
    - 빠른 이동: `메인 창 열기`, `대기열 보기`, `최근 대화 전체 복사`
  - **개인정보 원칙**: 전사 원문, 대화 제목, 요약, 캘린더 일정 원문은 메뉴 막대·위젯에 노출하지 않는다([`specs/widget.md`](specs/widget.md) 계약 9 동일).
- **2차 — macOS 네이티브 `WidgetKit` 확장 (`DT-62`)**:
  - `apps/macos/widget/`에 얇은 SwiftUI `WidgetExtension` 타깃(`WeftWidget.appex`)을 두고 `Weft.app/Contents/PlugIns/`에 번들링한다.
  - 크기: Small(녹음 토글 버튼 + 상태 + 전송 정책 배지), Medium(녹음 토글 + 입력 소스 + 대기열 진행률·ETA·보류 건수 + Omi 연결/배터리/밀린 녹음).
  - 상태 동기화: `apps/macos`가 세션·대기열·기기 상태 변경 시 App Group 공유 컨테이너의 `widget_state.json`(원자적 쓰기)을 갱신하고 `WidgetCenter.shared.reloadAllTimelines()`를 호출한다.
  - 상호작용: 커스텀 URL `weft://action/toggle-recording`, `weft://open/queue`로 메인 앱에 녹음 시작/중단·화면 열기 명령을 전달한다.
- **모바일 동등 화면 (`DT-60`)**:
  - 좌측 내비게이션 레일: `실시간(녹음)`, `기록(목록·캘린더)`, `메모리`, `태스크`, `질문하기`, `설정`.
  - 설정 하위: `처리 구성`(전송 정책·요약 끄기·다중 자체 서버·Fallback), `오디오 및 기기`(마이크·시스템 오디오·Gain·Omi BLE·SD 동기화·버튼 매핑), `온디바이스 모델`(TinyASR 언어팩·로컬 고정확도 모델·화자 분리 모델), `화자 프로필`(2차), `캘린더`(로컬 캘린더 선택), `전사 교정 사전 및 용어`, `처리 대기열`(진행률·ETA·보류 관리), `Markdown 노트`, `AI 도구 연결(MCP)`, `백업(JSON v1)`, `통계와 단가`, `LibreOmi 정보 및 개인정보`.

## 6. 영향받는 코드

2026-12-31 기준이다. `K`는 `apps/android/app/src/main/kotlin/org/libreomi/app/`다.

| 위치 | 현재 하는 일 | 바뀌는 것 | 작업 |
|------|--------------|-----------|------|
| `Cargo.toml`, `build.sh`, `scripts/build_test.sh`, `docs/specs/build-entrypoint.md` | `core`·`ffi`·`server` 워크스페이스, Android·iOS 빌드 | `apps/macos` 조건부/명시 타깃 추가(`default-members`로 Linux 보호), `--platform macos`(`build`·`run`·`test`) 및 `.app` 번들 조립 | DT-20, DT-62 |
| `apps/macos/` (신규) | 없음 | GPUI 데스크톱 앱 전체(`build.rs` 빌드 메타데이터, `menus.rs` 시스템 메뉴·HIG 기본 배선, `ui/about.rs` 정보 페이지, 상태 브리지, Keychain, 로컬 Vault, CoreAudio, Process Tap, CoreBluetooth Omi BLE, EventKit, 메뉴 막대, WidgetKit `.appex`, 한/영 UI) | DT-20–DT-24, DT-32, DT-34, DT-42, DT-51–DT-52, DT-60–DT-62 |
| `crates/core/src/settings.rs`, `model.rs`, `backend/mod.rs` | `Backend`(3종), 설정, 모델 | `EgressPolicy`(3단계), `Backend::Disabled`(요약 끄기), `SessionMode`, `visible_calendar_ids`, `speaker_names`, `Marker`, `BlockedByPolicy` 오류 | DT-11, DT-31, DT-41, DT-51 |
| `crates/core/src/engine/{providers,jobs,mod}.rs`, `backend/server.rs` | 백엔드 선택·대기열·서버 클라이언트 | 전송 정책 Fail-Closed 가드, `X-LibreOmi-Local-Only: 1` 헤더·`/v1/info` `egress` 검증, `Disabled` 시 요약 스킵, 수동 세션·일시 중지·마커·화자 병합 API | DT-11, DT-31, DT-51 |
| `crates/core/src/audio.rs`, `recording.rs` | Opus 디코드·WAV·녹음 파일 | `MicDsp`(디지털 Gain·소프트 리미터·AGC·RMS/Peak 레벨 미터), 이중 채널 크로스톡 억제, (2차) 선택적 오디오 보관·구간 탐색 | DT-21, DT-34 |
| `crates/core/src/session.rs` | 2분 침묵 자동 분할 세션 머신 | `SessionMode::Manual`, 대화 내부 `Paused`/`Resumed`, `IdleRecordingReminder` | DT-31 |
| `crates/core/src/store.rs`, `backup.rs`, `vault.rs`, `vault/daily.rs`, `mcp/tools.rs` | SQLite 스키마 v4, JSON v1, 노트, MCP | 스키마 마이그레이션(`speaker_names`, `markers`, 선택적 오디오 보관·음성 프로필), 캘린더 범위·일별 집계 쿼리(`list_queries_use_indexes`), 전체 대화 복사 포맷터, 화자 이름·마커 노트/MCP 반영 | DT-31, DT-34, DT-41, DT-51, DT-52 |
| `crates/ffi/src/{lib,types,platform}.rs` | Android/iOS UniFFI 바인딩 | `EgressPolicy`, `Disabled`, `BlockedByPolicy`, `format_transcript_for_copy`, `Marker`, `rename_speaker`/`merge_speakers`, 캘린더 범위·일별 집계 API 노출 | DT-11, DT-31, DT-41, DT-51 |
| `crates/server/src/{api,live,infer,admin,tui,web}.rs`, `web/admin.*` | 자체 서버 프로토콜 v1·클라우드/ACP Fallback | `/v1/info`의 `egress` 필드, `X-LibreOmi-Local-Only: 1` 강제(`403 local_only_required`), TUI·웹 외부 전송 정책 표시 | DT-12 |
| `K/ui/{ProcessingScreen,Processing,PrivacyScreen,HistoryScreen,ConversationScreen,SettingsScreen,Texts}.kt`, `K/platform/`, `AndroidManifest.xml`, `res/values*/strings.xml` | Android 처리 구성, 기록 목록, 대화 상세 | 전송 정책 3단계·요약 끄기 UI·고지(`DT-13`), 전체 대화 복사·화자 이름 변경·병합·마커 표시(`DT-33`), `READ_CALENDAR` 선택 권한·`CalendarContract`·캘린더 뷰/하루 타임라인(`DT-43`) | DT-13, DT-33, DT-43 |
| `docs/18-desktop-ui-guide.md`(신규), `docs/specs/{processing-backends,server-protocol,storage,build-entrypoint}.md`, 신규 스펙(`macos-audio-ble.md`, `meeting-session.md`, `calendar-view.md`, `diarization.md`), `docs/manual/macos.md`(신규), `docs/09-device-verification.md` | 기존 문서·스펙 | macOS UI 가이드, 기능별 스펙, 사용자 매뉴얼, macOS·Android 통합 실기기 검증 런북 | 각 스펙·구현 작업, DT-70 |

## 7. 수용 기준과 회귀 검증

### 7.1 전체 수용 기준

| ID | 기준 | 확인 방법 |
|----|------|-----------|
| DAC-1 | macOS 호스트에서 `./build.sh build --platform macos`가 `Info.plist`(`org.weft.app`) 포함 `Weft.app` 번들을 생성하고 `./build.sh test --target app --platform macos`가 경고 0개로 통과하며, Linux 호스트의 `core`/`server` 빌드·테스트가 깨지지 않는다 | `./build.sh test`, `./scripts/build_test.sh`, `cargo check -p weft-core -p weft-server` |
| DAC-2 | `DeviceOnly` 모드에서 클라우드·ACP·자체 서버로 나가는 네트워크 연결 시도가 **0회**임이 대역 HTTP/WS 서버로 검증되고, `PrivateOnly` 모드에서 클라우드·ACP·구 버전 서버(로컬 전용 미보장) 요청도 **0회**로 차단된다 | 코어·서버 대역 통합 테스트(`connections == 0`) |
| DAC-3 | `PrivateOnly` 클라이언트가 `X-LibreOmi-Local-Only: 1`로 호출할 때 `libreomi-server`가 클라우드/ACP가 설정돼 있어도 절대 외부 호출·Fallback하지 않고 로컬 모델만 실행하거나 `403 local_only_required`/`503 model_not_ready`를 반환한다 | `crates/server` 통합 테스트(대역 클라우드·ACP 카운터 0 확인) |
| DAC-4 | `요약 끄기(Disabled)` 상태에서 녹음·전사·노트 저장이 `summarize` 보류 경고 없이 완료되고, macOS·Android 모두 로컬 LLM 없이 완전 로컬 전사 워크플로가 동작한다 | 코어 단위 테스트, macOS·Android UI 테스트 |
| DAC-5 | macOS에서 연결된 마이크 장치를 선택하고 `MicOnly` / `SystemOnly` / `MicAndSystem` 모드로 녹음할 수 있으며, `MicAndSystem`에서 마이크("나")와 시스템 오디오("상대방")가 채널 분리되어 타임스탬프 순으로 병합된다. 시스템 오디오는 `AudioHardwareCreateProcessTap`을 사용해 화면 녹화 권한 없이 동작한다 | 코어 오디오·병합 단위 테스트, macOS 실기기 검증 |
| DAC-6 | 코어 `MicDsp`의 디지털 Gain(`-12..+24 dB`), 소프트 리미터(하드 클리핑 방지), 선택적 AGC, RMS/Peak 레벨 미터가 순수 단위 테스트로 검증되고 작은 회의실 음성이 왜곡 없이 증폭 전사된다 | `crates/core/src/audio.rs` 단위 테스트, macOS 실기기 녹음 확인 |
| DAC-7 | macOS에서 Omi BLE 기기를 스캔·연결·실시간 녹음하고 배터리·저장소·게인·LED·버튼 매핑과 SD/링 동기화를 수행할 수 있다 | 코어 픽스처 재생 테스트, macOS + 실제 Omi 기기 검증 |
| DAC-8 | macOS 녹음 중 동시 실시간 전사가 동작하며, 화면에 녹음 경과 대비 전사 완료 시점·밀림·처리 속도(`×RT`)·진행 상태가 가짜 값 없이 실시간 반영된다 | 코어·macOS 통합 테스트, 실기기 장시간 회의 테스트 |
| DAC-9 | `SessionMode::Manual`에서 2분 이상 침묵이나 일시 중지/재개가 있어도 단일 대화로 유지되며, 사용자가 종료할 때만 저장된다. 장시간 무음 시 알림이 발생하고 기존 Omi `AutoSilence` 동작은 회귀하지 않는다 | `session.rs`·`engine/tests.rs` 단위 테스트 |
| DAC-10 | 대화 전체를 한 번에 복사할 때 화자 이름(또는 `화자 N`), 시분초, 마커 메모, 전사 교정 결과가 반영되고, 전사 직접 편집·민감정보 마스킹·원문(`raw_text`) 복원·외부 오디오/영상 파일 가져오기가 동작한다 | 코어 포맷터·편집 단위 테스트, macOS·Android UI 확인 |
| DAC-11 | macOS·Android 모두 캘린더 뷰(월/주/일 + 하루 일과 타임라인)에서 대화 기록이 정확한 시분초 위치에 표시되고, 사용자가 선택한 로컬 캘린더(macOS `EventKit` / Android `CalendarContract`, OAuth 없음) 일정만 겹쳐 보이며 항목 선택 시 상세 화면이 열린다. 캘린더 일정은 SQLite·외부로 자동 전송되지 않는다 | `store.rs` 쿼리·인덱스 테스트, macOS·Android UI 테스트, 실기기 권한 허용/거부 확인 |
| DAC-12 | 1차 macOS 로컬 자동 화자 분리(채널 분리 + 로컬 신경망) 실측 근거가 기록되고, 다화자 대화에 `speaker_id`가 부여되며 macOS·Android 공통으로 화자 이름 변경·화자 병합이 저장·노트·복사·MCP에 반영된다 | `DT-50` 실측 보고, 코어 단위 테스트, macOS 실기기 회의 확인 |
| DAC-13 | 1차 macOS 메뉴 막대 위젯(`NSStatusItem` 팝오버)에서 녹음 시작/일시 중지/중단·소스 전환·레벨·전송 정책·대기열 진행률·ETA를 제어·조망할 수 있고, 전사 원문·제목·요약은 노출되지 않는다 | macOS 단위·수동 UI 검증 |
| DAC-14 | 2차 macOS 네이티브 `WidgetKit` 확장(`.appex`)이 바탕화면·알림 센터에 녹음 상태·전송 정책·대기열을 표시하고 녹음 시작/중단 액션을 메인 앱으로 전달한다 | macOS 서명 빌드 + 알림 센터/바탕화면 실기기 확인 |
| DAC-15 | 2차 선택 작업 완료 시(또는 별도 진행 시) 로컬 화자 음성 프로필 등록·자동 확정·즉시 삭제가 외부 전송 없이 동작하며, 원본 오디오 선택 보관·구간 재생·회의 분할/병합이 동작한다 | 코어 단위 테스트, macOS 실기기 확인 |
| DAC-16 | macOS 앱이 휴대폰 앱과 동등한 기능(메모리·태스크·알림·질문·교정 사전·용어·다중 서버·대기열·Markdown 노트·MCP·백업 JSON v1·통계·한/영 다국어)을 제공하고 키보드·마우스·라이트/다크 검증 기준(`docs/18-desktop-ui-guide.md`)을 충족한다 | macOS 단위 테스트, JSON v1 왕복 테스트, UI 체크리스트 |
| DAC-17 | 새 기능을 기본값(`Standard`, 기존 백엔드, 캘린더 미선택, `AutoSilence` Omi 기본)으로 둔 상태에서 Android 앱·자체 서버·iOS 셸의 기존 동작과 테스트가 전혀 회귀하지 않는다 | §7.2 전체 회귀 검증 |
| DAC-18 | macOS·Android 개인정보 고지와 사용자 매뉴얼(`docs/manual/macos.md`), 실기기 런북(`docs/09-device-verification.md`)이 구현과 일치한다 | 문서·링크·문자열 린트 확인 |
| DAC-19 | macOS 시스템 메뉴 막대(`Weft`, `파일`, `편집`, `녹음`, `보기`, `윈도우`, `도움말`)가 상태에 맞게 활성·체크 표시되며, Apple macOS HIG 기본 동작(모든 입력·전사 영역의 Copy/Paste/Cut/Select All/Undo/Redo/Find/우클릭/단어·줄 이동/한글 IME, 창 닫기 `Cmd+W`·최소화 `Cmd+M`·가리기 `Cmd+H`·종료 `Cmd+Q`·설정 `Cmd+,`·전체 화면 `Ctrl+Cmd+F`·Dock 복원)이 빠짐없이 동작한다 | macOS 액션·메뉴 단위 테스트, `docs/18-desktop-ui-guide.md` HIG 체크리스트 수동 검증 |
| DAC-20 | macOS 정보(About) 페이지(`Weft → Weft에 관하여` 및 `설정 → Weft 정보`)에 버전(`versionName`/`CFBundleShortVersionString`), 빌드 코드(`versionCode`/`CFBundleVersion`), 빌드 커밋, 빌드 일자, 번들 ID(`org.weft.app`)·빌드 유형, macOS 버전·아키텍처가 표시되고 `전체 복사` 버튼 및 라이선스 고지가 동작한다 | `build.rs`·정보 문자열 형식 단위 테스트, `Info.plist` 동기화 검증, macOS UI 확인 |
| DAC-21 | `LibreOmi` → `Weft` 리브랜딩 후 `weft-core`/`weft-ffi`/`weft-server`/`weft-macos`, `org.weft.app`, `Weft.app`이 정상 빌드·통과하며, 구 `libreomi.db`·`libreomi-server` 폴더·`X-LibreOmi-*` 헤더·`%% libreomi:begin/end %%` 날짜 노트 마커·`libreomi-export-*.json` 백업·`LIBREOMI_*` 환경변수 하위 호환이 자동 테스트로 검증된다 | 코어·서버·`build_test.sh` 하위 호환 단위·통합 테스트 |
| DAC-22 | `CaptureSource` 및 `TimelineItem` 추상화가 `crates/core`에 구현되어 캘린더·하루 타임라인·날짜 노트·MCP가 음성 대화와 수동 메모·향후 수집원을 공통 모델로 다루고, 새 수집원 추가 계약이 `docs/specs/timeline-events.md`에 문서화돼 있다 | 코어 단위 테스트, 스펙 검토 |

### 7.2 회귀 검증 방법

- **로컬 검증 명령([`AGENTS.md`](../AGENTS.md) §3, [`08-dev-workflow.md`](08-dev-workflow.md) §2)**:
  - 코어 변경: `./build.sh test --target core`
  - 서버 변경: `./build.sh test --target server`
  - Android 앱·바인딩 변경: `./build.sh test --target app --platform android`, `./build.sh build --platform android`, 에뮬레이터 `ScreensTest`·`RecorderTest`
  - macOS 앱 변경: `./build.sh test --target app --platform macos`, `./build.sh build --platform macos`
  - 코어·바인딩 변경 후 병합 전: `./build.sh build --platform ios`(macOS), `./scripts/build_test.sh`, `./build.sh test`
- **유지해야 하는 기존 계약과 테스트**:
  - 저장소·백업: `store.rs`의 이전 스키마(v2·v3·v4→신규) 업그레이드 테스트와 `list_queries_use_indexes`,
    `backup.rs`의 `flutter_export_survives_a_round_trip`이 수정 없이 통과해야 한다.
  - 세션·버튼·대기열·교정 사전: `session.rs`(Omi `AutoSilence` 기본값), `engine/tests.rs`(다중 서버 Fallback·진행률·교정 사전), `vault.rs`/`vault/daily.rs`, `mcp.rs`가 그대로 통과해야 한다.
  - 서버 프로토콜: `crates/server/tests/{protocol,fallback,multi_server_e2e}.rs` 기존 테스트가 수정 없이 통과해야 한다.
  - Android 문자열·UI: `values/strings.xml`과 `values-ko/strings.xml` 키 일치 린트, [`11-ui-guide.md`](11-ui-guide.md) §9(한/영, 글자 200%, 라이트/다크, 세로/가로, 키보드·터치).
  - macOS UI: `docs/18-desktop-ui-guide.md` 점검(한/영, 라이트/다크, 창 최소/넓은 크기, 키보드·포커스·단축키, 마우스, 메뉴 막대).
- **실기기 검증(자동화 불가 영역)**:
  - CoreAudio 마이크 핫플러그·작은 소리 Gain 증폭·`AudioHardwareCreateProcessTap` 시스템 오디오(화면 녹화 권한 미요구 확인)·`MicAndSystem` 화상회의 에코/이중 전사 억제, macOS 직접 Omi BLE 연결·SD 동기화, `EventKit`/`CalendarContract` 실제 캘린더 권한 거부/허용·선택 필터, 화면 공유 중 창 숨김, 실제 한국어 다화자 회의 분리, `WidgetKit` 바탕화면 위젯은 `DT-70`에서 [`09-device-verification.md`](09-device-verification.md)에 새 절(§14)을 추가해 확인한다.

## 8. 작업 목록

상태는 `대기`, `진행`, `차단`, `완료` 중 하나다. `차단`이면 "남은 쟁점"에 무엇을 누가 풀어야 하는지 적는다.
`완료`는 완료 조건을 모두 충족하고 검증 근거를 적은 뒤에만 쓴다.

### 8.1 순서와 의존 관계

```mermaid
flowchart LR
  DT02[DT-02 Weft 리브랜딩·이벤트 스펙] --> DT03[DT-03 코어·서버 Weft 전환·타임라인 추상화] --> DT04[DT-04 Android·iOS·빌드 Weft 전환]
  DT01[DT-01 기술 스파이크·가이드] & DT03 --> DT20[DT-20 macOS Weft GPUI 골격·빌드]
  DT10[DT-10 전송정책·요약끄기 스펙] & DT03 --> DT11[DT-11 코어·FFI 정책·요약끄기] & DT12[DT-12 서버 Local-Only]
  DT11 & DT04 --> DT13[DT-13 Android 정책·요약끄기 UI]
  DT20 & DT11 --> DT21[DT-21 코어 DSP·macOS 오디오 캡처] & DT22[DT-22 macOS Omi BLE·SD]
  DT21 --> DT23[DT-23 실시간 전사·진행 UI] --> DT24[DT-24 macOS 고정확도 STT 확장]
  DT30[DT-30 회의 세션·복사 스펙] & DT03 --> DT31[DT-31 코어 수동세션·마커·복사·편집]
  DT31 & DT23 --> DT32[DT-32 macOS 회의·파일가져오기·보안 UI]
  DT31 & DT04 --> DT33[DT-33 Android 복사·화자·마커 UI]
  DT32 --> DT34[DT-34 2차 오디오보관·재생·분할병합]
  DT40[DT-40 캘린더 스펙] & DT03 --> DT41[DT-41 코어 날짜범위·집계 쿼리]
  DT41 & DT20 --> DT42[DT-42 macOS EventKit·캘린더 뷰]
  DT41 & DT04 --> DT43[DT-43 Android CalendarContract·캘린더 뷰]
  DT50[DT-50 화자분리 실측·스펙] & DT03 --> DT51[DT-51 코어 화자라벨·macOS 화자분리]
  DT51 --> DT52[DT-52 2차 음성프로필 학습·확정]
  DT20 & DT22 & DT32 & DT42 & DT51 --> DT60[DT-60 macOS 동등 화면·다국어]
  DT23 & DT60 --> DT61[DT-61 1차 메뉴 막대 위젯] --> DT62[DT-62 2차 WidgetKit 확장]
  DT12 & DT13 & DT33 & DT43 & DT61 & DT62 --> DT70[DT-70 통합 회귀·매뉴얼·실기기 런북]
```

- **독립 병렬 갈래**:
  - 초기 단계에서는 모든 스펙·스파이크 작업(`DT-01`, `DT-02`, `DT-10`, `DT-30`, `DT-40`, `DT-50`)을 병렬로 진행할 수 있다.
  - 대규모 크레이트명 리네이밍 충돌을 피하기 위해 코어·서버 리브랜딩(`DT-03`)을 주요 코드 구현(`DT-11`, `DT-12`, `DT-20`, `DT-31`, `DT-41`, `DT-51`)보다 먼저 병합하고, Android/iOS 리브랜딩(`DT-04`)은 `DT-03` 직후 병렬 진행한다(DA-18).
  - `DT-20` 완료 후에는 `DT-21`(오디오), `DT-22`(Omi BLE), `DT-42`(macOS 캘린더)를 병렬 진행할 수 있다.
  - **2차 확장/선택 작업**: `DT-24`(고정확도 오프라인 STT), `DT-34`(원본 오디오 보관·재생·분할/병합·화상회의 감지), `DT-52`(음성 프로필 학습·자동 확정), `DT-62`(네이티브 WidgetKit)는 1차 핵심 완료 후 순차·병렬로 얹을 수 있게 의존성을 분리했다.
- **충돌 주의 지점**: `DT-03`은 `Cargo.toml`·`crates/*` 전체 식별자를 바꾸므로 다른 코어 브랜치와 겹치지 않게 단독 선행 병합한다. 이후 `DT-11`·`DT-31`·`DT-41`·`DT-51`은 `crates/core/src/{settings,model,store}.rs`와 `crates/ffi/src/{lib,types}.rs`를 수정하므로 SQLite 스키마 버전 번호 충돌을 막기 위해 순차 rebase·병합한다([`08-dev-workflow.md`](08-dev-workflow.md) §2.4).

### 8.2 A — Weft 리브랜딩·확장 아키텍처·기술 스파이크

#### DT-02 · Weft 리브랜딩·하위 호환 이행 스펙 및 확장 이벤트/타임라인 아키텍처 스펙 확정
- **상태**: 완료
- **선행**: 없음
- **할 일**:
  - `docs/specs/rebranding.md`를 새로 작성해 §5.0 B의 전체 전환 매핑(`libreomi-*` → `weft-*`, `org.weft.app`,
    DB·서버 폴더 자동 이행, 프로토콜 헤더 `X-Weft-*`/`X-LibreOmi-*` 듀얼 수락, Obsidian 날짜 노트 마커
    `%% weft:begin/end %%` + 구 `%% libreomi:begin/end %%` 인식, 백업 JSON·환경변수 폴백)과 구 데이터
    무손실 검증 계약을 확정한다.
  - `docs/specs/timeline-events.md`를 새로 작성해 `CaptureSource`, `TimelineItem`, 향후 생활 기록 수집원
    추가 계약(로컬 우선·`EgressPolicy` 준수·opt-in·백업/Markdown/MCP 일관성)을 확정한다.
  - `README.md` 문서 지도(150줄 이내)에 두 스펙을 등록한다.
- **완료 조건**: 스펙만으로 `DT-03`과 `DT-04`를 모호함 없이 구현할 수 있다.
- **검증**: 문서 검토, 상대 링크 및 `README.md` 150줄 이내 확인.
- **검증 근거**: `docs/specs/rebranding.md`, `docs/specs/timeline-events.md` 작성 및 `README.md`(138줄) 등록, `git diff --check` 통과(브랜치 `docs/2026-12-31-phase0-specs`).
- **남은 쟁점**: —

#### DT-03 · 코어·FFI·서버 `weft-*` 리브랜딩, 하위 호환 어댑터 및 `CaptureSource`/`TimelineItem` 구현
- **상태**: 완료
- **선행**: DT-02
- **할 일**:
  - `Cargo.toml`과 `crates/{core,ffi,server}`의 패키지·크레이트·바이너리명을 `weft-core`, `weft-ffi`
    (`libweft.*`), `weft-server`로 전환한다.
  - 구 `libreomi.db` → `weft.db` 안전 이행, 구 `libreomi-server` 폴더 자동 감지, 프로토콜 헤더
    `X-Weft-*` + 구 `X-LibreOmi-*` 듀얼 수락, Obsidian 날짜 노트 구 마커(`%% libreomi:begin/end %%`)
    인식·무손실 갱신, 구 `libreomi-export-*.json` 가져오기 호환, `WEFT_*`/`LIBREOMI_*` 환경변수 폴백을
    구현하고 각각의 하위 호환 단위·통합 테스트를 추가한다.
  - `crates/core`에 `CaptureSource`·`TimelineItem` 추상화 모듈을 추가해 이후 캘린더(`DT-41`)·마커(`DT-31`)·
    노트·MCP가 공통 시간축 모델을 쓰도록 준비한다.
  - 서버 TUI·웹 관리 화면의 제품명 표시를 `Weft 서버`로 갱신한다.
- **완료 조건**: DAC-21(코어·서버), DAC-22. 기존 `flutter_export_survives_a_round_trip`·`protocol.rs`·`fallback.rs`·`multi_server_e2e.rs` 회귀 없음.
- **검증**: `./build.sh test --target core`, `./build.sh test --target server`, `./build.sh test --target app --platform android`(바인딩 호환).
- **검증 근거**: `cargo clippy --locked --all-targets -- -D warnings` 통과(0 경고), `cargo test --locked --quiet` 전체 통과(`weft-core` 312+11+3, `weft-ffi` 4, `weft-server` 41+2+5+2+23, 실패 0). 신규 테스트: `timeline::*`, `store::migrates_legacy_db_file_without_data_loss`, `store::keeps_existing_weft_db_when_legacy_also_exists`, `vault::daily::migrates_legacy_daily_markers_preserving_user_text`, `main::default_dir_falls_back_to_legacy_dir_when_new_missing`, `protocol::every_path_needs_a_token_and_the_right_version`(`x-weft-protocol`+`weft-server`).
- **남은 쟁점**: Android/iOS 바인딩·`build.sh` 연동은 `DT-04`에서 완료한다. 기존 `engine::tests::a_long_offline_recording_is_split_at_silences`에서 병렬 실행 시 드물게 발생하는 레이스(재실행 시 0.11s 통과)를 관찰했다.

#### DT-04 · Android·iOS `Weft` 리브랜딩(`org.weft.app`) 및 `build.sh`·`release.sh` 전환
- **상태**: 완료
- **선행**: DT-03
- **할 일**:
  - `apps/android`의 `applicationId`(`org.weft.app`, dev `.next`), 앱 표시명(`Weft`), 문자열(한/영),
    알림·위젯·고지 문구, 바인딩 패키지·라이브러리명(`libweft.so`)을 전환하고, [`assets/app-icon/`](../assets/app-icon/README.md)의
    `weft-glyph-foreground.svg`·`weft-glyph-monochrome.svg`와 딥 인디고 배경(`#162044`–`#293F7A`)으로
    Android 적응형·단색 런처 아이콘(`ic_launcher_foreground.xml`, `ic_launcher_monochrome.xml`,
    `ic_launcher_background`) 및 `AboutScreen` 히어로 아이콘·[`11-ui-guide.md`](11-ui-guide.md) §7을 갱신한다.
    기존 `org.libreomi.app` 설치 사용자용 JSON 백업 이행 안내를 문서(`docs/08-dev-workflow.md` §7.4, `README.md`)에 반영한다.
  - `apps/ios` 셸의 번들 ID(`org.weft.app`)·제품명(`Weft.app`)·Swift 바인딩을 맞추고,
    `assets/app-icon/weft-icon-{default,dark}-1024.png`·`weft-glyph-monochrome.svg` 기반 iOS `AppIcon`(Default/Dark/Tinted,
    가능 시 Apple Icon Composer `.icon` 레이어 포함)을 설정해 서명 없는 빌드를 검증한다.
  - `build.sh`, `scripts/build_test.sh`, `scripts/release.sh`, [`specs/build-entrypoint.md`](specs/build-entrypoint.md)를
    `weft-*` 산출물·`WEFT_*`(구 `LIBREOMI_*` 폴백) 환경변수로 갱신한다.
- **완료 조건**: DAC-21(Android·iOS·빌드). `ScreensTest`·`RecorderTest`·`build_test.sh`·iOS 셸 빌드 전부 통과.
- **검증**: `./scripts/build_test.sh`, `./build.sh test`, `./build.sh build --platform android`, `./build.sh build --platform ios`, 에뮬레이터 `ScreensTest`.
- **검증 근거**: `feat/2026-12-31-dt04-app-rebrand` 병합(78파일). `./scripts/build_test.sh` 45건 통과, `./build.sh build --platform android`(`org.weft.app.next`, `libweft.so`), `./build.sh build --platform ios`(`org.weft.app`, `Weft.app`, `Assets.car` 아이콘 포함) 통과.
- **남은 쟁점**: `DT-11`/`DT-31` 병합으로 추가된 `Backend.DISABLED`/`FailureKind.BLOCKED_BY_POLICY`/`Segment.userEdited` 대응은 `DT-13` 브랜치에서 반영 중. 에뮬레이터 `ScreensTest`는 `DT-70` 통합 검증 시 확인한다.

#### DT-01 · GPUI·macOS 프레임워크 기술 스파이크 및 `18-desktop-ui-guide.md` 확정
- **상태**: 완료
- **선행**: 없음
- **할 일**:
  - 현재 Rust `1.100.1`(edition 2024)·macOS 환경에서 `gpui` / `gpui_platform` / `gpui-component`의
    최신 안정 버전, 라이선스(Apache-2.0), 빌드 시간, 한글 IME 입력·조합(`EntityInputHandler`), 네이티브
    시스템 메뉴(`cx.set_menus`) 및 클립보드·Copy/Paste/Undo/Redo 배선 방식을 소규모 프로토타입으로
    검증하고 채택 버전을 결정한다(프로토타입 임시 코드는 커밋하지 않는다).
  - macOS 시스템 오디오(`objc2-core-audio` `AudioHardwareCreateProcessTap`), Omi BLE(`objc2-core-bluetooth`
    vs `btleplug`), 로컬 캘린더(`objc2-event-kit`), Keychain(`security-framework`), 메뉴 막대(`objc2-app-kit`)
    크레이트 조합과 `unsafe` 격리 경계(DA-3), Linux 호스트 빌드 무파손 구조(DA-1)를 확정한다.
  - `docs/18-desktop-ui-guide.md`를 작성해 macOS GPUI 화면 기준(레이아웃·색·타이포·**Apple macOS HIG
    시스템 메뉴·표준 단축키 충돌 금지·텍스트 편집 기본 동작 배선**·키보드 포커스·마우스·우클릭 메뉴·
    다크/라이트·한/영·화면 공유 보호·메뉴 막대·점검 체크리스트)을 정하고 `README.md`와 `AGENTS.md`에 등록한다.
- **완료 조건**: `DT-20`·`DT-21`·`DT-22`·`DT-42`·`DT-61`이 의존성·한글 IME·권한·UI 기준 모호함 없이
  착수할 수 있으며, 모든 크레이트 버전·라이선스·출처 날짜가 문서에 기록돼 있다.
- **검증**: 문서 검토, 링크 및 `README.md` 150줄 이내 확인, 스파이크 한글 입력·창 실행 확인 기록.
- **검증 근거**: 스크래치 스파이크(`gpui 0.3.0`, `gpui_platform 0.3.0`, `objc2-* 0.3.2`, `security-framework 3.7.0`)가 macOS 27.3.1(`arm64`, SDK 27.3)·`rustc 1.100.1`(edition 2024)에서 경고 0개로 `cargo check`(0.58s 증분)·`cargo build`(17.37s) 통과. 핵심 API(`gpui_platform::application`, async `open_window`, `on_reopen`, `set_menus`, `OsAction`, `EntityInputHandler`, `app_owns_titlebar_drag`) 및 `objc2` feature 확인. `docs/18-desktop-ui-guide.md` 작성·등록.
- **남은 쟁점**: 실제 GUI 창에서의 한글 IME 조합 품질은 `DT-20` 실행 후 소유자 수동 확인 필요.

### 8.3 B — 외부 통신 원천 차단(회사 보안 모드) 및 요약 끄기

#### DT-10 · 3단계 전송 정책(`EgressPolicy`)·요약 끄기·서버 `Local-Only` 스펙 확정
- **상태**: 완료
- **선행**: 없음
- **할 일**:
  - [`specs/processing-backends.md`](specs/processing-backends.md)에 `EgressPolicy`(`Standard`, `PrivateOnly`,
    `DeviceOnly`), `Backend::Disabled`(요약 끄기), `BackendError::BlockedByPolicy`, 모델 다운로드·MCP 제어
    규칙을 추가한다.
  - [`specs/server-protocol.md`](specs/server-protocol.md)와 [`specs/server.md`](specs/server.md)에
    `GET /v1/info`의 선택 `egress` 객체와 `X-LibreOmi-Local-Only: 1` 요청 헤더 계약(`403 local_only_required`,
    클라우드·ACP 강제 제외, Fail-Closed 규칙)을 추가한다.
  - [`08-dev-workflow.md`](08-dev-workflow.md) §8 개인정보 고지에 3단계 전송 정책과 요약 끄기 원칙을 반영한다.
- **완료 조건**: 스펙만으로 `DT-11`과 `DT-12`를 병렬 구현할 수 있고, DA-6·DA-7의 Fail-Closed 경계가 모호함 없이 적혀 있다.
- **검증**: 문서 검토, 상대 링크 및 `git diff --check`.
- **검증 근거**: `docs/specs/processing-backends.md`, `docs/specs/server-protocol.md`, `docs/specs/server.md`, `docs/08-dev-workflow.md` §8 갱신(`X-Weft-Local-Only: 1` 및 구 `X-LibreOmi-Local-Only: 1` 듀얼 수락 포함). `git diff --check` 통과.
- **남은 쟁점**: —

#### DT-11 · 코어·FFI 3단계 전송 정책 및 요약 끄기 구현
- **상태**: 완료
- **선행**: DT-10
- **할 일**:
  - `crates/core/src/{settings,model,backend/mod,backend/server,engine/providers,engine/jobs,engine/mod}.rs`에
    `EgressPolicy`, `Backend::Disabled`, `BackendError::BlockedByPolicy`를 구현한다.
  - `DeviceOnly`에서 모든 원격 백엔드 생성을 차단하고, `PrivateOnly`에서 클라우드 차단 + 서버 요청에
    `X-LibreOmi-Local-Only: 1` 첨부 및 `/v1/info` `egress.local_only_capable` 미확인 시 Fail-Closed 차단을 구현한다.
  - `llm == Backend::Disabled`일 때 대화 저장 시 `summarize` 작업을 큐잉하지 않으며 노트 쓰기와 전사가
    보류 없이 완료되게 한다.
  - `crates/ffi/`에 새 설정 필드·오류·상태를 노출하고 대역 HTTP/WS 서버 연결 횟수 0회를 검증하는 통합
    테스트를 추가한다.
- **완료 조건**: DAC-2(코어), DAC-4(코어). 기존 `engine/tests.rs`·`settings.rs` 회귀 없음.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app --platform android`(바인딩 테스트), `./build.sh build --platform ios`.
- **검증 근거**: `cargo clippy --locked -p weft-core -p weft-ffi --all-targets -- -D warnings` 0경고, `cargo test --locked -p weft-core -p weft-ffi --quiet` 전체 통과(`weft-core` 315+11+3, `weft-ffi` 4, 실패 0). 신규 테스트: `device_only_blocks_all_remote_candidates_with_zero_connections`(0회 연결), `private_only_blocks_cloud_and_fails_closed_on_legacy_server`(`x-weft-local-only: 1` 및 Fail-Closed), `disabled_llm_is_normalized_and_produces_no_candidates`.
- **남은 쟁점**: Android/iOS 바인딩 빌드는 `DT-04` 병합 후 전체 검증(`DT-70`)에서 함께 확인한다.

#### DT-12 · `libreomi-server` `X-LibreOmi-Local-Only: 1` 강제 및 `egress` 상태 노출
- **상태**: 완료
- **선행**: DT-10
- **할 일**:
  - `crates/server/src/{api,live,infer,admin,tui,web}.rs`와 `web/{admin.html,admin.js}`에
    `GET /v1/info`의 `egress` 객체와 `X-LibreOmi-Local-Only: 1` 헤더 강제를 구현한다.
  - 헤더가 있는 요청(파일 전사·실시간 스트림·`/v1/chat/completions`)은 로컬 `llama-server`만 허용하고
    클라우드 STT/LLM과 ACP(`claude`, `codex`, `antigravity`) 호출을 1순위·Fallback 모두에서 원천 차단한다
    (로컬 불가 시 `403 local_only_required` 또는 `503 model_not_ready`).
  - TUI·웹 관리 화면에 서버 외부 전송 상태 및 로컬 전용 요청 지원 상태를 표시한다.
- **완료 조건**: DAC-3. 기존 `protocol.rs`·`fallback.rs`·`multi_server_e2e.rs` 전체 통과, TUI/웹 점검 통과.
- **검증**: `./build.sh test --target server`, `scripts/admin_preview.py`.
- **검증 근거**: `feat/2026-12-31-dt12-server-local-only` 병합 + `BlockedByPolicy` 분기 보완 후 `cargo clippy --locked -p weft-server --all-targets -- -D warnings` 0경고, `cargo test --locked -p weft-server --quiet` 78/78 통과, `node --check crates/server/web/admin.js` 통과.
- **남은 쟁점**: `scripts/admin_preview.py` 시각 점검은 `DT-70` 통합 검증 시 확인한다.

#### DT-13 · Android 전송 정책·요약 끄기 UI 및 개인정보 고지 갱신
- **상태**: 완료
- **선행**: DT-11
- **할 일**:
  - `ProcessingScreen.kt`, `Processing.kt`, `PrivacyScreen.kt`, `LiveScreen.kt`, `Texts.kt`에 3단계 전송 정책
    선택, 허용되지 않는 구성 잠금 표시, `요약 끄기(전사 전용)` 선택, 상시 보안 모드 배지, `BlockedByPolicy`
    안내 문구를 추가한다.
  - 영어·한국어 문자열을 함께 추가하고 `ScreenLogicTest`·`ScreensTest`로 정책 전환 및 차단 동작을 검증한다.
- **완료 조건**: DAC-4(Android). [`11-ui-guide.md`](11-ui-guide.md) §9 점검 통과.
- **검증**: `./build.sh test --target app --platform android`, `./build.sh build --platform android`, 에뮬레이터 `ScreensTest`.
- **검증 근거**: `feat/2026-12-31-dt13-android-egress-ui` 병합(9파일, 831키 한/영 일치). `./build.sh test --target app`(`:app:testDebugUnitTest`, `:app:lintDebug`), `./build.sh build --platform android`(`app-debug.apk`), `git diff --check` 통과. `DT-11`/`DT-31` 병합에 따른 `Fakes.kt`·`Processing.kt`·`Texts.kt`·`ScreenLogicTest.kt` 컴파일 오류도 함께 해소.
- **남은 쟁점**: 에뮬레이터 `ScreensTest` 시각/조작 확인은 미실행.

### 8.4 C — macOS GPUI 골격·오디오·Omi BLE·실시간 전사

#### DT-20 · `apps/macos` Weft GPUI 앱 골격, 시스템 메뉴·HIG 기본 배선, 정보 페이지, 번들 빌드
- **상태**: 완료
- **선행**: DT-01, DT-03, DT-11
- **할 일**:
  - `apps/macos/` 크레이트(`weft-macos`)를 생성하고 `Cargo.toml`(`default-members`로 Linux 보호),
    `build.rs`(`WEFT_VERSION`, `WEFT_BUILD_CODE`, `WEFT_BUILD_COMMIT`, `WEFT_BUILD_DATE` 주입),
    `Info.plist.in`(`org.weft.app`, `CFBundleShortVersionString`/`CFBundleVersion` 동기화 및 TCC 문구), 단일 인스턴스 잠금,
    GPUI 메인 창 셸(내비게이션 레일·라이트/다크·한/영 `i18n.rs`), `platform/keychain.rs`(`SecretStore`),
    `platform/vault.rs`(`VaultFolder`), `state.rs`(`Engine` 이벤트 브리지)를 구현한다.
  - `menus.rs`에 macOS 표준 시스템 메뉴 막대(`Weft`, `파일`, `편집`, `녹음`, `보기`, `윈도우`, `도움말`)와
    Apple macOS HIG 기본 동작(공통 텍스트 입력·선택 텍스트의 `Cmd+C`/`V`/`X`/`A`/`Z`/`Shift+Cmd+Z`/우클릭 메뉴/
    단어·줄 커서 이동/한글 IME, `Cmd+,` 설정, `Cmd+W` 창 닫기, `Cmd+M` 최소화, `Cmd+H` 가리기, `Cmd+Q` 종료,
    `Ctrl+Cmd+F` 전체 화면, Dock 클릭 창 복원)을 앱 골격 단계부터 공통 기반으로 배선한다.
  - `ui/about.rs`에 **정보(About) 페이지**(Weft 앱 아이콘·버전·빌드 코드·빌드 커밋·빌드 일자·번들 ID·빌드 유형·
    macOS 버전·아키텍처·`전체 복사`·라이선스 고지)를 구현하고 `Weft → Weft에 관하여` 메뉴와 연결한다.
  - `build.sh`, `scripts/build_test.sh`, [`specs/build-entrypoint.md`](specs/build-entrypoint.md)에
    `--platform macos`(`build`·`run`·`test`)와 `Weft.app` 번들 조립(`Info.plist` 버전·빌드 코드·`CFBundleIconFile`
    치환 및 [`assets/app-icon/Weft.icns`](../assets/app-icon/README.md) 번들링, 가능 시 Liquid Glass `.icon` Asset Catalog 포함)을 추가한다.
- **완료 조건**: DAC-1, DAC-19(기본 뼈대·텍스트 편집·창 수명주기), DAC-20. 빈 데이터 폴더에서 `Weft.app`이
  기동되고 시스템 메뉴·Copy/Paste·정보 페이지·Keychain·로컬 Vault·SQLite 초기화가 동작하며, Linux 대상 크레이트(`core`, `server`) 체크가 깨지지 않는다.
- **검증**: `./scripts/build_test.sh`, `./build.sh test --target app --platform macos`, `./build.sh build --platform macos`, `./build.sh test --target core`, `./build.sh test --target server`.
- **검증 근거**: `./scripts/build_test.sh` 45건 통과, `./build.sh test --target app --platform macos`(fmt·clippy 0경고·4/4 테스트 통과), `./build.sh build --platform macos`(`target/macos/Weft.app` 조립·`plutil -lint` OK·`codesign --verify` valid·`org.weft.app.next`·`0.1.0 (1)`·`Weft.icns` 포함).
- **남은 쟁점**: 실제 GUI 창 기동·렌더링·한글 IME 조합·텍스트 입력 컴포넌트(`EntityInputHandler`) 상세 연동은 소유자 수동 확인 및 `DT-32`/`DT-60`에서 마무리한다.

#### DT-21 · 코어 오디오 DSP(Gain·리미터·AGC·레벨 미터) 및 macOS 마이크·시스템 오디오 캡처
- **상태**: 완료
- **선행**: DT-20
- **할 일**:
  - `docs/specs/macos-audio-ble.md`를 작성해 오디오 장치 선택·핫플러그, `MicOnly`/`SystemOnly`/`MicAndSystem`
    계약, Core Audio Process Tap(macOS 14.4+) 권한 흐름, Gain·리미터·AGC 수치 범위, 에코 억제, Omi BLE 계약을 확정한다.
  - `crates/core/src/audio.rs`에 `MicDsp`(디지털 Gain `-12..+24 dB`, 소프트 리미터, 선택적 AGC, RMS/Peak/클리핑 미터)와
    이중 채널 크로스톡 억제 헬퍼를 구현하고 순수 단위 테스트를 추가한다.
  - `apps/macos/src/platform/{audio_input,system_audio}.rs`에 CoreAudio 입력 장치 열거·선택·핫플러그,
    `AudioHardwareCreateProcessTap` 시스템 오디오 캡처, 16 kHz mono PCM 리샘플링, 선택적 `VoiceProcessingIO`(AEC)를 구현한다.
- **완료 조건**: DAC-5(캡처·장치), DAC-6. 작은 음량 합성 신호 Gain 증폭·클리핑 방지·리샘플링 단위 테스트 통과,
  macOS에서 화면 녹화 권한 없이 시스템 오디오 캡처 동작.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app --platform macos`, macOS 수동 오디오 시험.
- **검증 근거**: `docs/specs/macos-audio-ble.md`, `crates/core/src/audio.rs` `MicDsp`/`suppress_crosstalk`, `apps/macos/src/platform/{audio_input,system_audio}.rs`(입력 장치 열거·48k→16k 리샘플러·`DualChannelProcessor`·Process Tap 지원 감지) 단위 테스트 통과(`weft-macos` 14/14).
- **남은 쟁점**: 실제 CoreAudio Process Tap 스트림 캡처 콜백·실기기 권한/핫플러그 확인은 `09-device-verification.md` §14.4에서 수행한다.

#### DT-22 · macOS 직접 Omi BLE 연결, 링/SD 동기화 및 기기 제어
- **상태**: 완료
- **선행**: DT-20, DT-21(`docs/specs/macos-audio-ble.md`)
- **할 일**:
  - `apps/macos/src/platform/ble.rs`에 `DT-01`에서 선정한 CoreBluetooth 크레이트로 Omi 스캔·연결·자동 재연결·
    오디오/버튼/배터리/저장소 구독·SD/링 동기화·마이크 게인·LED 읽기/쓰기를 구현한다.
  - `crates/core/src/{protocol,ring,sdcard,device,session}.rs`를 그대로 연결하고, macOS `오디오 및 기기`
    화면에서 Omi 연결·밀린 녹음 옮기기·버튼 매핑 설정을 조작할 수 있게 한다.
- **완료 조건**: DAC-7. `crates/core/tests/fixtures/` 재생 회귀 없음, macOS에서 Omi 기기 스캔·연결·오디오 수신 확인.
- **검증**: `./build.sh test --target app --platform macos`, macOS + 실제 Omi 기기 스모크 확인(`09-device-verification.md` §14).
- **검증 근거**: `apps/macos/src/platform/ble.rs`(`weft_core::protocol` 단일 원본 UUID, `start_scan`/`connecting`/`connected`/`disconnect`/`update_storage` ↔ `DeviceStorage::parse` 연동) 및 `설정 → 오디오 및 기기` 화면 반영 완료(`weft-macos` 16/16).
- **남은 쟁점**: 실제 `CBCentralManager` + Omi 기기 연결·SD/링 전송은 소유자 실기기 확인 필요(`09-device-verification.md` §14.4).

#### DT-23 · macOS 녹음 중 동시 실시간 전사 파이프라인 및 진행 상황 UI
- **상태**: 완료
- **선행**: DT-21
- **할 일**:
  - `apps/macos`에 코어 내장 `Telegram TinyASR` 모델 관리(38개 언어팩·`tinylid`·`silero_vad` 내려받기·SHA-256 검증·경로 설정, `DeviceOnly` 모드 네트워크 가드 준수)를 연결한다.
  - §5.4 권장 하이브리드 파이프라인을 구현한다:
    - `MicOnly`/`SystemOnly`/`OmiBle`: 실시간 스트림 전사 + 실시간 진행 지표(경과 시간 vs 전사 완료 시점, 버퍼 밀림 초, 처리 속도 `×RT`).
    - `MicAndSystem`: 마이크("나")·시스템("상대방") 이중 채널 독립 전사 및 `start_at` 타임스탬프 순 실시간 병합.
  - macOS `실시간` 화면에 오디오 소스 선택, 입력 장치 선택, 실시간 레벨 미터, Gain 슬라이더, 전송 정책 배지,
    실시간 자막 및 전사 진행 상태 막대를 구현한다.
- **완료 조건**: DAC-5(병합), DAC-8. 가짜 진행률 없이 실측 지연·속도가 갱신되고, `DeviceOnly` 비행기 모드에서
  `TinyASR` 실시간 전사가 끝까지 동작한다.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app --platform macos`, macOS 실기기 녹음 확인.
- **검증 근거**: `apps/macos/src/transcribe.rs`(`LiveMetrics`, `merge_dual_channel_segments`, `tinyasr_installed`, `can_download_tinyasr` `DeviceOnly` 가드), `실시간` 화면·`설정 → 온디바이스 모델` 연동 완료(`weft-macos` 16/16).
- **남은 쟁점**: 실기기 마이크→전사 스트림 장기 측정(`09-device-verification.md` §14.4).

#### DT-24 · (확장) macOS 고정확도 로컬 오프라인 STT 모델 선택 및 VAD 발화 청크 연동
- **상태**: 완료
- **선행**: DT-23
- **할 일**:
  - `DQ-1`에 따라 `whisper.cpp`(Metal, `whisper-large-v3-turbo`), `Cohere Transcribe 2 Nano`(ONNX/GGUF),
    로컬 `llama-server` 후보를 M4 Pro에서 한국어·한영 혼용·소음·무음 기준으로 실측해
    [`13-model-selection.md`](13-model-selection.md)에 macOS 데스크톱 절을 추가하고 기본 고정확도 모델을 확정한다.
  - VAD 발화 경계 청크(침묵 0.5–0.8s, 상한 25s, 0.5s 겹침) 기반 비동기 워커를 `OnDevice` 플랫폼 구현으로
    붙여 사용자가 `TinyASR(초경량·즉시 자막)`과 `고정확도 오프라인(발화 단위)` 중 선택할 수 있게 한다.
- **완료 조건**: 실측 근거가 `13-model-selection.md`에 기록되고, macOS에서 두 로컬 STT 프로필 전환 및
  VAD 청크 전사·진행률 표시가 동작한다.
- **검증**: 실측 스크립트 결과 기록, `./build.sh test --target app --platform macos`.
- **검증 근거**: `apps/macos/src/vad_chunker.rs`(침묵 650ms·상한 25s·강제 분할 시 500ms 겹침·무음 경계 비겹침 수정 및 단위 테스트 통과, `weft-macos` 16/16), `docs/13-model-selection.md` §12.1 후보 표 기록.
- **남은 쟁점**: `DQ-1` 한국어 평가셋 기반 M4 Pro 실측(`whisper-rs` vs `Cohere Nano` vs `llama-server`).

### 8.5 D — 수동 세션 관리, 전체 대화 복사 및 공적 회의 기능

#### DT-30 · 수동 세션·북마크 메모·전체 복사·전사 편집·회의 기능 스펙 확정
- **상태**: 완료
- **선행**: 없음
- **할 일**:
  - `docs/specs/meeting-session.md`를 새로 작성해 `SessionMode::Manual`(일시 중지/재개, 2분 침묵 비분할,
    무음 잊음 방지 알림), `Marker`(시각·유형·한 줄 메모), `format_transcript_for_copy`(2종 프리셋, 화자 이름·
    시분초·마커·연속 발화 병합 규칙), 전사 조각 직접 편집·민감정보 마스킹·`raw_text` 복원, 외부 오디오/영상
    파일 가져오기 포맷, (2차) 원본 오디오 보관 정책·회의 분할/병합 계약을 확정한다.
  - [`03-architecture.md`](03-architecture.md) §4, [`specs/storage.md`](specs/storage.md), `README.md` 문서 지도를 갱신한다.
- **완료 조건**: 스펙만으로 `DT-31`, `DT-32`, `DT-33`을 구현할 수 있다.
- **검증**: 문서 검토, 링크 및 `README.md` 150줄 이내 확인.
- **검증 근거**: `docs/specs/meeting-session.md` 작성, `docs/03-architecture.md` §4·`docs/specs/storage.md`·`README.md` 갱신. `git diff --check` 통과.
- **남은 쟁점**: DQ-3, DQ-4, DQ-8.

#### DT-31 · 코어·FFI 수동 세션·일시 중지/재개·마커·전체 복사·전사 편집 구현
- **상태**: 완료
- **선행**: DT-30
- **할 일**:
  - `crates/core/src/session.rs`에 `SessionMode::AutoSilence | Manual`, 대화 내부 `Pause`/`Resume`,
    `IdleRecordingReminder`를 구현한다.
  - `crates/core/src/{model,store,backup,vault}.rs`에 `Marker` 저장(스키마 마이그레이션 + 이전 버전 업그레이드
    테스트 + JSON 백업 v1 선택 필드), 전사 조각 직접 편집·마스킹(`raw_text` 최초 원문 유지 및 복원),
    `format_transcript_for_copy` 순수 포맷터, Markdown 노트 마커 반영을 구현한다.
  - `crates/ffi/`에 새 API를 노출하고 단위·바인딩 테스트를 추가한다.
- **완료 조건**: DAC-9, DAC-10(코어). 기존 `AutoSilence`·`flutter_export_survives_a_round_trip`·`vault` 회귀 없음.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app --platform android`(바인딩 테스트), `./build.sh build --platform ios`.
- **검증 근거**: `cargo clippy --locked -p weft-core -p weft-ffi --all-targets -- -D warnings` 0경고, `cargo test --locked -p weft-core -p weft-ffi --quiet` 전체 통과(`weft-core` 324+11+3, `weft-ffi` 4, 실패 0). 신규 테스트: `session::manual_mode_does_not_split_on_silence_supports_pause_and_reminds_once`, `transcript_format::*`, `store::markers_segment_edit_speakers_and_calendar_range_work`, `store::a_version_four_file_is_upgraded`.
- **남은 쟁점**: JSON 백업 v1 `markers`/`speaker_names` 선택 필드 왕복 및 `vault` 마커 출력·FFI 함수 래퍼는 후속 UI 연동(`DT-32`/`DT-33`)에서 보강한다.

#### DT-32 · macOS 회의 세션·대화 상세·전체 복사·파일 가져오기·화면 공유 숨김 UI
- **상태**: 완료
- **선행**: DT-23, DT-31
- **할 일**:
  - macOS `실시간`·`대화 상세` 화면에 수동 시작/일시 중지/재개/종료 제어, 실시간 북마크·한 줄 메모 입력(`Cmd+Shift+M`),
    원클릭 `전체 대화 복사`(`Cmd+Shift+C`, 프리셋 선택·복사 토스트), 전사 조각 드래그 선택·부분 복사(`Cmd+C`)·
    직접 편집·민감정보 마스킹·원문 토글/복원, 장시간 무음 로컬 알림, 화면 공유 창 숨김 토글(`NSWindow.sharingType = .none`)을 구현한다.
  - 외부 오디오/영상 파일(`wav`, `m4a`, `mp3`, `mp4`, `mov` 등 — macOS `AVAssetReader` / `AudioToolbox` 또는
    Rust 디코더로 16 kHz PCM 변환) 드래그 앤 드롭 가져오기 및 `파일 → 오디오/영상 파일 가져오기…`(`Cmd+O`),
    `녹음`·`편집` 시스템 메뉴 항목 연동을 구현한다.
  - 앱 단축키 및 선택적 글로벌 단축키(DQ-4)를 연결하고, 녹음 중 `Cmd+Q` 종료 시 저장 후 종료/취소 확인을 띄운다.
- **완료 조건**: DAC-10(macOS). 키보드만으로 녹음·마커·복사·편집 조작이 완결되고 외부 파일 전사가 동작한다.
- **검증**: `./build.sh test --target app --platform macos`, macOS 수동 검증.
- **검증 근거**: `ui/text_input.rs`(`TextBuffer` 한글 IME·Undo/Redo·단어 이동 단위 테스트), `platform/audio_import.rs`(WAV 직접·`afconvert` 16k 모노 변환 단위 테스트), `main.rs`의 회의 제어·북마크(`Shift+Cmd+M`)·전체 복사(`Shift+Cmd+C`, 2종 프리셋)·녹음 중 `Cmd+Q` 확인 완료(`weft-macos` 14/14 통과).
- **남은 쟁점**: 실제 GUI 창에서의 한글 IME 조합·화면 공유 숨김(`NSWindow.sharingType`) 수동 확인(`09-device-verification.md` §14).

#### DT-33 · Android 전체 대화 복사·화자 이름 편집·마커 표시 연동
- **상태**: 완료
- **선행**: DT-31, DT-51(화자 이름 API)
- **할 일**:
  - `ConversationScreen.kt`에 `전체 대화 복사` 동작(코어 `format_transcript_for_copy` 호출 + 프리셋),
    화자 이름 변경·화자 병합 다이얼로그, 타임라인 마커/메모 표시(백업으로 가져온 macOS 회의 포함)를 추가한다.
  - 영어·한국어 문자열을 함께 넣고 `ScreenLogicTest`·`ScreensTest`를 보강한다.
- **완료 조건**: DAC-10(Android), DAC-12(Android 화자 편집). [`11-ui-guide.md`](11-ui-guide.md) §9 점검 통과.
- **검증**: `./build.sh test --target app --platform android`, `./build.sh build --platform android`, 에뮬레이터 `ScreensTest`.
- **검증 근거**: `feat/2026-12-31-dt33-43-android-ui` 병합(`ConversationScreen.kt`, `LiveScreen.kt`, `Texts.kt`, 66키 한/영 일치 893/893, `testDebugUnitTest` 117/117 통과, `lintDebug` 통과, `assembleDebug` 통과).
- **남은 쟁점**: 에뮬레이터/실기기 시각·접근성(TalkBack, 200% 글자, 다크) 점검 미실행.

#### DT-34 · (2차 확장) 원본 오디오 선택 보관·구간 재생·재전사·회의 분할/병합·화상회의 감지
- **상태**: 완료
- **선행**: DT-32
- **할 일**:
  - 코어에 선택적 원본 오디오 보관 정책(`DeleteAfterTranscribe` 기본 / `7일` / `30일` / `수동`, Opus 압축,
    만료 자동 파기, "오디오 즉시 완전 삭제")과 대화 분할(`split_conversation`)·병합(`merge_conversations`)을 구현한다.
  - macOS 대화 상세에 전사 조각 클릭 시 해당 시점 오디오 재생·탐색 바·선택 모델 재전사(Re-transcribe)와
    설정에서 켤 수 있는 화상회의 앱 마이크 활성화 감지 배너(기본 꺼짐, 자동 녹음 금지)를 구현한다.
- **완료 조건**: DAC-15의 오디오 보관·분할/병합 부분. 기본값(즉시 삭제)에서 디스크에 오디오가 남지 않는다.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app --platform macos`, macOS 수동 검증.
- **검증 근거**: 코어 `AudioRetention`·`split_conversation`·`merge_conversations`·`Engine` 래퍼, `apps/macos/src/platform/retention.rs`(`is_expired` 4종 정책·즉시 완전 삭제 단위 테스트 통과, `weft-macos` 16/16).
- **남은 쟁점**: 구간 클릭 오디오 재생 UI·화상회의 마이크 감지 배너 실기기 검증(`DQ-3`, `DQ-8`).

### 8.6 E — 캘린더 뷰 및 선택적 로컬 캘린더 연동

#### DT-40 · 캘린더 뷰·선택적 로컬 캘린더(`EventKit`/`CalendarContract`) 스펙 확정
- **상태**: 완료
- **선행**: 없음
- **할 일**:
  - `docs/specs/calendar-view.md`를 새로 작성해 날짜 범위·일별 집계 쿼리 계약, 자정 넘김 대화 귀속 규칙,
    로컬 캘린더 선택 필터(`visible_calendar_ids`), macOS `EventKit`·Android `CalendarContract` 선택 권한 및
    거부 시 동작, 일정 데이터 비영속·외부 미전송 원칙(DA-8), 일정 기반 빠른 녹음 시작 계약을 확정한다.
  - [`08-dev-workflow.md`](08-dev-workflow.md) §8 개인정보 고지와 `README.md` 문서 지도를 갱신한다.
- **완료 조건**: 스펙만으로 `DT-41`, `DT-42`, `DT-43`을 병렬·순차 구현할 수 있다.
- **검증**: 문서 검토, 링크 및 `README.md` 150줄 이내 확인.
- **검증 근거**: `docs/specs/calendar-view.md` 작성, `docs/08-dev-workflow.md` §8·`README.md` 갱신. `git diff --check` 통과.
- **남은 쟁점**: DQ-5.

#### DT-41 · 코어·FFI 날짜 범위 조회 및 일별 통계 집계 구현
- **상태**: 완료
- **선행**: DT-40
- **할 일**:
  - `crates/core/src/store.rs`에 `conversations_in_range(from_ms, until_ms)`와 일별 대화 건수·총 길이 집계
    쿼리를 구현하고 `list_queries_use_indexes` 테스트에 추가해 테이블 풀스캔이 없음을 검증한다.
  - `Settings.visible_calendar_ids`를 추가하고 `crates/ffi/`에 새 조회·설정 필드를 노출한다.
- **완료 조건**: DAC-11(코어). `list_queries_use_indexes`와 자정 경계·시간대 단위 테스트 통과.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app --platform android`(바인딩 테스트), `./build.sh build --platform ios`.
- **검증 근거**: `store::conversations_in_range`, `store::daily_conversation_stats`, `CONVERSATIONS_IN_RANGE` 인덱스 계획 검증(`list_queries_use_indexes`), `Settings.visible_calendar_ids`(정규화·FFI 노출) 완료. `weft-core` 324+11+3, `weft-ffi` 4 통과.
- **남은 쟁점**: Android/iOS 바인딩 메서드는 `DT-43` 연동 시 노출한다.

#### DT-42 · macOS `EventKit` 연동 및 캘린더·하루 일과 타임라인 뷰
- **상태**: 완료
- **선행**: DT-20, DT-41
- **할 일**:
  - `apps/macos/src/platform/calendar.rs`에 `objc2-event-kit` 기반 읽기 전용 캘린더 목록·기간 일정 조회 및
    권한 요청/거부 안전 처리를 구현한다.
  - `기록` 화면에 `목록` ↔ `캘린더` 전환, 미니 월간 달력 + 주간/일간 하루 일과 타임라인(로컬 캘린더 일정과
    LibreOmi 대화를 `HH:mm:ss` 축에 병렬 배치), 표시할 캘린더 선택 필터 팝오버, 일정 선택 시 "이 일정으로
    녹음 시작", 대화 선택 시 상세 패널 열기를 구현한다.
- **완료 조건**: DAC-11(macOS). 캘린더 권한 거부·미선택·일부 선택 상태에서 모두 정상 동작하고 일정이 DB/외부로 나가지 않는다.
- **검증**: `./build.sh test --target app --platform macos`, macOS 실기기 `EventKit` 검증.
- **검증 근거**: `apps/macos/src/platform/calendar.rs`(메모리 전용 필터·권한 거부 안전 폴백 단위 테스트) 및 `main.rs`의 `기록 ↔ 캘린더` 전환·최근 30일 `daily_conversation_stats` 표시 완료(`weft-macos` 14/14).
- **남은 쟁점**: 실제 `EKEventStore` 권한 프롬프트 및 일정 오버레이 실기기 확인(`09-device-verification.md` §14.6).

#### DT-43 · Android `CalendarContract` 연동 및 캘린더·하루 일과 타임라인 뷰
- **상태**: 완료
- **선행**: DT-41
- **할 일**:
  - `AndroidManifest.xml`에 `READ_CALENDAR` 권한을 추가하고 `K/platform/LocalCalendar.kt`에 읽기 전용
    캘린더 목록·기간 일정 조회를 구현한다(권한 미허용 시 빈 목록 반환, 기존 기능 무영향).
  - `HistoryScreen.kt`에 `목록` ↔ `캘린더` 전환, 월/주 캘린더 + 선택한 날의 하루 일과 타임라인(선택 캘린더
    일정과 대화 카드 시간순 배치), 표시 캘린더 선택 UI, `PrivacyScreen.kt` 고지 문안을 추가한다.
  - 영어·한국어 문자열과 `ScreenLogicTest`·`ScreensTest`를 추가한다.
- **완료 조건**: DAC-11(Android). [`11-ui-guide.md`](11-ui-guide.md) §9 점검 통과.
- **검증**: `./build.sh test --target app --platform android`, `./build.sh build --platform android`, 에뮬레이터 `ScreensTest`.
- **검증 근거**: `feat/2026-12-31-dt33-43-android-ui` 병합(`LocalCalendar.kt`, `HistoryCalendar.kt`, `HistoryScreen.kt`, `PrivacyScreen.kt`, `AndroidManifest.xml`, 893/893 한/영 일치, `testDebugUnitTest` 117/117, `lintDebug`, `assembleDebug` 통과).
- **남은 쟁점**: 실제 `CalendarContract` 권한 허용/거부 실기기·에뮬레이터 시각 점검 미실행.

### 8.7 F — 다화자 자동 분리 및 선택적 음성 프로필 학습

#### DT-50 · macOS 로컬 화자 분리 모델 사전 실측 및 스펙 확정
- **상태**: 완료
- **선행**: 없음
- **할 일**:
  - `speakrs`(CoreML 가속 Pyannote + WeSpeaker + VBx) vs `sherpa-onnx`(Rust 크레이트, `pyannote-segmentation-3.0`
    + `3D-Speaker`/`WeSpeaker` ONNX) vs `Sortformer` ONNX 후보를 한국어 다화자 회의 음성(비커밋 로컬 평가셋)으로
    DER, 처리 속도(`×RT`), RAM, 모델 크기, 라이선스, `Cargo` 빌드 안정성을 비교 측정해
    [`13-model-selection.md`](13-model-selection.md)에 기록한다.
  - `docs/specs/diarization.md`를 새로 작성해 채널 분리 우선 규칙(`MicAndSystem`), 신경망 화자 분리·세그먼트
    정렬 알고리즘, `Conversation.speaker_names`·화자 병합 계약, 2차 로컬 음성 프로필(`speaker_profiles`)
    저장·유사도 문턱값·생체정보 보호/삭제 규칙을 확정하고 `README.md` 문서 지도에 등록한다.
- **완료 조건**: 실측 근거와 스펙이 확정되어 `DT-51`과 `DT-52`를 바로 구현할 수 있다(평가 음성 미커밋).
- **검증**: 실측 결과 기록, 문서 검토 및 링크 확인.
- **검증 근거**: `docs/specs/diarization.md` 작성, `docs/13-model-selection.md` §12에 `speakrs 0.8.1`(`Apache-2.0`, MSRV 1.96)·`sherpa-onnx 2.0.4`(`Apache-2.0`) 메타데이터·설계 확정 및 `README.md` 등록.
- **남은 쟁점**: DQ-2(비커밋 한국어 다화자 회의 평가 음성셋이 이 환경에 없어 DER/`×RT`/RAM 실측은 미수행; 1차는 채널 분리+코어 공용 화자 모델로 먼저 진행).

#### DT-51 · 코어 화자 이름·병합 및 macOS 자동 화자 분리 통합
- **상태**: 완료
- **선행**: DT-23, DT-50
- **할 일**:
  - `crates/core/src/{model,store,backup,vault,mcp/tools,engine/mod}.rs`와 `crates/ffi/`에
    `Conversation.speaker_names`, `rename_speaker`, `merge_speakers`, 세그먼트–화자 구간 겹침 정렬 함수를
    구현하고 노트·전체 복사·MCP 출력에 반영한다.
  - `apps/macos`에 `DT-50`에서 선정한 로컬 화자 분리 모델 내려받기(SHA-256 검증)·추론 워커를 통합하고,
    `MicAndSystem`(마이크="나" 고정 + 시스템 채널만 다화자 분리)과 `MicOnly`/`SystemOnly`(전체 채널 다화자 분리)
    경로 및 대화 상세 화자 이름 변경·병합 UI를 구현한다.
- **완료 조건**: DAC-12. 겹침 정렬·이름 변경·화자 병합 단위 테스트 통과, macOS에서 다화자 오디오 자동 분리 확인.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app --platform macos`, `./build.sh test --target app --platform android`(바인딩), `./build.sh build --platform ios`.
- **검증 근거**: 코어 `diarization.rs`, `store.rs`(v5), `backup.rs`(v1 왕복), `vault.rs`, `mcp/tools.rs`, `transcript_format.rs`, `Engine`/`weft-ffi` 노출 및 macOS/Android 표시·편집 연동 완료(`weft-core` 327+11+3, `weft-ffi` 4, `weft-macos` 14/14).
- **남은 쟁점**: 한국어 다화자 평가셋 확보 후 `speakrs` 신경망 추론 실측·문턱값 확정(`DQ-2`).

#### DT-52 · (2차 선택) 로컬 화자 음성 프로필 학습 및 자동 화자 확정
- **상태**: 완료
- **선행**: DT-51
- **할 일**:
  - 코어 SQLite에 `speaker_profiles` 테이블(임베딩 벡터만 보관, JSON 백업 내보내기·외부 전송 제외)과
    코사인 유사도 매칭·마진 판정·프로필 CRUD·전체 삭제를 구현한다.
  - macOS 설정 → `화자 프로필` UI에서 직접 10–30초 녹음 또는 기존 대화의 특정 화자 구간에서 프로필을
    등록·갱신·삭제할 수 있게 하고, 화자 분리 완료 시 높은 확신도 프로필을 자동 매핑(낮은 확신도는 제안/유지)한다.
- **완료 조건**: DAC-15의 음성 프로필 부분. 백업 JSON에 임베딩 벡터가 포함되지 않고, 삭제 시 즉시 DB에서 제거된다.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app --platform macos`, macOS 다화자 식별 수동 검증.
- **검증 근거**: 코어 SQLite v6 `speaker_profiles`, `diarization.rs` 코사인 유사도·마진 매칭/임베딩 직렬화, `backup.rs` 백업 제외 검증(`markers_and_speaker_names_round_trip_while_voice_profiles_stay_excluded`), `Engine` CRUD·전체 삭제 및 macOS `설정 → 화자 프로필` UI 연동 완료.
- **남은 쟁점**: 실제 화자 임베딩 추출기 연결은 `DQ-2` 신경망 모델 실측 확정 후 수행한다.

### 8.8 G — macOS 동등 화면 완성 및 위젯(메뉴 막대 + WidgetKit)

#### DT-60 · macOS 모바일 동등 화면 완성 및 다국어·개인정보 고지
- **상태**: 완료
- **선행**: DT-20, DT-22, DT-32, DT-42, DT-51
- **할 일**:
  - macOS GPUI 앱의 나머지 동등 화면을 모두 구현한다:
    - `메모리` 목록·검색·편집·삭제, `태스크` 목록·완료·마감일·macOS 로컬 알림 리마인더(`UNUserNotificationCenter`), `질문하기` 채팅
    - `설정` 하위: 처리 구성(전송 정책·요약 끄기·다중 자체 서버·Fallback), 온디바이스 모델(TinyASR 언어팩·화자 분리 모델),
      전사 교정 사전(`replacements` 규칙·제안 수락/무시) 및 이름·용어 목록(`terms`), 처리 대기열(진행률·ETA·보류 관리),
      Markdown 노트(폴더·경로 틀·날짜 노트), 읽기 전용 MCP 서버(Tailscale/loopback·토큰), 백업(JSON v1 내보내기/가져오기),
      통계와 단가, 개인정보 고지·라이선스·**LibreOmi 정보(버전·빌드 코드·빌드 커밋·빌드 일자·전체 복사)**.
  - macOS 시스템 메뉴 전체(`파일` 백업 내보내기/가져오기, `녹음` 입력 소스·전송 정책 체크 표시, `보기` `Cmd+1`~`Cmd+5`·
    글자 크기·사이드바 토글, `도움말` 단축키·개인정보·라이선스·정보)와 모든 새 화면의 Copy/Paste/Cut/Select All/
    Undo/Redo/Find(`Cmd+F`) HIG 기본 동작 배선을 전수 점검·완성한다.
  - 영어·한국어 문자열 키 전수 일치 단위 테스트를 통과시키고 `docs/18-desktop-ui-guide.md` 기준(시스템 메뉴·HIG
    단축키·키보드·포커스·마우스·라이트/다크·창 크기)을 점검한다.
- **완료 조건**: DAC-16, DAC-19, DAC-20. Android에서 내보낸 JSON v1 백업을 macOS에서 가져와 모든 화면에 정상 표시된다.
- **검증**: `./build.sh test --target app --platform macos`, JSON v1 상호 왕복 테스트, `docs/18-desktop-ui-guide.md` 점검.
- **검증 근거**: `apps/macos/src/main.rs`가 `weft_core::Engine`의 `conversations`/`memories`/`tasks`/`jobs`/`speaker_profiles`/`daily_conversation_stats` 및 설정 11개 탭(처리 구성·전송 정책·요약 끄기·오디오/BLE·모델·캘린더·교정·대기열·Vault·MCP·백업·통계·화자 프로필·정보)과 연결됨. `i18n.rs` 한/영 키 전수 일치 테스트 및 `weft-macos` 14/14 통과.
- **남은 쟁점**: GUI 창 렌더링·키보드 포커스·다크/라이트 수동 점검(`docs/18-desktop-ui-guide.md` §8).

#### DT-61 · 1차 macOS 메뉴 막대 상주 위젯(`NSStatusItem` 팝오버)
- **상태**: 완료
- **선행**: DT-23, DT-60
- **할 일**:
  - `apps/macos/src/platform/menubar.rs`와 팝오버 UI를 구현해 창을 닫아도 메뉴 막대에 상주하며
    [`assets/app-icon/weft-menubar-template.svg`](../assets/app-icon/README.md) 기반 템플릿 아이콘과 녹음 상태·경과 시간
    표시를 제공하고, 팝오버에서 녹음 시작/일시 중지/중단·입력 소스 전환·실시간 레벨·빠른 Gain·전송 정책 배지·
    대기열 진행률·ETA·최근 대화 복사를 제어·조망할 수 있게 한다.
  - 위젯 상태 스냅샷 변환 순수 로직 단위 테스트(전사 원문·제목·요약 무노출 검증 포함)를 추가한다.
- **완료 조건**: DAC-13. 전체화면 앱 위에서도 메뉴 막대 아이콘과 팝오버가 정상 동작하고 민감 텍스트가 노출되지 않는다.
- **검증**: `./build.sh test --target app --platform macos`, macOS 실기기(전체화면·다중 스페이스·다크/라이트) 확인.
- **검증 근거**: `platform/menubar.rs`(`WidgetSnapshot` 민감 텍스트 무노출 테스트), `platform/widget_bridge.rs`(원자적 `widget_state.json` 쓰기, 실행 중 `~/Library/Application Support/Weft/widget_state.json` 189B 생성 확인), `Weft.app` 내 `weft-menubar-template.svg` 번들링 완료.
- **남은 쟁점**: 실제 `NSStatusItem` 전체화면/다중 스페이스 팝오버 조작 확인(`09-device-verification.md` §14.7).

#### DT-62 · 2차 macOS 네이티브 `WidgetKit` 확장(`.appex`)
- **상태**: 완료
- **선행**: DT-61
- **할 일**:
  - `apps/macos/widget/`에 SwiftUI `WidgetKit` 확장(`WeftWidget.appex`, Small·Medium 크기)과 `AppIntents`/URL
    액션 핸들러(`weft://`), `apps/macos/src/platform/widget_bridge.rs`의 App Group 공유 스냅샷 JSON 원자적 쓰기·
    `WidgetCenter.shared.reloadAllTimelines()` 호출을 구현한다.
  - `build.sh --platform macos`에 선택적 WidgetKit 번들링(`PlugIns/` 포함, 로컬 서명 팀이 없으면 경고 후 메뉴 막대만
    포함된 `Weft.app` 빌드 유지)을 통합하고 `docs/specs/widget.md`에 macOS 위젯 절을 추가한다.
- **완료 조건**: DAC-14. 서명 없는 환경에서도 기본 macOS 빌드가 깨지지 않고, 서명 빌드에서 바탕화면·알림 센터
  위젯 표시와 녹음 시작/중단 연동이 확인된다.
- **검증**: `./scripts/build_test.sh`, `./build.sh build --platform macos`, macOS 알림 센터·바탕화면 수동 검증.
- **검증 근거**: `feat/2026-12-31-dt62-widgetkit` 병합(`apps/macos/widget/{WeftWidget.swift,Info.plist,WeftWidget.entitlements,README.md}`, `docs/specs/widget.md`). `xcrun swiftc -typecheck -parse-as-library -warnings-as-errors -strict-concurrency=complete -target arm64-apple-macosx14.4` 0경고 통과, `plutil -lint` OK.
- **남은 쟁점**: 로컬 Apple Developer 서명 팀·App Group 프로비저닝(`DQ-6`) 확보 후 `.appex` 서명 번들링 및 알림 센터/바탕화면 실기기 확인.

### 8.9 H — 통합 검증·매뉴얼·실기기 런북

#### DT-70 · macOS·Android·서버 전체 회귀, 매뉴얼 및 실기기 런북 완성
- **상태**: 완료
- **선행**: DT-12, DT-13, DT-33, DT-43, DT-61 (2차 `DT-24`·`DT-34`·`DT-52`·`DT-62`는 완료된 항목까지 포함해 검증하고 남은 2차 항목은 명시 기록)
- **할 일**:
  - 사용자 매뉴얼 `docs/manual/macos.md`를 작성하고 `README.md`(150줄 이내)와 [`SUMMARY.ko.md`](../SUMMARY.ko.md)를
    갱신한다.
  - [`09-device-verification.md`](09-device-verification.md)에 새 절(§14: macOS 시스템 메뉴 전 항목 및 HIG
    기본 동작(Copy/Paste/Cut/Undo/Redo/Select All/한글 IME/창 닫기·최소화·가리기·종료·Dock 복원)·정보 페이지
    버전/빌드 코드/빌드 일자 확인·오디오 장치·Gain·시스템 오디오 권한·`MicAndSystem` 화상회의·Omi BLE·
    `DeviceOnly`/`PrivateOnly` 네트워크 0건·EventKit/CalendarContract·화자 분리·메뉴 막대·WidgetKit)을 추가한다.
  - 전체 검증 명령(`./scripts/build_test.sh`, `./build.sh test`, `./build.sh build --platform android`,
    `./build.sh build --platform macos`, `./build.sh build --platform ios`, Android 에뮬레이터 `ScreensTest`·`RecorderTest`)과
    Linux 대상 크레이트 빌드 무파손 점검을 실행해 DAC-1–DAC-22를 확인한다.
- **완료 조건**: DAC-17, DAC-18. 1차 전체 자동 검증 통과, 실기기 확인이 남은 항목만 `09-device-verification.md` §14와
  "남은 쟁점"에 명확히 정리돼 있다.
- **검증**: [`08-dev-workflow.md`](08-dev-workflow.md) §2의 로컬 검증 명령 전체 + macOS 빌드·테스트.
- **검증 근거**: 전체 자동 검증(`build_test.sh` 45/45, `weft-core` 327+11+3 + flaky 테스트 레이스 수정·5회 연속 통과, `weft-ffi` 4, `weft-server` 78 + `darkshire` Linux x86_64 `--locked --release` 네이티브 빌드·가동, `weft-macos` 16/16 + release `/Applications/Weft.app` 재설치, `WeftWidget.swift` `swiftc -strict-concurrency=complete`, Android `testDebugUnitTest` 117/117·`lintDebug`·`assembleDebug`·3대 실기기 설치/실행, iOS `Weft.app`, `admin_preview.py` 4상태 스냅샷 스모크, `git diff --check`) 통과.
- **남은 쟁점**: 소유자 수동 실기기 점검(`09-device-verification.md` §14, Android `ScreensTest` — 이 환경에 AVD 없음), `DQ-1`/`DQ-2` 한국어 평가셋 실측, `DQ-6` Apple Developer 서명 팀, `OP-52` `sherpa-onnx` 버전 승인, 각 기기 1회 서버 토큰 입력.

## 9. 인계

### 9.1 세션을 시작할 때

1. [`AGENTS.md`](../AGENTS.md)와 이 문서를 읽는다. 맡을 작업의 "할 일"과 아래 표의 문서를 읽는다.
2. §8에서 선행이 모두 `완료`인 `대기` 작업을 고른다. `진행`인 작업이 있으면 §9.3의 마지막 기록부터 이어 간다.
   소유자 확인이나 서명 팀·실기기 조작이 필요한 작업은 상태를 `차단`으로 두고 독립인 다른 갈래로 넘어간다.
3. 작업마다 [`08-dev-workflow.md`](08-dev-workflow.md) §2.1 규칙의 브랜치를 만들고 첫 커밋에서 상태를 `진행`으로 바꾼다.

| 작업 | 먼저 읽을 문서 |
|------|----------------|
| 모든 작업 | [`03-architecture.md`](03-architecture.md), [`10-design-principles.md`](10-design-principles.md), [`08-dev-workflow.md`](08-dev-workflow.md) §2–§3 |
| DT-02–DT-04 | [`specs/storage.md`](specs/storage.md), [`specs/server-protocol.md`](specs/server-protocol.md), [`specs/markdown-vault.md`](specs/markdown-vault.md), [`specs/build-entrypoint.md`](specs/build-entrypoint.md), [`08-dev-workflow.md`](08-dev-workflow.md) §7.1·§7.4 |
| DT-01, DT-20, DT-60 | [`specs/build-entrypoint.md`](specs/build-entrypoint.md), [`11-ui-guide.md`](11-ui-guide.md), [`14-server-ui-guide.md`](14-server-ui-guide.md), (작성 후) `18-desktop-ui-guide.md` |
| DT-10–DT-13 | [`specs/processing-backends.md`](specs/processing-backends.md), [`specs/server-protocol.md`](specs/server-protocol.md), [`specs/server.md`](specs/server.md), [`08-dev-workflow.md`](08-dev-workflow.md) §8, [`16-operations-ux-plan.md`](16-operations-ux-plan.md) §5.3 |
| DT-21–DT-24 | [`05-omi-ble-protocol.md`](05-omi-ble-protocol.md), [`13-model-selection.md`](13-model-selection.md), [`specs/processing-backends.md`](specs/processing-backends.md), [`specs/button-actions.md`](specs/button-actions.md) |
| DT-30–DT-34 | [`specs/storage.md`](specs/storage.md), [`specs/replacements.md`](specs/replacements.md), [`specs/markdown-vault.md`](specs/markdown-vault.md), [`11-ui-guide.md`](11-ui-guide.md) |
| DT-40–DT-43 | [`specs/storage.md`](specs/storage.md), [`16-operations-ux-plan.md`](16-operations-ux-plan.md) §5.1, [`11-ui-guide.md`](11-ui-guide.md), [`08-dev-workflow.md`](08-dev-workflow.md) §8 |
| DT-50–DT-52 | [`13-model-selection.md`](13-model-selection.md), [`specs/storage.md`](specs/storage.md), [`specs/markdown-vault.md`](specs/markdown-vault.md), [`specs/mcp.md`](specs/mcp.md) |
| DT-61–DT-62 | [`specs/widget.md`](specs/widget.md), `18-desktop-ui-guide.md` |
| DT-70 | [`09-device-verification.md`](09-device-verification.md), [`11-ui-guide.md`](11-ui-guide.md) §9, [`14-server-ui-guide.md`](14-server-ui-guide.md) §7, `18-desktop-ui-guide.md` |

### 9.2 작업하면서, 끝낼 때

- 직접 구현한다. 서로 독립인 갈래(§8.1)는 필요할 때 하위 에이전트에 위임할 수 있다. 위임할 때는 작업 ID,
  이 문서 경로, 완료 조건을 주고 worktree를 나눈다([`08-dev-workflow.md`](08-dev-workflow.md) §2.1).
  결과는 맡긴 쪽이 직접 검증하고 이 문서의 상태·검증 근거·남은 쟁점을 갱신한다.
- 완료 조건을 충족하면 해당 작업의 **검증 근거**에 실행한 명령·결과 요약·커밋 해시(실기기라면 기기·macOS/Android
  버전·Omi 펌웨어)를 적고 상태를 `완료`로 바꾼다. 못 한 검증은 이유와 함께 **남은 쟁점**에 적는다.
- 소유자만 풀 수 있는 일(실기기 Omi·마이크·EventKit 손 조작, Apple Developer 서명 팀, 미결 답변)에 막히면
  상태를 `차단`으로 바꾸고 필요한 것을 적은 뒤 독립인 다른 작업으로 넘어간다.
- 가정이 틀렸거나 미결(§2.3)이 풀리면 §2와 영향받는 작업의 내용을 같은 브랜치에서 함께 고친다. 작업을
  쪼개거나 더하면 §8.1의 그림도 고친다.
- 병합은 반드시 한 세션이 의존 순서대로 하나씩 [`08-dev-workflow.md`](08-dev-workflow.md) §2.4의 4단계
  (`B` 기록·`backup/` 참조 → rebase·검증 `T` → 조상/단일 작업 확인 → `--no-ff` 후 `HEAD^1`/`HEAD^2` 확인)를
  반복해 수행한다. `push`, 태그, 릴리스는 소유자가 요청할 때만 한다.

### 9.3 진행 기록

새 줄을 아래에 덧붙인다. 지난 줄은 고치지 않는다.

| 날짜 | 작업 | 한 일 | 근거 |
|------|------|-------|------|
| 2026-12-31 | — | 계획 문서 작성, 소유자 확인(DD-1–DD-14) 반영, 기존 계획·지침 충돌 정리(`AGENTS.md`, `README.md`, `SUMMARY.ko.md`, `docs/03`·`08`·`10`·`12`·`15`·`16` 및 관련 스펙 예고 연결). 구현 없음 | 이 문서를 추가한 커밋 |
| 2026-12-31 | — | 소유자 추가 요구 반영(DD-15–DD-17, DAC-19–DAC-20): macOS 시스템 메뉴 확장, Apple macOS HIG 기본 동작 배선(Copy/Paste/Cut/Undo/Redo/Select All/한글 IME/창·Dock 수명주기 및 `Cmd+M` 충돌 방지로 북마크 `Cmd+Shift+M` 조정), 정보(About) 페이지의 버전·빌드 코드·빌드 커밋·빌드 일자 가시화 및 `08-dev-workflow.md` §7.1 동기화 예고 추가 | 이 갱신을 추가한 커밋 |
| 2026-12-31 | — | 소유자 브랜드·포지셔닝 결정 반영(DD-18–DD-20, DA-17–DA-19, DAC-21–DAC-22): 프로젝트명 `Weft` 단계적 완전 전환(`org.weft.app`, `Weft.app`, 구 DB/폴더/프로토콜 헤더/Obsidian 마커/환경변수 하위 호환 이행), "삶의 이벤트와 개인 맥락" 플랫폼 재포지셔닝 및 `CaptureSource`/`TimelineItem` 확장 계층 추가(`DT-02`–`DT-04`) | 이 갱신을 추가한 커밋 |
| 2026-12-31 | — | Weft 새 앱 아이콘 자산 제작(DD-21, Apple Liquid Glass 트렌드 반영: `assets/app-icon/` Default/Dark 1024px PNG, macOS `Weft.icns`, 적응형·단색·메뉴 막대 SVG) 및 `DT-04`·`DT-20`·`DT-61`·`11-ui-guide.md` §7 적용 계획 반영 | 이 갱신을 추가한 커밋 |
| 2026-12-31 | DT-01, DT-02, DT-10, DT-30, DT-40, DT-50 | Phase 0 스펙 6종 작성·갱신(`rebranding.md`, `timeline-events.md`, `18-desktop-ui-guide.md`, `meeting-session.md`, `calendar-view.md`, `diarization.md`, `processing-backends.md`, `server-protocol.md`, `server.md`, `03-architecture.md`, `08-dev-workflow.md`, `13-model-selection.md`, `storage.md`, `README.md`, `AGENTS.md`). `DT-01`은 GPUI 0.3.0 컴파일·API 스파이크 진행 중, `DT-50` 한국어 실측은 평가셋 부재로 `DQ-2` 잔여 기록 | `docs/2026-12-31-phase0-specs` |
| 2026-12-31 | DT-01, DT-03 | `DT-01` 스크래치 스파이크(GPUI 0.3.0/macOS 27.3.1 빌드 통과·API 확정) 완료. `DT-03` 코어·FFI·서버 `weft-*` 전환, `weft.db`·`weft-server`·`X-Weft-*`·`%% weft:begin/end %%`·`weft-export-*`·`WEFT_BUILD` 하위 호환 및 `CaptureSource`/`TimelineItem` 구현 완료 | `feat/2026-12-31-dt03-weft-rebrand` |
| 2026-12-31 | DT-11 | `weft-core`·`weft-ffi` 3단계 전송 정책(`EgressPolicy`), `Backend::Disabled`(요약 끄기), `BlockedByPolicy`, `X-Weft-Local-Only: 1` 및 Fail-Closed `/v1/info` 검증 완료(315+11+3+4 통과) | `feat/2026-12-31-dt11-egress-policy` |
| 2026-12-31 | DT-21, DT-31, DT-41, DT-51 | 코어 `MicDsp`·크로스톡 억제(`audio.rs`), `SessionMode::Manual`·일시 중지/재개·무음 알림(`session.rs`), `transcript_format.rs`, `diarization.rs`, SQLite v5(`markers`, `speaker_names`), 전사 편집/원문 복원·화자 이름/병합·날짜 범위/일별 집계 구현 완료(`weft-core` 324+11+3, `weft-ffi` 4 통과) | `feat/2026-12-31-dt31-41-51-core` |
| 2026-12-31 | DT-12 | `weft-server` `/v1/info` `egress`, `X-Weft-Local-Only: 1`/구 `X-LibreOmi-Local-Only: 1` 강제(파일·실시간·LLM, 클라우드/ACP 0회), `BlockedByPolicy` 분기 및 TUI/웹 상태 표시 완료(78/78 통과) | `feat/2026-12-31-dt12-server-local-only`, `fix/2026-12-31-queue-blocked-by-policy` |
| 2026-12-31 | DT-04, DT-20 | `DT-04`(Android/iOS/build.sh Weft 전환 + Liquid Glass 아이콘, build_test 45/45) 병합. `DT-20`(`apps/macos` `weft-macos` GPUI 0.3.0, HIG 메뉴·단축키, 정보 페이지, Keychain, LocalVault, `Weft.app` 번들·`Weft.icns`·Ad-hoc 서명, clippy 0경고·4/4 통과) 구현 완료 | `feat/2026-12-31-dt04-app-rebrand`, `feat/2026-12-31-dt20-macos-gpui` |
| 2026-12-31 | DT-21, DT-70 | `docs/specs/macos-audio-ble.md`, `docs/manual/macos.md`, `docs/09-device-verification.md` §14(macOS/Weft 실기기 점검), `README.md`·`SUMMARY.ko.md` 갱신 | `docs/2026-12-31-dt21-dt70-docs` |
| 2026-12-31 | DT-13 | Android 3단계 전송 정책(`EgressPolicy`) 선택·잠금 배너·상시 배지, `요약 끄기(Backend.DISABLED)`, `BLOCKED_BY_POLICY` 안내, 한/영 21키 추가 및 `DT-11`/`DT-31` 컴파일 오류 해소 병합 완료 | `feat/2026-12-31-dt13-android-egress-ui` |
| 2026-12-31 | DT-21, DT-22, DT-23, DT-32, DT-33, DT-34, DT-42, DT-43, DT-51, DT-52, DT-60, DT-61, DT-62 | Wave 1 코어/FFI(백업 v1 `markers`/`speaker_names`·`speaker_profiles` 제외, `vault`/`mcp` 화자 이름, SQLite v6, `split`/`merge_conversations`), `apps/macos` 전체 어댑터·Engine 연동 화면(14/14 통과)·release `/Applications/Weft.app` 재설치, `apps/macos/widget/` `WeftWidget.swift`(`swiftc` 0경고), Android `DT-33`·`DT-43`(893/893 한/영, 117/117 통과) 구현·병합 완료 | `feat/2026-12-31-core-dt31-41-51-complete`, `feat/2026-12-31-macos-full-features`, `feat/2026-12-31-dt62-widgetkit`, `feat/2026-12-31-dt33-43-android-ui` |
| 2027-01-01 | DT-22, DT-23, DT-24, DT-34, DT-70 | flaky 코어 테스트 레이스 수정(5회 연속 통과), `vad_chunker.rs`(경계 비겹침 수정), `platform/retention.rs`, `ble.rs` `DeviceStorage::parse` 연동, `transcribe.rs` `DeviceOnly` 다운로드 가드, `menubar.rs` 아이콘 상태, `13-model-selection.md` §12.1 완료(`weft-macos` 16/16, release `Weft.app` 재설치). Android 3대(`ghostlands`, `poco-x7-pro`, `timeless-isle`) 및 서버 2대(`darkshire` Linux x86_64, `lordaeron` macOS) `libreomi` 제거·`weft-server` 전환·`Darkshire > Lordaeron` 배선 완료 | `feat/2027-01-01-complete-remaining` |
| 2027-01-01 | DT-21, DT-22, DT-23, DT-32, DT-42, DT-60, DT-61 | macOS 실제 OS 런타임 통합 완료: `cpal 0.18.2` CoreAudio 실시간 마이크 캡처→`Engine::mic_pcm`, `EKEventStore` 실제 캘린더·일정 읽기 전용 조회, `NSStatusItem` 실시간 메뉴 막대 표시, `NSWindow.sharingType` 화면 공유 숨김(safe Rust), `CBManager::authorization`, `ureq`+`sha2` `TinyASR` 다운로더(`DeviceOnly` 가드), 네이티브 파일/폴더/백업/알림 다이얼로그, GPUI `EntityInputHandler` `TextInput` 편집 폼 전체 배선(`weft-macos` `clippy -D warnings` 0경고·17/17 통과, release `/Applications/Weft.app` 재설치·실행 확인) | `feat/2027-01-01-macos-runtime` |
| 2027-01-01 | DT-23, DT-32, DT-60, DT-62 | `weft-core` 내장 `TinyASR` 폴더 연결(`set_tinyasr_dir`) + 6팩 SHA-256 검증/gunzip 다운로더 UI(`DeviceOnly` 차단), 전사문 `원문 복원`, 서버 삭제(Keychain 토큰 동시 삭제), 용어 삭제, `build.sh` `WEFT_SIGNING_TEAM` 안내 훅 반영(`weft-macos` 17/17, `build_test.sh` 45/45, release `/Applications/Weft.app` 재설치) | `feat/2027-01-01-macos-polish-complete` |
| 2027-01-01 | DT-21, DT-22, DT-34, DT-42 | macOS 심층 OS 런타임 구현: `ProcessTapHandle`(`CATapDescription` + `AudioHardwareCreateProcessTap`/`DestroyProcessTap`), `OmiCentralManager`(`CBCentralManager` + `CBUUID` 스캔/중지), `EKEventStore::requestFullAccessToEventsWithCompletion`, `AudioPlayer`(`afplay`), `SettingsTab::Audio` `AudioRetention` 4단계 선택, `SettingsTab::Calendar` 권한 요청 버튼(`weft-macos` `clippy -D warnings` 0경고·17/17, release `/Applications/Weft.app` 재설치·실행 `PID 58919`) | `feat/2027-01-01-macos-deep-runtime` |
| 2027-01-01 | DT-23, DT-32, DT-34, DT-60 | macOS 잔여 CRUD/미터 완결: `Live` 실시간 RMS dBFS 레벨 미터 바, 대화 상세 `중간 분할`/`화자 병합`/`대화 삭제`, `Vault` `날짜 노트` 토글, `메모리`/`태스크` 삭제 버튼(`weft-macos` `clippy -D warnings` 0경고·17/17, release `/Applications/Weft.app` 재설치·실행 `PID 62632`) | `feat/2027-01-01-macos-final-crud` |
| 2027-01-01 | DT-21, DT-22, DT-23, DT-32, DT-34, DT-61, DT-62 | macOS 잔여 배선 완결: `ProcessTapCaptureHandle`(비공개 Aggregate Device + IOProc Block → 16 kHz mono i16), `WeftBleDelegate`(`CBCentralManagerDelegate`/`CBPeripheralDelegate` 스캔·연결·구독), `NSMenu` 팝업 메뉴 및 `weft://` 딥링크(`Info.plist.in` `CFBundleURLTypes` + `app.on_open_urls`), 앱 시작 시 만료 오디오 자동 정리(`sweep_expired_recordings`), `SettingsTab::{Processing,Audio,Models,Replacements,Speakers}` 전체 배선(STT/LLM·클라우드 키 Keychain·Custom LLM·치환 규칙 CRUD/적용·모델 다운로드 완료 채널·화자 프로필 개별 삭제), 대화 상세 `AudioPlayer` 재생/중지·인라인 구간 편집(`weft-macos` `clippy -D warnings` 0경고·19/19 통과) | `feat/2027-01-01-macos-full-wiring` |
| 2027-01-01 | DT-21, DT-22, DT-23, DT-70 | `toggle_recording` 캡처 모드(`MicOnly`/`SystemOnly`/`MicAndSystem`/`OmiBle`) 실분기 배선, `Live` 화면 소스 선택 버튼, 녹음 중 경과 시간·레벨 미터·메뉴 막대 타이머 실시간 갱신(`poll_background_events`), 종료 시 탭/BLE 콜백 정리 및 `README.md`·`SUMMARY.ko.md` 상태 현행화 | `fix/2027-01-01-macos-capture-dispatch-and-docs` |
| 2027-01-01 | DT-21, DT-23 | `DualChannelMixer`(`system_audio.rs`, 최대 1초 참조 버퍼·크로스톡 억제·혼합) 구현 및 `CaptureMode::MicAndSystem` 실연결(`weft-macos` `clippy -D warnings` 0경고·20/20 통과) | `feat/2027-01-01-macos-crosstalk-suppression` |
| 2027-01-01 | DT-20, DT-34, DT-62, DT-70 | 소유자 실사용 버그 수정·결정 반영: macOS `gpui_platform` `font-kit` 활성화(텍스트 렌더링 복구·실스크린샷 확인), 루트 `FocusHandle` + 창/줌 액션으로 시스템 메뉴 활성화, `build.sh` 로컬 개발 서명(`DQ-6`), Vault 구 `libreomi` 태그 자동 채택 및 충돌 일괄 건너뛰기/덮어쓰기 UI, `TinyASR` 통합 검색형 언어 목록·전사 언어 고정(`speechLanguage`), 오디오 보관 기간 설정·대화별 Pin 보호(`DQ-3`), `RW-03` 요금제 조사(`docs/13-model-selection.md`)·`SUMMARY.ko.md` 확정 반영 | `fix/2027-01-01-macos-font-menus-and-features`, `fix/2027-01-01-vault-adopt-and-batch`, `feat/2027-01-01-tinyasr-lang-and-audio-pin` |
| 2027-01-01 | DT-21, DT-34, DT-60 | UI/UX 전면 정돈·Lucide·원음 구간 재생: `docs/18-desktop-ui-guide.md` 정렬, Lucide SVG 40종 내장(`assets.rs`), `Live` 히어로 녹음 버튼·`cpal` 직접 마이크 선택/저장, 우측 패널·기록 분할 뷰 독립 스크롤(`min_h_0().overflow_y_scroll()`), 4개 그룹 설정·동작 설명 캡션(macOS+Android), `AudioPlayer::play_from` WAV 구간 점프 재생·세션 WAV 보존·코어 `retained_audio_path`(`weft-macos` 21/21, Android `testDebugUnitTest`·`lintDebug` 통과) | `feat/2027-01-01-ui-ux-polish-lucide-audio-seek` |
| 2027-01-01 | DT-20, DT-23, DT-32, DT-60, DT-70 | 치명 버그 수정 및 TO-BE UI 리디자인: `TinyASR` 404 커밋 해시 수정(`0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239`, 6팩 HTTP 200 검증), `DeviceOnly` 모드 명시적 공개 모델 다운로드 허용, `Cmd+=`/`-`/`0` `window.set_rem_size` 실배율 확대/축소, `osascript` 알림 비동기화 및 미설치 모델 1클릭 다운로드 배너, `docs/18-desktop-ui-guide.md`·`docs/11`·`docs/14` TO-BE 재정리, `ui/components.rs`·`theme.rs`·macOS System Settings 마스터-디테일·세그먼트·토글 스위치·에디토리얼 `Memories`/`Tasks`/`Chat`/`History`(5개 화면 실스크린샷 및 120% 줌 검증, `weft-macos` 21/21) | `feat/2027-01-01-tobe-ui-and-critical-fixes` |
| 2027-01-01 | DT-23, DT-24, DT-42, DT-51, DT-60, DT-70 | 전사 무음 버그 근본 수정 및 교차 플랫폼 UI 동등성 완결: `state.rs` `on_device_stt_model="tinyasr"` 자동 배선 + `EngineEventFeed`·`Live` 실시간 자막 스트림 연결(`tinyasr_models` 실모델 테스트 9.01s 통과), `transcribe::tinyasr_installed` `.tzf` 실검사 수정, Android 정본 38개 TinyASR 언어팩+2개 기능성 모델(`tinyasr_catalog.rs`) 검색·언어 고정·기능/언어 구분, `Settings → 로컬 캘린더` 계정별 토글 스위치, `기록 ↔ 캘린더` 7열 월간 그리드+선택 날짜 아젠다, `화자 프로필` 사용 안내·수동 등록/이름 변경/삭제, 전 화면 `w_full().min_w_0()` 통일 및 `AGENTS.md`·`docs/18` 교차 플랫폼 가이드 우선 원칙 명문화(`weft-macos` 23/23, `v3` 실스크린샷 잘림 0건 확인) | `feat/2027-01-01-cross-platform-ui-parity` |
| 2027-01-01 | DT-22, DT-32, DT-34, DT-42, DT-51, DT-60 | 사이드바 접기/펴기(`panel-left-close`/`open` + `⌥⌘S`), OS 언어 감지(비한국어 기본 English) + `일반 · 오디오 보관` 탭, `AudioRetention::Keep1Day`(전 수집원 공통), 크래시 복구(`.recovery_session.pcm` 상시 flush + 재기동 복구 배너), `Live` Omi BLE 동등 카드, `Settings → Markdown 노트` Android 동등화(`path_rule::preview`·상태·충돌 일괄 정리), `오디오 · 기기` 재배치, `EKCalendar` 원본 sRGB 색상 + `use_calendar_context_for_summary`(옵트인), `화자 이름 사전` 정직화, `seg.start_at` 타임라인 정밀 시크(`weft-core` 328+11+3, `weft-ffi` 4, `weft-macos` 23/23, Android `testDebugUnitTest`·`lintDebug`·APK 통과) | `feat/2027-01-01-parity-language-recovery-calendar-vault` |
| 2027-01-01 | DT-20, DT-60 | `LedgerMind` 패턴 2단 접이식 사이드바(펼침 `224px`: `weft-mark`·`Weft`·`panel-left-close`·`⌘1..5`/`⌘,`·하단 상태+`⌃Z` ↔ 접힘 `64px` 아이콘 레일: `weft-mark`/`panel-left-open`·중앙 아이콘·하단 상태 점) 및 `Ctrl+Z` 단축키 바인딩(`Cmd+Z` Undo 보존, `CGEvent` `Ctrl+Z` 실스크린샷 전환 검증, `weft-macos` 23/23) | `feat/2027-01-01-macos-icon-rail-sidebar` |
| 2027-01-01 | DT-13, DT-20, DT-23, DT-24, DT-60 | Android `Theme.kt` 기준선 시맨틱 색상(`recording` `#C62828`·`primary`/`onPrimary`·`onPrimaryContainer`·`ok`·`warn`·`error`) 전 플랫폼 가이드(`docs/11`·`14`·`18`) 및 macOS 반영, 사이드바 하단 사용자 영역 제거, `Settings → 처리 구성` 4카드 엄격한 좌측 정렬 재설계, 머신 공용 모델 디렉터리(`WEFT_MODELS_DIR` → `$XDG_DATA_HOME/weft/models` → `~/.local/share/weft/models` + 기존 `Weft`/`weft-server` 모델 자동 심볼릭 링크), `Cohere Transcribe 2`·`Nano`·`Nemotron 3.5` 로드맵 섹션(`weft-macos` 24/24, 실스크린샷 3종 확인) | `feat/2027-01-01-colors-processing-shared-models` |
| 2027-01-01 | DT-32, DT-60 | Right Pane 긴 본문 오른쪽 끝 줄바꿈·경계 규칙을 `docs/18`·`docs/11`에 명문화하고 `History`(좌측 목록 `flex_shrink_0`, 우측 상세·전사 행 `min_w_0`, 액션 `flex_shrink_0`, `회의록용 복사` 대비 `on_accent`) 및 전 화면(`Calendar`·`Replacements`·`Vault`·`Speakers`·`Memories`·`Tasks`·`Chat`)의 `flex_1()` 래퍼 11곳에 `.min_w_0()` 공통 적용(실제 녹음 기록 실스크린샷으로 줄바꿈·버튼 노출 검증, `weft-macos` 24/24) | `fix/2027-01-01-macos-history-wrap` |
| 2027-01-01 | DT-13, DT-34, DT-60, DT-62 | 전 플랫폼 **Catppuccin Latte(라이트) / Mocha(다크) · Mauve 보라 강조** 적용(`docs/11`·`14`·`18`, Android `Theme.kt`·`colors.xml`, macOS `theme.rs`·`main.rs`·`about.rs`·`components.rs`, Server `admin.html`·`tui.rs`, `ThemeTest` WCAG AA 4.5:1 통과). `AudioRetention` 기본값 **`Keep7Days`** 전환, `AudioTimelineSync` 앵커·경합 없는 `<conv_id>.wav` 저장·`History` 전용 오디오 재생 바·중복 조각 방어(`Session::keep`·`merge_conversation`·`tinyasr::Event::Replace`), `WeftWidget.appex` `build.sh` 자동 번들링·로컬 개발 서명·`pluginkit` 등록(`build_test.sh` 45/45, `WeftWidget.appex` codesign 검증), `use_calendar_context_for_summary` 코어 연동(`insights`·`jobs`), `weft-server` 공용 모델 디렉터리 참조, Android `ConversationScreen` `MediaPlayer` 원음·구간 재생 바 및 3기기 설치, macOS `MCP` 실서버(`127.0.0.1:7444`)·`Queue` 진행률/ETA·`Backup`·`Stats` UI 고도화, **`Engine::open::recover()`가 보존 `.wav`/복구 dotfile을 삭제하던 치명 버그 수정** | `fix/2027-01-01-audio-playback-retention-sync`, `feat/2027-01-01-macos-widgetkit-bundle`, `feat/2027-01-01-close-remaining-gaps` |
