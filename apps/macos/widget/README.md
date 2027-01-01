# Weft macOS WidgetKit 확장 (`WeftWidget.appex`)

`apps/macos/widget/`는 macOS 바탕화면·알림 센터용 네이티브 SwiftUI `WidgetKit` 확장 소스다(`DT-62`).
Android 위젯과 동일한 개인정보 원칙을 따르며, 전사 원문·제목·요약·캘린더 일정은 읽거나 표시하지 않는다.

## 파일 구성

- `WeftWidget.swift`: `WeftWidgetBundle` **3종 위젯**(`WeftStatusWidget` · `WeftQueueWidget` · `WeftQuickRecordWidget`), App Group JSON 로더, 렌더링 모드 적응형 스타일(`.fullColor` / `.vibrant` / `.accented`), URL 액션(`weft://action/toggle-recording`, `weft://action/pause-resume`, `weft://action/set-source/<mic|system|mic_and_system|omi_ble>`, `weft://action/start-recording?source=<mic|system|mic_and_system|omi_ble>`, `weft://open/queue`, `weft://open/main`)
  - ① `WeftStatusWidget` (`org.weft.app.widget.status`, `.systemSmall`·`.systemMedium`): 녹음 상태·(활성 녹음 중 실시간 `.timer`, 일시 중지 시 고정 시각)·선택 소스·전송 정책 배지·녹음 토글 + 대기열 요약(Small 1줄 · Medium `QueueCountsRow` 및 선택 진행률/ETA 1줄·4개 `set-source` 선택 칩, 녹음 중 변경 잠금)
  - ② `WeftQueueWidget` (`org.weft.app.widget.queue`, `.systemSmall`·`.systemMedium`): 진행/대기/보류 건수(`QueueCountsRow`), 캡슐 진행률 막대(`WidgetProgressBar`, 진행률 없으면 숨김), ETA(`약 N분`), 보류 안내, `weft://open/queue`
  - ③ `WeftQuickRecordWidget` (`org.weft.app.widget.quick-record`, `.systemSmall`): 원탭 녹음 시작/중지 + 현재 선택 소스 + 전송 정책 배지
- `Info.plist`: `org.weft.app.widget` (`com.apple.widgetkit-extension`, 최소 macOS 14.4)
- `WeftWidget.entitlements`: 샌드박스 및 App Group `group.org.weft.app`
- `WeftWidget.local.entitlements`: 로컬 Ad-hoc 개발 서명용 최소 권한(`~/Library/Application Support/Weft/widget_state.json` 단일 파일 읽기 전용)

## 렌더링 모드 대응 (바탕화면 비활성/색조)

- **`.fullColor`**: Catppuccin Latte/Mocha·Mauve 및 `card`/`hairline` 불투명 표면 토큰을 사용하며, `일시 중지` 버튼은 톤다운된 `warn` 컨테이너+테두리로 활성 `녹음 중`(`#D20F39`)보다 과하게 튀지 않게 조절한다.
- **`.vibrant` / `.accented`**: `containerBackground`는 선언적 `palette.base`를 유지해 시스템 유리 전환(깜빡임 방지)에 맡기고, 내부 카드·배지·비선택 칩은 테두리 중첩 없이 저투명 톤 판(`opacity 0.06–0.11`)만 쓴다. 윤곽선(`>= 1.0pt`)은 주 동작 버튼·선택 칩에만 두며, `.widgetAccentable()`은 실시간/긴급 요소(활성 녹음 아이콘·텍스트·경과 시간·테두리, 보류 경고, 진행률 수치/막대, `device_only`/미상 정책 배지 아이콘, 선택 칩 표시)에 일관되게 부여해 `.accented` 모드에서도 버튼 내부가 쪼개지지 않는다.

## 공유 상태 스냅샷

App Group `group.org.weft.app` 컨테이너의 `widget_state.json`에서 비민감 필드만 읽는다.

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

`progress_pct`(0–100 클램프)와 `eta_seconds`(양수 초)는 선택 필드이며, 진행 중 작업이 없으면 JSON에서 생략되고 구버전 스냅샷(누락)도 하위 호환 역직렬화된다. 세 위젯 모두 `app_language`(`"ko"`/`"en"`) 전환을 따르며, 알 수 없는 `egress_policy`는 `standard`로 폴백하지 않고 `"정책 확인 필요"`로 표시한다.

## 빌드 및 서명 안내 (DQ-6)

- **로컬 개발 서명 빌드(기본):** `./build.sh build --platform macos --mode release`가 `swiftc`로 `WeftWidget.appex`를 컴파일해 `Weft.app/Contents/PlugIns/WeftWidget.appex`에 자동 번들링한다. 이때 `WeftWidget.local.entitlements`(최소 권한: `~/Library/Application Support/Weft/widget_state.json` 단일 파일 읽기 전용, `weft.db` 접근 불가)로 확장 → 메인 앱 순으로 서명한다.
- **유료 팀/App Group 서명 빌드:** `WEFT_SIGNING_TEAM` 및 `WEFT_SIGNING_IDENTITY`를 설정하면 `WeftWidget.entitlements`(App Group `group.org.weft.app`)로 서명한다.
- **등록 확인:** `Weft.app`을 `/Applications/Weft.app`에 설치·실행한 뒤 `pluginkit -m -v -i org.weft.app.widget`으로 등록 상태를 확인한다.
- **버전 동기화:** `Info.plist`의 `CFBundleShortVersionString`/`CFBundleVersion`은 `apps/macos/Info.plist.in`과 맞춘다.

## 타입 체크(로컬)

Xcode 프로젝트 없이 macOS SDK만으로 Swift 타입 검사를 수행할 수 있다.

```bash
xcrun swiftc -typecheck -parse-as-library \
  -target arm64-apple-macosx14.4 \
  apps/macos/widget/WeftWidget.swift
```

## 참고

- `AppIntents` 기반 `Button(intent:)`는 Xcode 빌드 시 AppIntents 메타데이터 추출 단계가 추가로 필요하므로, 현재 구현은 `Link(destination:)` 기반 커스텀 URL(`weft://action/toggle-recording`, `weft://action/pause-resume`, `weft://action/set-source/...`, `weft://action/start-recording?source=...`, `weft://open/queue`, `weft://open/main`)로 동작한다.
- 메인 앱의 원자적 파일 쓰기(`widget_bridge.rs`)와 `./build.sh build --platform macos`의 `.appex` 자동 번들링, `app_language` 전달은 연결 완료됐다. macOS 27 `chronod`는 `TeamIdentifier`/Apple 루트 서명이 없는 Ad-hoc 확장을 캐시에서 제외(`isApple? false`)하므로, 갤러리 노출에는 `WEFT_SIGNING_TEAM`·`WEFT_SIGNING_IDENTITY` 기반 서명 빌드가 필요하다(`DQ-6`). `WidgetCenter.shared.reloadAllTimelines()` 직접 호출은 서명 팀 환경에서 추가 연결한다.
