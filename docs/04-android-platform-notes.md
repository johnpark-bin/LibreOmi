# 04 — Android 플랫폼 노트

Android 앱(`apps/android`)의 도구, SDK, 권한, 포그라운드 서비스와 iOS 셸의 빌드다. Flutter 앱의 노트는
[`6631a3c`](https://github.com/johnpark-bin/Weft/blob/6631a3c/docs/04-android-platform-notes.md)에 있다.

## 1. 도구 준비

버전의 원본은 `mise.toml`과 `apps/android`의 Gradle 파일이다.

| 도구 | 버전 | 비고 |
|------|------|------|
| JDK | Temurin 17 | `mise.toml`. Gradle이 `JAVA_HOME`을 읽는다 |
| Rust, cargo-ndk | `mise.toml` | 코어, 바인딩, 서버 |
| Android SDK | platform 37.2, build-tools 36.0.0, platform-tools | compileSdk는 `apps/android/app/build.gradle.kts`에서 읽는다 |
| NDK | 28.2.13676358 | `mise.toml`의 `ANDROID_NDK_VERSION`과 같아야 한다 |
| Android 폰 | 8.0 이상, 12 이상 권장 | 에뮬레이터로는 실제 BLE를 확인할 수 없다 |

SDK는 mise가 설치하지 않으므로 컴퓨터마다 한 번 설치한다(macOS).

```bash
mise trust && mise install
brew install --cask android-commandlinetools
export ANDROID_HOME="$HOME/Library/Android/sdk"
sdkmanager --sdk_root="$ANDROID_HOME" "platform-tools" "platforms;android-37.2" "build-tools;36.0.0" "ndk;28.2.13676358"
```

`ANDROID_HOME`이 없으면 `mise.toml`이 위 경로를 넣는다. Linux에서는 직접 지정한다.

## 2. SDK 버전

- `minSdk 26`: 알림 채널이 이때 생겼다. 더 낮추면 권한 분기만 늘고 얻는 기기는 거의 없다.
- `targetSdk 35`: 올리면 권한, 백그라운드, 화면 가장자리 동작이 바뀌므로 실기기 확인과 함께 올린다.
- `compileSdk 37.2`: AndroidX가 요구하는 값을 따른다. 동작에는 영향이 없다.
- ABI는 arm64-v8a만 넣는다. 지원하는 폰이 모두 arm64다.

## 3. 권한

매니페스트가 원본이다. 처음 켤 때 한꺼번에 묻지 않고 쓰는 시점에 요청하며(`ui/Permissions.kt`), 전체 권한 상태 확인·직접 요청·시스템 설정 이동은 `설정 → 데이터 · 앱 → 권한 관리`(`ui/PermissionsScreen.kt`, `Routes.PERMISSIONS`)에서 한 번에 관리한다.

| 권한 | API | 이유 |
|------|-----|------|
| `BLUETOOTH_SCAN`(`neverForLocation`), `BLUETOOTH_CONNECT` | 31 이상 | Omi 찾기와 연결 |
| `ACCESS_FINE_LOCATION`, `BLUETOOTH`, `BLUETOOTH_ADMIN` | 30 이하 | 이 버전은 BLE 스캔에 위치 권한이 필요하다. 위치는 읽지 않는다 |
| `RECORD_AUDIO` | 전부 | 휴대폰 마이크 녹음을 고를 때만 |
| `READ_CALENDAR` | 전부 | 로컬 캘린더 표시를 켤 때만(선택, 거부해도 기록 캘린더 동작) |
| `POST_NOTIFICATIONS` | 33 이상 | 녹음 알림, 답변, 리마인더 |
| `FOREGROUND_SERVICE_*` | 34 이상 | 서비스 유형마다 하나씩(§4) |
| `REQUEST_IGNORE_BATTERY_OPTIMIZATIONS` | 전부 | 앱이 뒤에 있을 때 다시 연결돼도 녹음을 시작하려면 필요하다. 사용자가 고른다 |
| `SCHEDULE_EXACT_ALARM` | 31 이상 | 정확한 리마인더를 켤 때만. Android 14부터 기본이 거부다 |
| `RECEIVE_BOOT_COMPLETED` | 전부 | 재부팅 뒤 리마인더를 다시 걸고 켜 둔 MCP를 연다 |
| `WAKE_LOCK`, `VIBRATE`, `INTERNET`, `ACCESS_NETWORK_STATE` | 전부 | 녹음 중 깨어 있기, 진동, 고른 업체로의 전송과 모델 내려받기 |

`USE_EXACT_ALARM`은 알람·달력 앱에만 허용되므로 쓰지 않는다. `MANAGE_EXTERNAL_STORAGE`도 쓰지 않고 폴더는
시스템 폴더 선택기로 받는다.

## 4. 포그라운드 서비스

| 서비스 | 유형 | 도는 동안 |
|--------|------|-----------|
| `RecordingService` | `connectedDevice`, `microphone` | 녹음 중. 부분 wake lock을 잡는다 |
| `SyncService` | `connectedDevice` | 밀린 녹음을 옮기는 동안 |
| `McpService` | `specialUse` | MCP를 켜 둔 동안. 근거는 [`specs/mcp.md`](specs/mcp.md) |
| WorkManager | `dataSync` | 모델을 내려받는 동안 |

- Android 12부터 앱이 뒤에 있으면 서비스를 시작할 수 없다. Omi가 뒤에서 다시 연결될 때 녹음하려면 배터리
  최적화에서 빠져 있어야 한다.
- Android 14부터 `microphone` 유형은 앱이 앞에 있을 때만 시작할 수 있다. Omi 물리 버튼의 녹음 토글은 위젯 소스와 분리된 `button_toggle_source`(기본 `"omi"` = `connectedDevice`)를 따르며, `"phone_mic"` 선택 시 백그라운드에서 막히면 `SecurityException` 없이 `recording_alerts` 채널의 1탭 포그라운드 알림으로 폴백한다.
- `specialUse`는 시간 제한이 없고 `BOOT_COMPLETED`에서 시작할 수 있다. wake lock은 배터리 때문에 잡지 않는다.

## 5. BLE

프로토콜은 [`05-omi-ble-protocol.md`](05-omi-ble-protocol.md)에 있다. Android에서 주의할 것만 적는다.

- MTU 512를 서비스 탐색보다 먼저 요청한다. 순서가 바뀌면 탐색이 멈추는 폰이 있다. 86보다 작으면 연결하지 않는다.
- GATT 요청은 한 번에 하나만 보낸다(`GattQueue`).
- 재연결은 `autoConnect`로 시스템에 맡긴다. 폰을 다시 켠 뒤에는 주소 유형을 몰라 `autoConnect`가 붙지 않으므로
  먼저 광고를 본다.
- 직접 연결할 때 GATT 오류 133과 257은 흔하므로 다시 시도한다.
- 스캔은 30초에 5번을 넘으면 시스템이 막는다.

## 6. 알림과 리마인더

- 채널은 `platform/Notifications.kt`에 있다. 녹음과 MCP는 조용하고, 답변·리마인더·녹음 알림(`recording_alerts`, 백그라운드 `PHONE_MIC` 차단 시 1탭 포그라운드 시작 유도)은 중요도가 높다(`IMPORTANCE_HIGH`).
- 리마인더는 기본이 부정확 알람이라 몇 분 늦을 수 있다. 정확한 알람은 설정에서 켜고 권한이 있을 때만 쓰며,
  예약할 때마다 권한을 다시 본다.

## 7. 네이티브 라이브러리

- 코어(`liblibreomi.so`)는 `build.sh`가 먼저 만든다. Gradle만 돌리면 없는 채로 APK가 만들어지고 앱이 켜지다 꺼진다.
- sherpa-onnx는 Maven에 없어 Gradle이 AAR을 받아 SHA-256을 확인한다.
- release는 R8로 줄인다. JNI로 부르는 클래스의 유지 규칙은 `proguard-rules.pro`에 있다.

## 8. 저장 위치

앱 전용 `files/` 아래의 `core/`에 데이터베이스와 녹음, `models/`에 온디바이스 모델, `ble-captures/`에 BLE 기록이 있다.
Markdown은 사용자가 고른 폴더에 쓴다.

## 9. 비밀과 백업

- API 키와 토큰은 Android Keystore의 키로 암호화한다(`platform/KeystoreSecrets.kt`).
- `allowBackup="false"`다. Android 12부터는 이것만으로 기기 간 이전을 막지 못해
  `res/xml/data_extraction_rules.xml`에서도 모두 뺀다. 옮기려면 앱의 JSON 백업을 쓴다.

## 10. 절전과 폴더블 연속성

Doze 중에는 네트워크가 미뤄질 수 있어 전사와 요약은 대기열에서 다시 시도한다. 삼성, 샤오미 같은 제조사는 따로
앱을 멈추므로 배터리 최적화 예외와 제조사 설정을 안내한다(`ui/BatteryScreen.kt`).

- **Galaxy Fold 펼침 → 접힘 연속성**: `MainActivity`는 `resizeableActivity="true"`와
  `configChanges="orientation|screenSize|screenLayout|smallestScreenSize|keyboard|keyboardHidden|navigation"`
  (`locale`·`layoutDirection`·`uiMode` 제외)을 유지하고, `onConfigurationChanged` 틱·`ON_RESUME` 틱·
  `WindowMetricsCalculator.computeCurrentWindowMetrics`를 결합해 커버 화면 복귀 시 즉시 `Compact` 1패인으로 재정리한다.
- **삼성 One UI OS 제약 안내**: Galaxy Fold 기본 설정에서는 기기를 접으면 화면이 잠기고 잠금 해제 시 앱이 백그라운드로
  내려갈 수 있다. 이는 앱이 우회할 수 없는 OS 동작이므로 커버 화면에서도 Weft를 계속 보려면
  **`설정 → 디스플레이 → 커버 화면에서 앱 계속 사용`**에서 Weft를 허용해야 한다(`PermissionsScreen` 안내 연결됨).

## 11. iOS 셸

`apps/ios`는 코어를 링크한 최소 Swift 앱이고 서명 없이 빌드되는 상태만 유지한다. 최소 버전은 iOS 17이다.

- macOS와 Xcode가 필요하다. `xcodebuild -downloadPlatform iOS`로 iOS 플랫폼을 한 번 받는다. 없으면
  `iOS <버전> is not installed`로 실패한다.
- `./build.sh build --platform ios`로 빌드한다. 시뮬레이터용은 `LIBREOMI_IOS_SDK=iphonesimulator`를 준다.
- Xcode로 열기 전에 한 번 빌드해야 코어와 Swift 바인딩이 생긴다.
