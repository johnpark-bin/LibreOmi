# 18 — macOS 데스크톱 UI 가이드 (Weft, GPUI)

Weft macOS 데스크톱 앱(`apps/macos`, `Weft.app`)의 화면, 시스템 메뉴, Apple macOS HIG 기본 동작,
단축키, 접근성, 점검 기준이다. Android 앱([`11-ui-guide.md`](11-ui-guide.md)) 및 자체 서버
([`14-server-ui-guide.md`](14-server-ui-guide.md))의 색 역할·용어·상태 원칙을 공유하되, 데스크톱
고유의 창 분할·키보드·메뉴 막대·마우스 규칙을 이 문서에 둔다.

- 근거: [`17-macos-desktop-plan.md`](17-macos-desktop-plan.md) `DT-01`, `DD-15`–`DD-17`, `DA-1`–`DA-3`, `DA-12`, `DA-16`.
- 확인 날짜: 2026-12-31 (crates.io `cargo info` 및 macOS 27.3.1 / `rustc 1.100.1` 확인).

## 1. 기술 스택 및 의존성 확정 (`DT-01`)

| 영역 | 채택 후보 | 확인 버전 | 라이선스 | 용도 및 경계 |
|------|-----------|-----------|----------|--------------|
| GUI 프레임워크 | `gpui` + `gpui_platform` | `0.3.0` | `Apache-2.0` | 메인 창·레이아웃·이벤트·메뉴(`cx.set_menus`)·한글 IME(`EntityInputHandler`) |
| 선택 UI 부품 | 직접 최소 부품 우선 (`gpui-component` `1.2.0`은 필요 시 부분 검토) | `1.2.0` | `Apache-2.0` | 빌드 시간·버전 결합을 줄이기 위해 1차 셸은 `gpui` 직접 최소 공통 부품(버튼/카드/텍스트 입력/배지)으로 구성하고 `Cargo.lock`에 고정 |
| Keychain | `security-framework` | `3.7.0` | `MIT OR Apache-2.0` | `SecretStore` 구현(`apps/macos/src/platform/keychain.rs`) |
| AppKit 브리지 | `objc2-app-kit` + `objc2-foundation` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | 메뉴 막대(`NSStatusItem`), 화면 공유 숨김(`NSWindow.sharingType`), 시스템 버전/파일 다이얼로그 |
| 오디오 캡처 | `objc2-core-audio` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | 입력 장치 열거·핫플러그·Process Tap(macOS 14.4+) |
| Omi BLE | `objc2-core-bluetooth` (우선) 또는 `btleplug` (`0.13.7`) | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | CoreBluetooth 네이티브 GATT·`maximumWriteValueLengthForType:` 직접 조회. 크로스플랫폼이 불필요하므로 `objc2-core-bluetooth`를 1순위로 두고, 실기기 스파이크에서 제약이 나오면 `btleplug`(`MIT/Apache-2.0/BSD-3-Clause`)로 대체 검토 |
| 로컬 캘린더 | `objc2-event-kit` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | `EKEventStore` 읽기 전용 일정 조회 |

- **`unsafe` 격리(DA-3)**: `weft-core`의 `unsafe_code = "forbid"`는 그대로 유지한다. `apps/macos`는
  `unsafe_code = "deny"`를 기본으로 두고, macOS 시스템 프레임워크 FFI에 불가피한 `unsafe`만
  `apps/macos/src/platform/` 모듈의 최소 함수에 격리하며 안전 불변식 주석을 남긴다.
- **Linux 무파손(DA-1)**: 루트 `Cargo.toml`의 `default-members = ["crates/core", "crates/ffi", "crates/server"]`로
  Linux 호스트의 기본 워크스페이스 빌드·테스트가 `apps/macos`의 Apple 전용 의존성 때문에 깨지지 않게 한다.
- **버전 고정**: 최종 채택 크레이트 버전은 `apps/macos/Cargo.toml` 추가 시 `Cargo.lock`으로 정확히 고정한다.

## 2. 창 구조와 레이아웃 (`11-ui-guide.md` 정렬)

- **기본 구성**: 좌측 내비게이션 레일(고정폭 ~224px, `Opt+Cmd+S`로 토글) + 우측 독립 스크롤 작업 영역.
- **스크롤 규칙(필수)**: 우측 작업 영역과 좌·우 분할 목록/상세 패널(`기록`, `설정`, `메모리`, `태스크`, `질문하기`, `캘린더`)은 모두 `min_h_0().overflow_y_scroll()`로 내용이 길어도 잘리지 않고 자연스럽게 스크롤되어야 한다.
- **최소 창 크기**: `840 × 560` pt (기본 `1180 × 760` pt). 좁은 창에서도 버튼·상태 배지가 잘리지 않고 줄바꿈·스크롤된다.
- **내비게이션 순서**: `실시간`(녹음) → `기록`(목록·캘린더) → `메모리` → `태스크` → `질문하기` → 하단 `설정` / `Weft 정보`.
- **실시간 화면 중심 원칙**:
  - 주 동작(녹음 시작/중단)은 Lucide 아이콘과 함께 가장 뚜렷한 원형/알약 버튼 하나(`accent` 시작 / `recording` 중단)로 둔다.
  - 녹음 중 경과 시간(큰 고정폭 숫자), 입력 레벨 미터(dBFS), 선택 중인 **마이크 장치 드롭다운/목록(즉시 전환·새로고침)**을 실시간 화면에 직접 노출한다.
