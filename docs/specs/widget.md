# 스펙: 홈 화면 위젯

구현은 `apps/android/app/src/main/kotlin/org/libreomi/app/widget/`다. 녹음을 켜고 끄는 규칙은
[`../03-architecture.md`](../03-architecture.md) §2의 `Recorder`가, 기기 값은
[`device-status.md`](device-status.md)가 정한다.

## 범위

Android와 macOS 모두 **3종 위젯**을 동등하게 제공한다(`WF-03`):

1. **녹음·상태 위젯 (`StatusWidget` / `WeftStatusWidget`)**: 녹음 상태·입력 소스 전환 배지·녹음 토글 버튼·**대기열 요약 1줄(`진행 N · 대기 M · 보류 K`)**·기기/밀린 녹음 상태.
2. **처리 대기열 위젯 (`QueueWidget` / `WeftQueueWidget`)**: 대기열 진행률·ETA·진행/대기/보류 건수 및 보류 안내, 탭 시 `처리 대기열` 화면 직행.
3. **빠른 녹음 위젯 (`QuickRecordWidget` / `WeftQuickRecordWidget`)**: 컴팩트(1×1/2×1, `.systemSmall`) 원탭 녹음 시작/중지 + 현재 입력 소스 표시.

잠금 화면 위젯, 빠른 설정 타일, iOS 위젯은 다루지 않는다.

## 동작 계약

1. **상태.** 듣는 중, 준비하는 중, 마무리하는 중, Omi를 기다리는 중, 녹음 꺼짐(일시 중지), 듣고 있지 않음,
   녹음할 수 없음. 세션이 돌고 있을 때만 "듣는 중"이다. 전사 연결이 끊겨도 녹음은 이어지므로 "듣는 중"이다.
2. **버튼 및 입력 소스.** 듣는 중이거나 기다리는 중이면 끄기, 아니면 켜기다. `Settings.widget_input_source` (`"omi"` | `"phone_mic"`, 기본 `"omi"`, 앱 `설정` → `오디오 · 기기`의 `위젯 기본 입력 소스`와 연동)에 따라 Omi 또는 휴대폰 마이크로 녹음을 시작하며, 폭 180dp 이상(`WIDE_DP = 180`, 예: 4×1 이상) 위젯에서는 입력 소스 배지(`SOURCE_TOGGLE`)를 눌러 `Omi` ↔ `휴대폰 마이크`를 바로 전환할 수 있다(`canToggleWidgetSource`: 녹음·시작·종료·대기 중에는 전환을 잠근다). `canStartWidgetSource` 기준(Omi: 저장된 기기 + 블루투스 권한, 휴대폰 마이크: 마이크 권한)을 충족하지 못하면 앱을 연다. 켜기와 끄기는 색과 그림이 함께 다르고, 접근성 이름에 할 일이 있다.
3. **켜기.** 앱이 죽어 있어도 켤 수 있다. 연결돼 있지 않으면 서비스를 띄워 기다린다. 서비스가 막히면 "녹음할
   수 없음"으로 보이고 알림이 뜨며, 앱을 열면 이유가 있다. 녹음 중으로 보이지 않는다.
4. **줄.** `StatusWidget`은 대기열 요약(`진행 N · 대기 M · 보류 K`, 1건 이상이면 4×1에서도 밀리지 않고 표시), 밀린 녹음의 길이, Omi 배터리/최근 확인 또는 휴대폰 마이크 준비 상태를 높이와 글자 크기에 따라 1–3줄로 보인다. `QueueWidget`은 진행률·ETA·진행/대기/보류 건수를 표시한다.
5. **누르는 곳.** 밀린 녹음 줄은 `SD_CARD`, 대기열 요약 줄 및 `QueueWidget`은 `QUEUE`, 나머지는 `LIVE`를 연다. 밖에서 온 화면 이름은 이 셋만 받는다.
6. **크기.** `StatusWidget`은 기본 4×1이고, 폭이 180dp보다 좁으면 버튼만 남고 버튼의 접근성 이름이 상태까지 말한다. `QueueWidget`은 높이·글자 크기에 따라 보조 줄(`detail`)을 보여 주며, `QuickRecordWidget`은 폭(`quickRecordLayout`)에 따라 컴팩트(1×1)/와이드(2×1)로 전환된다.
7. **갱신.** 상태가 바뀔 때 앱이 밀어 넣는다. 놓을 때, 크기나 시스템 언어가 바뀔 때, 재부팅한 뒤에는 시스템이
   앱을 깨워 다시 그린다. 앱의 언어 설정을 따른다.
