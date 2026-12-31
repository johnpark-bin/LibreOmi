# Weft macOS WidgetKit 확장 (`WeftWidget.appex`)

`apps/macos/widget/`는 macOS 바탕화면·알림 센터용 네이티브 SwiftUI `WidgetKit` 확장 소스다(`DT-62`).
Android 위젯과 동일한 개인정보 원칙을 따르며, 전사 원문·제목·요약·캘린더 일정은 읽거나 표시하지 않는다.

## 파일 구성

- `WeftWidget.swift`: `WidgetBundle` 및 `.systemSmall`/`.systemMedium` 위젯 뷰, App Group JSON 로더, URL 액션(`weft://action/toggle-recording`, `weft://open/queue`)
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
  "queue": { "active": 0, "queued": 0, "held": 0 }
}
```

## 빌드 및 서명 안내 (DQ-6)

- **로컬 Ad-hoc 빌드(기본):** Apple Developer 서명 팀이 없는 환경에서는 메뉴 막대 위젯만 포함된 `Weft.app`을 그대로 사용한다.
- **WidgetKit `.appex` 번들링:** 바탕화면·알림 센터에 위젯을 등록하려면 소유자의 로컬 Apple Developer 서명 팀과 App Group(`group.org.weft.app`) 권한이 필요하다.
  1. 메인 앱(`org.weft.app`)과 위젯 확장(`org.weft.app.widget`) 모두에 동일한 서명 팀과 App Group `group.org.weft.app` entitlement를 적용한다.
  2. Xcode 타깃(또는 후속 `build.sh --platform macos` 통합 단계)에서 `WeftWidget.swift`, `Info.plist`, `WeftWidget.entitlements`로 `WeftWidget.appex`를 빌드한다.
  3. 산출물을 `Weft.app/Contents/PlugIns/WeftWidget.appex`에 복사하고 확장 → 메인 앱 순서로 서명한다.
  4. `Weft.app`을 한 번 실행해 macOS `pluginkit`/WidgetKit에 확장을 등록한 뒤 알림 센터·바탕화면 위젯 목록에서 추가한다.
- **버전 동기화:** `Info.plist`의 `CFBundleShortVersionString`/`CFBundleVersion`은 `apps/macos/Info.plist.in`과 맞춘다.

## 타입 체크(로컬)

Xcode 프로젝트 없이 macOS SDK만으로 Swift 타입 검사를 수행할 수 있다.

```bash
xcrun swiftc -typecheck -parse-as-library \
  -target arm64-apple-macosx14.4 \
  apps/macos/widget/WeftWidget.swift
```

## 참고

- `AppIntents` 기반 `Button(intent:)`는 Xcode 빌드 시 AppIntents 메타데이터 추출 단계가 추가로 필요하므로, 현재 구현은 `Link(destination:)` 기반 커스텀 URL(`weft://action/toggle-recording`, `weft://open/queue`)로 동작한다.
- 메인 앱의 App Group 원자적 파일 쓰기(`widget_bridge.rs`), `WidgetCenter.shared.reloadAllTimelines()`, `build.sh --platform macos` 선택적 `.appex` 번들링은 별도 작업에서 연결한다.