- **설정 구조 및 단순화 원칙(Android·macOS 공통)**:
  - 설정 항목을 한 줄에 평면으로 10개 이상 나열하지 않는다. `처리 · AI`, `오디오 · 기기`, `편집 · 자동화`, `데이터 · 정보` 4개 묶음(카드 그룹)으로 분류한다.
  - 각 설정 그룹·줄에는 **"무엇이 바뀌고 어떻게 동작하는지"**를 한 줄 평어 설명으로 함께 표시한다.
  - 색만으로 상태를 나누지 않고 아이콘 + 문구 배지로 나타낸다.
- **아이콘 규칙**:
  - Android([`11-ui-guide.md`](11-ui-guide.md) §7)와 동일하게 **Lucide**(`apps/macos/assets/icons/*.svg`, 24×24, stroke 2, round cap/join)를 바이너리에 내장(`AssetSource`)해 내비게이션·녹음 제어·기기 선택·대화 상세 동작 전반에 일관되게 사용한다.
- **오디오 재생 규칙**:
  - 원본 오디오 보관 설정(`7일`/`30일`/`직접 삭제`) 또는 대화 고정(`Pin`)으로 파일이 보존된 경우, 대화 상세 상단에서 전체 재생/중지할 수 있고 각 전사 구간의 시각 배지를 눌러 해당 시점부터 바로 재생한다.
- **상시 상태 배지**: 창 상단 헤더에 현재 **전송 정책**(`표준` / `사설망·로컬 전용` / `기기 내 완결`), **녹음 상태**(경과 시간), **대기열 요약**(실행/대기/보류)을 간결하게 표시한다.
- **라이트/다크 자동 대응**: 시스템 외관(`window.appearance()`)을 따르며 `11-ui-guide.md` §1의 색 역할(강조 인디고/코발트, 녹음/경고 앰버·레드, 보안 배지 시맨틱)을 유지한다.

## 3. macOS 시스템 메뉴 막대 (`menus.rs`, DD-15)

| 최상위 메뉴 | 필수 항목 및 표준 단축키 |
|-------------|--------------------------|
| `Weft` | `Weft에 관하여`(정보 페이지), `설정…`(`Cmd+,`), `Weft 가리기`(`Cmd+H`), `기타 가리기`(`Opt+Cmd+H`), `모두 보기`, `Weft 종료`(`Cmd+Q`, 녹음 중 확인) |
| `파일` | `녹음 시작 / 종료`(`Shift+Cmd+R`), `오디오/영상 파일 가져오기…`(`Cmd+O`), `백업 내보내기…`, `백업 가져오기…`, `창 닫기`(`Cmd+W`) |
| `편집` | `실행 취소`(`Cmd+Z`), `다시 실행`(`Shift+Cmd+Z`), `오려두기`(`Cmd+X`), `복사하기`(`Cmd+C`), `붙여넣기`(`Cmd+V`), `삭제`, `전체 선택`(`Cmd+A`), `찾기…`(`Cmd+F`), `전체 대화 복사`(`Shift+Cmd+C`) |
| `녹음` | `녹음 시작 / 종료`(`Shift+Cmd+R`), `일시 중지 / 재개`(`Shift+Cmd+P`), `북마크·메모 추가`(`Shift+Cmd+M`), `입력 소스` 하위 메뉴(`마이크`/`시스템 소리`/`마이크+시스템`/`Omi`), `전송 정책` 하위 메뉴(`표준`/`사설망·로컬 전용`/`기기 내 완결`) |
| `보기` | `실시간`(`Cmd+1`), `기록`(`Cmd+2`), `캘린더`(`Shift+Cmd+2`), `메모리`(`Cmd+3`), `태스크`(`Cmd+4`), `질문하기`(`Cmd+5`), `사이드바 보기/가리기`(`Opt+Cmd+S`), `화면 공유에서 창 숨기기`, `글자 크게/작게/기본`(`Cmd+=`/`Cmd+-`/`Cmd+0`), `전체 화면 시작/종료`(`Ctrl+Cmd+F`) |
| `윈도우` | `최소화`(`Cmd+M`), `확대/축소`, `모두 앞으로 가져오기`, `메인 창 열기` |
| `도움말` | `키보드 단축키`, `개인정보 고지`, `오픈소스 라이선스`, `Weft 정보` |

