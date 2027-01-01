# Weft macOS WidgetKit 확장 (`WeftWidget.appex`)

`apps/macos/widget/`는 macOS 바탕화면·알림 센터용 네이티브 SwiftUI `WidgetKit` 확장 소스다(`DT-62`).
Android 위젯과 동일한 개인정보 원칙을 따르며, 전사 원문·제목·요약·캘린더 일정은 읽거나 표시하지 않는다.

## 파일 구성

- `WeftWidget.swift`: `WidgetBundle` 및 `.systemSmall`/`.systemMedium` 위젯 뷰, App Group JSON 로더, URL 액션(`weft://action/toggle-recording`, `weft://action/set-source/<mic|system|mic_and_system|omi_ble>`, `weft://action/start-recording?source=<mic|system|mic_and_system|omi_ble>`, `weft://open/queue`)
- `Info.plist`: `org.weft.app.widget` (`com.apple.widgetkit-extension`, 최소 macOS 14.4)
- `WeftWidget.entitlements`: 샌드박스 및 App Group `group.org.weft.app`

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
  "queue": { "active": 0, "queued": 0, "held": 0 }
}
```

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

- `AppIntents` 기반 `Button(intent:)`는 Xcode 빌드 시 AppIntents 메타데이터 추출 단계가 추가로 필요하므로, 현재 구현은 `Link(destination:)` 기반 커스텀 URL(`weft://action/toggle-recording`, `weft://action/set-source/...`, `weft://action/start-recording?source=...`, `weft://open/queue`)로 동작한다.
- 메인 앱의 원자적 파일 쓰기(`widget_bridge.rs`)와 `./build.sh build --platform macos`의 `.appex` 자동 번들링, `app_language` 전달은 연결 완료됐다. macOS 27 `chronod`는 `TeamIdentifier`/Apple 루트 서명이 없는 Ad-hoc 확장을 캐시에서 제외(`isApple? false`)하므로, 갤러리 노출에는 `WEFT_SIGNING_TEAM`·`WEFT_SIGNING_IDENTITY` 기반 서명 빌드가 필요하다(`DQ-6`). `WidgetCenter.shared.reloadAllTimelines()` 직접 호출은 서명 팀 환경에서 추가 연결한다.