8. **프로세스가 죽으면.** 듣는 중이었으면 시스템이 녹음 서비스를 다시 띄우고, 깨어난 앱이 위젯을 바로잡는다.
   녹음을 저절로 다시 시작하지는 않는다. 30분 주기 갱신은 이것마저 실패했을 때의 안전망이다.
9. **개인정보.** 전사 내용, 제목, 요약, 기기의 이름과 주소를 보이지 않는다.

## 방식을 고른 이유

- **RemoteViews.** 계획은 Jetpack Glance였다. Glance는 갱신을 WorkManager의 세션으로 돌려 의존성과 지연이
  늘고, 이 위젯은 글 네 줄과 버튼 하나다. `AppWidgetManager.updateAppWidget`은 바로 반영된다.
- **서비스 시작.** 위젯을 누른 것은 뒤에서 포그라운드 서비스를 시작할 수 있는
  [예외](https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start)다(2026-12-25
  확인). 앱이 죽어 있으면 `startService`는 거절되고 `startForegroundService`만 된다(Android 15 에뮬레이터).
  뒤쪽은 `startForeground`가 거절되면 앱이 죽으므로 권한이 있는 Omi 녹음에만 쓴다.
- Android 15부터는 앱을 강제 종료하면 시스템이 위젯을 회색으로 가린다. 앱을 열면 풀린다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| 상태에서 표시와 버튼으로 가는 규칙 | `WidgetStateTest` |
| 크기, 글자 200%, 라이트와 다크, 두 언어에서 잘리지 않음. 좁은 위젯의 접근성 이름·`QueueWidget`·`QuickRecordWidget` | `StatusWidgetTest`(에뮬레이터) |
| 앱이 뒤에 있거나 죽었을 때 켜기와 끄기, 듣는 중 프로세스 종료, 재부팅 | 에뮬레이터에서 직접 |
| 실제 Omi로 켜고 끄기, 화면 잠금, 폴더블의 두 화면 | 실기기([`../09-device-verification.md`](../09-device-verification.md) §12.5–12.6) |

## macOS 네이티브 WidgetKit 확장 (`DT-62`)

구현은 `apps/macos/widget/`(`WeftWidget.swift`, `Info.plist`, `WeftWidget.entitlements`, `README.md`)다.
번들 ID는 `org.weft.app.widget`(`com.apple.widgetkit-extension`, 최소 macOS 14.4)이며, 서명 빌드에서
`Weft.app/Contents/PlugIns/WeftWidget.appex`에 번들링한다(DQ-6).

- **지원 위젯 및 크기 (`WidgetBundle` 3종).** `WeftStatusWidget`(`.systemSmall`·`.systemMedium`: 녹음 상태·입력 소스 선택·전송 정책 배지·대기열 요약·녹음 토글), `WeftQueueWidget`(`.systemSmall`·`.systemMedium`: 대기열 진행률·ETA·진행/대기/보류 건수·`weft://open/queue`), `WeftQuickRecordWidget`(`.systemSmall`: 원탭 녹음 시작/중지 + 현재 입력 소스).
- **공유 스냅샷.** App Group `group.org.weft.app` 컨테이너(또는 로컬 개발 서명 폴백 `~/Library/Application Support/Weft/widget_state.json`)에서 아래 비민감 필드만 읽는다(`apps/macos/src/platform/menubar.rs` `WidgetSnapshot`과 동일 스키마). 파일이 없거나 손상되면 대기 상태(`.idle`)로 표시하고, 녹음 중 1분·대기 중 15분 주기 갱신을 안전망으로 둔다.

  ```json
  {
    "recording": false,
    "paused": false,
    "elapsed_seconds": 0,
    "egress_policy": "standard",
    "input_source": "mic",
    "app_language": "ko",
    "queue": { "active": 0, "queued": 0, "held": 0, "progress_pct": 42, "eta_seconds": 180 }
  }
  ```

  `queue.progress_pct`(0–100 클램프)와 `queue.eta_seconds`(양수 초)는 선택 필드이며, 진행 중 작업이 없으면 직렬화 시 생략되고 누락된 구버전 JSON도 하위 호환으로 읽는다. `app_language`(`"ko"`/`"en"`, 생략 시 OS 로케일 폴백)는 앱 내 언어 전환을 위젯 문구에도 반영한다.