- `Cmd+M`은 macOS 표준 **창 최소화**로 보존한다. 북마크·메모는 `Shift+Cmd+M`을 쓴다.
- 입력 소스·전송 정책·화면 공유 숨김·사이드바 메뉴는 현재 상태와 체크 표시가 일치해야 한다.

## 4. Apple macOS HIG 기본 동작 배선 (DD-16)

1. **텍스트 입력/선택 공통 컴포넌트**:
   - 모든 입력란(검색, 메모, 대화 제목/요약 편집, 전사 조각 편집, 교정 사전, 질문 입력, 서버 URL, API 키)은 공통 텍스트 입력 컴포넌트를 써서 아래 동작을 일관되게 제공한다.
   - `Cmd+C`/`V`/`X`/`A`/`Z`/`Shift+Cmd+Z`, `Opt+←/→`(단어 이동), `Cmd+←/→`(줄 시작/끝), `Shift` 범위 선택, `Opt+Backspace`/`Cmd+Backspace`, 마우스 드래그 선택, 더블클릭 단어 선택, 트리플클릭 줄 선택, 우클릭 컨텍스트 메뉴(`복사`/`붙여넣기`/`오려두기`/`전체 선택`).
   - API 키·토큰 입력란은 붙여넣기·전체 선택·삭제를 허용하되 저장된 원문을 다시 노출하지 않는다.
2. **한글 IME 조합**:
   - 조합 중(`marked_text`) 백스페이스·화살표·Enter·단축키가 조합 문자를 깨뜨리거나 중복 확정하지 않게 `EntityInputHandler`(또는 OS 텍스트 입력 델리게이트) 경계에서 조합 상태를 존중한다.
3. **창·포커스·앱 수명주기**:
   - `Cmd+,`(설정), `Cmd+W`(메뉴 막대 상주 모드면 창만 숨김), Dock/메뉴 막대 클릭 시 창 복원, `Cmd+H`/`Opt+Cmd+H`(가리기), `Cmd+Q`(녹음 중 확인 대화상자), `Ctrl+Cmd+F`(전체 화면), `Esc`(모달·팝오버·검색 닫기), `Tab`/`Shift+Tab`(포커스 이동), `Enter`/`Space`(포커스 버튼 실행), `Cmd+F`(현재 화면 검색 포커스).

## 5. 정보(About) 페이지 (DD-17)

- 진입 경로: `Weft → Weft에 관하여`, `도움말 → Weft 정보`, `설정 → Weft 정보`.
- 표시 항목: Weft 아이콘, 버전(`CFBundleShortVersionString`/`versionName`), 빌드 코드(`CFBundleVersion`/`versionCode`), 빌드 커밋(`WEFT_BUILD_COMMIT`), 빌드 일자(`WEFT_BUILD_DATE`), 번들 ID(`org.weft.app`), 빌드 유형(`dev`/`release`), macOS 버전, CPU 아키텍처(`arm64`/`x86_64`), `전체 복사` 버튼, 오픈소스 라이선스 고지(`MIT`·`kbdevs/omibutfree`, `Apache-2.0` GPUI·TinyASR, `Lucide`).

## 6. 보안·개인정보 표시 원칙

- 메뉴 막대·WidgetKit에는 전사 원문, 대화 제목, 요약, 캘린더 일정 제목을 표시하지 않는다.
- `PrivateOnly`·`DeviceOnly`가 켜지면 허용되지 않는 백엔드/Fallback 항목을 잠금 아이콘+사유와 함께 비활성화한다.
- 화면 공유에서 창 숨김 토글(`NSWindow.sharingType = .none`)은 녹음·대화 상세 중 즉시 전환 가능해야 한다.

## 7. 다국어 (DA-16)

- 영어와 한국어를 기본 지원한다. `apps/macos/src/i18n.rs`에 모든 UI 문자열 키를 두고, 두 언어 키가 전수 일치하는 단위 테스트로 누락을 막는다.

## 8. 화면 변경 점검 체크리스트

- [ ] 시스템 메뉴 전 항목의 활성/비활성·체크 표시가 현재 상태와 일치한다.
- [ ] `Cmd+C`/`V`/`X`/`A`/`Z`/`Shift+Cmd+Z`/`F`/우클릭/단어·줄 이동/한글 IME가 동작한다.
- [ ] `Cmd+,`/`W`/`M`/`H`/`Q`/`Ctrl+Cmd+F`/`Esc`/`Tab`/Dock 복원이 동작한다.
- [ ] 정보 페이지에 버전·빌드 코드·빌드 커밋·빌드 일자와 `전체 복사`가 정확히 표시된다.
- [ ] 라이트/다크, 영어/한국어, 최소 창(`840×560`)·넓은 창(`1440×900`)에서 잘림·겹침이 없다.
- [ ] 키보드 포커스 링이 보이고 마우스 없이 핵심 흐름(녹음·마커·복사·설정)을 조작할 수 있다.
- [ ] 가짜 진행률·가짜 지표가 없고 `DeviceOnly`/`PrivateOnly` 배지가 상시 보인다.
