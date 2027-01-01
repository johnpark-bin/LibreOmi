# 스펙: 공통 빌드 진입점

사용법은 [`../manual/build.md`](../manual/build.md)에 있다. 이 문서는 `build.sh`가 지켜야 할 계약이다.

## 범위

- macOS와 Linux 호스트에서 `./build.sh`로 빌드, 실행, 설치, 정리, 테스트를 한다. `scripts/release.sh`도
  같은 명령을 쓴다.
- 대상은 `app`(Android 앱, macOS GPUI 앱, iOS 셸), `core`(Rust 코어와 바인딩), `server`(자체 서버)다. `app`의 플랫폼은
  `android`(지원), `macos`(macOS 전용, `Weft.app` 번들), `ios`(서명 없는 빌드 확인)다. `core`와 `server`는 `build`와 `test`만 받는다. 2026-12-25까지는
  `app`이 Flutter 앱, `next`가 지금의 `app`이었다.

다음은 이 프로젝트에 해당하지 않아 넣지 않았다.

| 제외 | 이유 | 다시 검토할 때 |
|------|------|----------------|
| `build.ps1` | Windows 개발 환경을 지원하지 않는다. `mise.toml`과 SDK 절차가 macOS·Linux 기준이고 확인할 호스트도 없다 | Windows를 개발 호스트로 지원하기로 할 때 |
| `--format docker`, `--push` | 자체 서버는 Mac에서 직접 실행한다 | 컨테이너로 배포할 서버가 생길 때 |
| `--format dmg` | `--format dmg` 배포 패키징은 요청 시 추가한다. macOS GPUI 앱 빌드(`--platform macos`, `target/macos/Weft.app`)는 지원한다 | `--format dmg` 배포 요청 시 |
| `--format aab` | Play에 배포하지 않는다 | Play에 배포하기로 할 때 |
| `clean` | `cargo clean`과 `gradlew clean`이 한다 | — |
| iOS `run`, `install` | iOS는 지원 대상이 아니고 서명 팀이 저장소에 없다 ([`04`](../04-android-platform-notes.md) §11) | iOS를 지원하기로 할 때 |

## 동작 계약

1. `<명령> [옵션]` 형식이다. 기본값은 `--target app`, `--platform android`, `--mode dev`다. `test`는 대상을 생략하면 세
   대상을 모두 돌린다.
2. `--help`는 도구를 찾기 전에 출력한다. 잘못된 명령·옵션·조합은 가능한 값을 알리고 2로, 실행
   실패는 1로 끝난다. 명령이 쓰지 않는 옵션도 오류다.
3. 선택한 작업에 필요한 도구만 점검한다. 버전은 `mise.toml`, compileSdk는
   `apps/android/app/build.gradle.kts`에서 읽는다. 시스템 도구 설치와 전역 설정 변경은 하지 않는다.
4. `core`와 `server`의 `test`는 `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`를 차례로
   돌리고 하나라도 실패하면 1로 끝난다. `Cargo.lock`은 `--locked`로 지킨다.
5. `app`의 `build`는 코어를 같은 모드로 교차 컴파일한 뒤 APK를 만들고, `test`는 호스트용 코어로 JVM 테스트와 Android
   린트를 돌린다.
6. dev의 application id는 `org.weft.app.next`, release는 `org.weft.app`이다. Kotlin 네임스페이스는 최소 변경을 위해 `org.libreomi.app`을 유지하며, `run`의 컴포넌트는 `<applicationId>/org.libreomi.app.MainActivity`를 쓴다. release는 서명
   설정([`08`](../08-dev-workflow.md) §7.2)이 있어야 `install`과 `run`이 된다. 없으면 서명 없는 APK를 만들고 설치는
   1로 끝난다.
7. `run`과 `install`은 항상 다시 빌드한다. 바뀌지 않은 것은 Cargo와 Gradle이 건너뛴다. 설치는 앱 데이터를 보존하는
   `adb install -r --user 0`만 쓴다. 본 프로필에만 설치해 앱 클론(듀얼 앱)이나 보안 공간에 복제본이 생기지 않는다.
   서명이 달라 실패해도 앱을 지우지 않는다. 기기가 여러 대면 `--device`를 요구한다.
8. `--platform ios`는 서명 없는 Swift 셸(`apps/ios`)을 만든다. Xcode로 열기 전에 한 번 돌려야 코어와 Swift 바인딩이
   생긴다.
9. `build --target core`는 `mise.toml`의 `ANDROID_NDK_VERSION`으로 arm64 라이브러리를 교차 컴파일해
   `target/jniLibs/arm64-v8a/`에 `libweft.so`, 심볼 격리 `libweft_llama.so`, `libc++_shared.so`, 초소형 C JNI 브리지
   `libweft_llama_jni.so`(`dlopen(..., RTLD_NOW | RTLD_LOCAL)`)를 배치한다. `libweft_llama.so`는
   `llvm-nm -D --defined-only`로 `weft_llama_complete`, `weft_llama_unload`, `weft_llama_free_string` 외의
   허용되지 않은 심볼(`ggml_`/`llama_` 등) 유출이 0건인지 자동 검증한다. NDK가 없으면 설치하지 않고 안내한 뒤 실패한다.
10. `--platform macos`는 macOS 호스트에서 `build`, `install`, `run`, `test`를 지원한다. `build`와 `test`는
    `cargo` 실행 전에 `xcrun --sdk macosx --find metal`과 `metallib`을 확인하고, 미설치 시
    `xcodebuild -downloadComponent MetalToolchain`으로 자동 설치를 시도한 뒤 재검증한다. `build`는 `weft-macos`를
    빌드하고 `apps/macos/Info.plist.in`, `Weft.icns`, 그리고 `swiftc`가 있으면 `WeftWidget.appex`를
    `Contents/PlugIns/`에 넣어 `target/macos/Weft.app` 번들을 조립·서명한다(`WEFT_SIGNING_IDENTITY` →
    `Apple Development:` → `-`, `WEFT_SIGNING_TEAM`이 있으면 App Group entitlement, 없으면 로컬 최소 권한
    `WeftWidget.local.entitlements`). `install`은 `build` 후 같은 파일시스템 임시 폴더에 `ditto`로 스테이징하고,
    설치 경로의 실행 중인 기존 `Weft.app`을 안전 종료(`osascript` 종료 요청 → 대기 → 필요 시 `pkill -x weft-macos`
    폴백)한 뒤 `~/Applications/Weft.app`(`WEFT_MACOS_INSTALL_DIR`로 폴더 변경 가능)에 원자적으로 교체하고
    `codesign --verify --deep --strict`로 재검증한다(교체·재검증 실패 시 기존 앱 복원, `--device` 옵션은
    macOS `run`·`install`에서 거부). `test`는 `weft-macos`에 `cargo fmt --check`, `clippy -D warnings`,
    `cargo test`를 실행한다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| 분기, 종료 코드, 설치 옵션 | `./scripts/build_test.sh` (외부 도구는 대역) |
| 실제 테스트 | `./build.sh test` |
| 실제 APK와 iOS 셸 | `./build.sh build`, `./build.sh build --platform ios` |
| 릴리스 APK | `./scripts/release.sh --dry-run` |

## 미결 사항

없음.