- **개인정보 불변식.** 전사 원문, 대화 제목, 요약, 캘린더 일정은 스냅샷 모델·UI 어디에도 포함하지 않는다. 알 수 없는 `egress_policy` 값은 `standard`로 폴백하지 않고 `"정책 확인 필요"`로 표시한다.
- **배경화면/모노크롬 렌더링 모드 대응 (`widgetRenderingMode`).** macOS 바탕화면 비활성(desaturated `.vibrant`)·색조(`.accented`) 모드에서는 불투명 채움 배경(`card`, `mauve`, `recording`)이 단색 밝은 판으로 납작해져 위 글자·아이콘을 가린다. 따라서 3종 위젯(5개 레이아웃) 모두 `@Environment(\.widgetRenderingMode)`를 읽어:
  - `.fullColor`: 기존 Catppuccin Latte/Mocha·Mauve 및 `card`/`hairline` 불투명 표면 토큰을 사용한다(Light 모드 대비 확보, `standard` 배지 `opacity 0.10`으로 AA 4.5:1 이상 충족, `일시 중지` 버튼은 톤다운 `warn` 컨테이너+테두리로 활성 `녹음 중`과 구분, 진행률 없으면 막대 숨김, 대기 중 `00:00` 숨김).
  - `.vibrant` / `.accented`: `containerBackground`는 선언적 `palette.base`를 유지해 시스템의 유리/배경 전환에 맡기고, 카드·배지·비선택 칩은 테두리 중첩(`Border Soup`)을 피해 저투명 톤 판(`opacity 0.06–0.11`)만 쓴다. 윤곽선(`>= 1.0pt`)은 주 동작 버튼·선택 칩 등 핵심 조작부에만 쓰고, `.widgetAccentable()`은 실시간/긴급 요소(활성 녹음 버튼의 테두리·아이콘·텍스트·경과 시간 통일 강조, 보류 경고, 진행률 수치/막대, 미상 정책 경고 아이콘, 선택 칩 표시)에 부여한다. 활성 녹음 중에는 `Text(..., style: .timer)`로 실시간 카운트업하고 `일시 중지` 중에는 고정 시각으로 멈춘다.
- **URL 액션 및 입력 소스 전환 (`PF-10`).** `Link(destination:)`(및 `SmallStatus` `.widgetURL(open/main)`, `QuickRecord` `.widgetURL(toggle-recording)`)로 `weft://action/toggle-recording`, `weft://action/set-source/<mic|system|mic_and_system|omi_ble>`(`MediumStatus` 4개 칩, **위젯은 녹음 중 4개 칩 전체 잠금·WCAG AA 대비 유지·자물쇠 표시**, 반면 macOS 메뉴 막대는 다음 녹음용 사전 선택 허용), `weft://action/start-recording?source=...`(메뉴 막대용), `weft://open/queue`, `weft://open/main`을 메인 앱으로 전달한다. `parse_weft_url`은 대소문자·끝 슬래시를 정규화하고 알 수 없는 소스·빈 쿼리·중복/추가 파라미터·제어 문자·프래그먼트를 거부한다. 메뉴 막대(`NSMenu`)의 `입력 소스` 서브메뉴(체크 표시·`선택한 소스로 녹음 시작`·소스별 즉시 시작), WidgetKit `.systemSmall`(현재 소스 상시 표시)/`.systemMedium`(4개 소스 선택 칩), 앱 설정(`일반` → `위젯 기본 입력 소스`)이 동일한 입력 소스 상태를 공유한다.
- **서명 및 현재 상태(실측 2027-01-01).** `./build.sh build --platform macos --mode release`가 `WeftWidget.appex`를 자동 번들링·서명하고 `widget_bridge.rs`가 `widget_state.json`을 원자적으로 갱신하며, `pluginkit -m -v -i org.weft.app.widget` 등록까지 확인됐다. 다만 macOS 27 `chronod`는 `TeamIdentifier`·Apple 루트 서명이 없는 로컬 Ad-hoc 확장을 `purging instead because we shouldn't cache it ... isApple? false`로 캐시에서 제외한다(`DQ-6`·`PA-4`). 로컬 Ad-hoc 환경에서는 메뉴 막대 위젯을 기본 경로로 사용하고, 알림 센터·바탕화면 위젯 갤러리 노출에는 `Apple Development` / `Developer ID` 서명 팀 빌드가 필요하다. `WidgetCenter.shared.reloadAllTimelines()` 직접 호출은 서명 팀 확보 후 연결한다.

## 미결 사항

- 제조사의 절전 정책이 위젯의 방송을 늦추는지는 실기기로 봐야 한다.
- macOS WidgetKit `.appex`의 알림 센터·바탕화면 실기기(.accented 틴팅 포함) 확인은 로컬 Apple Developer 서명 팀이 있는 환경에서 진행한다(DQ-6). 스냅샷 기준 시각(`snapshot_at_epoch_ms`) 추가 및 `WidgetCenter.shared.reloadAllTimelines()` 직접 호출은 서명 팀 확보 후 연결한다.
