# 스펙: 공통 빌드 진입점

사용법은 [`../manual/build.md`](../manual/build.md)에 있다. 이 문서는 `build.sh`가 지켜야 할 계약이다.

## 범위

- macOS와 Linux 호스트에서 `./build.sh`로 빌드, 실행, 설치, 정리, 테스트를 한다. `scripts/release.sh`와
  남아 있는 GitHub Actions 워크플로도 같은 명령을 쓴다.
- 대상은 `app`(Flutter), `next`(새 Android 앱과 iOS 셸), `core`(Rust 코어와 바인딩), `server`(자체 서버)다. `app`의 플랫폼은
  `android`(지원)와 `ios`(서명 없는 빌드 확인)다. `core`와 `server`는 `build`와 `test`만 받는다.

다음은 이 프로젝트에 해당하지 않아 넣지 않았다.

| 제외 | 이유 | 다시 검토할 때 |
|------|------|----------------|
| `build.ps1` | Windows 개발 환경을 지원하지 않는다. `mise.toml`과 SDK 절차가 macOS·Linux 기준이고 확인할 호스트도 없다 | Windows를 개발 호스트로 지원하기로 할 때 |
| `--format docker`, `--push` | 자체 서버는 Mac에서 직접 실행한다 | 컨테이너로 배포할 서버가 생길 때 |
| `--format dmg`, 데스크톱 플랫폼 | 데스크톱 타깃이 없다 | 데스크톱 타깃을 추가할 때 |
| iOS `run`, `install` | iOS는 지원 대상이 아니고 서명 팀이 저장소에 없다 ([`04`](../04-android-platform-notes.md) §13) | iOS를 지원하기로 할 때 |

## 동작 계약

1. `<명령> [옵션]` 형식이다. 기본값은 `--target app`, `--platform android`, `--mode dev`이고 형식은
   android가 `apk`, ios가 `app`이다. `test`는 대상을 생략하면 네 대상을 모두 돌린다. `--type`이나
   `--platform`은 Flutter 스위트의 구분이므로 대상 없이 주면 `app`만 돌린다.
2. `--help`는 도구를 찾기 전에 출력한다. 잘못된 명령·옵션·조합은 가능한 값을 알리고 2로, 실행
   실패는 1로 끝난다. 명령이 쓰지 않는 옵션도 오류다.
3. 선택한 작업에 필요한 도구만 점검한다. 버전은 `mise.toml`, compileSdk는
   `android/app/build.gradle.kts`에서 읽는다. 시스템 도구 설치와 전역 설정 변경은 하지 않는다.
4. 패키지는 `flutter pub get --enforce-lockfile`로 복원하고 이후 명령은 `--no-pub`으로 실행한다.
   iOS 빌드가 `Podfile.lock`을 바꾸면 되돌리고 실패한다.
5. 빌드가 끝나면 입력과 산출물의 내용 해시를 `build/.build-sh/`에 남긴다. `run`과 `install`은 둘 다
   그대로일 때만 산출물을 재사용하고, 이때 빌드 도구를 점검하지 않는다.
6. `install`은 앱 데이터를 보존하는 `adb install -r --user 0`만 쓴다. 본 프로필에만 설치해 앱 클론(듀얼 앱)이나 보안 공간에
   복제본이 생기지 않는다. 서명이 달라 실패해도 앱을 지우지 않는다.
   기기가 여러 대면 `--device`를 요구한다.
7. `clean`은 `--scope`가 필수이고 선택한 플랫폼·모드·형식의 파일만 지운다. 없으면 성공이다. release의
   `apk`와 `aab`는 중간 파일을 공유하므로 `intermediate`는 둘 모두에 적용된다. iOS는 두 모드가 같은
   `Runner.app`을 쓰므로 마지막으로 빌드한 모드로만 산출물을 지울 수 있다. 소스, 잠금 파일,
   `.dart_tool/`, Pods, Gradle 캐시, 설치된 앱은 건드리지 않는다.
8. `test`는 모든 `*_test.dart`를 unit, widget, native, network 중 하나로 분류한다. 실행 조건이 없는
   파일은 미실행으로 표시하고 전체 통과로 보고하지 않는다. 실행할 파일이 하나도 없으면 실패한다.

9. `core`와 `server`의 `test`는 `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`를 차례로
   돌리고 하나라도 실패하면 1로 끝난다. `Cargo.lock`은 `--locked`로 지킨다.
10. `--target next`는 새 Android 앱(`apps/android`)이다. `build`는 코어를 같은 모드로 교차 컴파일한 뒤 APK를
    만들고, `test`는 호스트용 코어로 JVM 테스트와 Android 린트를 돌린다. dev는
    application id가 `org.libreomi.app.next`라 Flutter 앱과 함께 설치된다. release는 id가 Flutter 앱과 같고,
    서명 설정([`08`](../08-dev-workflow.md) §7.2)이 있어야 `install`과 `run`이 된다. 없으면 서명 없는 APK를
    만들고 설치는 1로 끝난다. `clean`은 지원하지 않는다.
    `--platform ios`는 서명 없는 Swift 셸(`apps/ios`)을 만든다. Xcode로 열기 전에 한 번 돌려야 코어와
    Swift 바인딩이 생긴다.
11. `build --target core`는 `mise.toml`의 `ANDROID_NDK_VERSION`으로 arm64 라이브러리를 교차 컴파일해
    `target/jniLibs/`에 둔다. NDK가 없으면 설치하지 않고 안내한 뒤 실패한다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| 계약 1–3, 5–10의 분기, 종료 코드, 보존 범위 | `./scripts/build_test.sh` (외부 도구는 대역) |
| 잠금 준수 복원, 전체 테스트 | `./build.sh test` |
| Rust 검사와 교차 컴파일 | `./build.sh test --target core`, `./build.sh build --target core` |
| 실제 디버그 APK | `./build.sh build` (Android SDK 필요) |
| 릴리스 APK와 App Bundle | `./scripts/release.sh --dry-run` |

## 미결 사항

- Flutter 앱의 실기기 `run`과 `install`은 이 진입점으로 확인하지 않았다(RW-02).
- `ios/RunnerTests`는 Flutter 템플릿의 빈 예제라 `test`에 연결하지 않았다. 실제 테스트가 생기면
  연결한다.
- NDK와 CMake가 SDK에 없으면 Gradle이 Android SDK 안에 받을 수 있다. 이는 기존 Gradle 동작이다.
