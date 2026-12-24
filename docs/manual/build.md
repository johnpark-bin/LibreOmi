# 빌드, 실행, 테스트

[README로 돌아가기](../../README.md)

macOS와 Linux에서 `./build.sh`를 쓴다. 전체 옵션, 요구사항, 산출물 경로는 `./build.sh --help`에 있다.

## 준비

```bash
mise trust && mise install
```

Android SDK는 [`docs/04-android-platform-notes.md`](../04-android-platform-notes.md) §1대로 한 번
설치한다. Linux에서는 `ANDROID_HOME`을 직접 지정한다. `mise.toml`의 기본값은 macOS 경로다. Dart
패키지는 빌드와 테스트가 `pubspec.lock`대로 복원한다.

## 자주 쓰는 명령

| 할 일 | 명령 |
|-------|------|
| 디버그 APK 빌드 | `./build.sh build` |
| 폰에 설치하고 실행 | `./build.sh run` |
| 폰에 설치만 | `./build.sh install` |
| 릴리스 APK (arm64, armv7) | `./build.sh build --mode release` |
| Play용 App Bundle | `./build.sh build --mode release --format aab` |
| iOS 빌드 확인 (macOS) | `./build.sh build --platform ios` |
| 전체 테스트 | `./build.sh test` |
| 새 Android 앱 설치·실행 | `./build.sh run --target next` |
| 새 iOS 셸 빌드 (macOS) | `./build.sh build --target next --platform ios` |
| 새 Android 앱 테스트와 린트 | `./build.sh test --target next` |
| Rust 코어 테스트만 | `./build.sh test --target core` |
| 서버 테스트만 | `./build.sh test --target server` |
| 코어를 Android arm64로 빌드 | `./build.sh build --target core` |
| 서버 빌드 | `./build.sh build --target server --mode release` |
| 화면 테스트만 | `./build.sh test --type widget` |
| 디버그 산출물 삭제 | `./build.sh clean --scope output` |
| 릴리스 중간 파일과 APK 삭제 | `./build.sh clean --scope all --mode release` |

폰이 여러 대면 `--device <ID>`를 붙인다. ID는 `adb devices`로 확인한다. 소스가 그대로면 `run`과
`install`은 다시 빌드하지 않는다. 핫 리로드가 필요하면 `mise exec -- flutter run -d <ID>`를 쓴다.

새 Android 앱의 release는 서명 설정([`docs/08-dev-workflow.md`](../08-dev-workflow.md) §7.2)이 있어야 설치된다.
Flutter 앱과 id가 같아 같은 키면 그 앱을 덮어쓰고, 다른 키면 설치가 실패한다.

배포할 빌드는 서명 확인까지 하는 `scripts/release.sh`로 만든다
([`docs/08-dev-workflow.md`](../08-dev-workflow.md) §7.3).

## 온디바이스 모델 시험

실제 모델이 필요한 시험은 따로 준비해야 하고 평소에는 건너뛴다. 음성은 16 kHz 모노 PCM16 WAV(헤더 44바이트)다.

기기나 arm64 에뮬레이터에서는 앱이 모델을 직접 받는다. 전사는 3 GB, LLM은 5 GB의 빈 공간이 필요하다. 시간과
메모리는 `adb logcat -s LibreOmi`에 `test=inference`로 나온다.

```bash
export ANDROID_HOME="$HOME/Library/Android/sdk"
./build.sh build --target next
mise exec -- apps/android/gradlew -p apps/android :app:assembleDebugAndroidTest
cd apps/android/app/build/outputs/apk
adb install -r --user 0 debug/app-debug.apk
adb install -r --user 0 androidTest/debug/app-debug-androidTest.apk
adb push sample.wav /data/local/tmp/sample.wav
adb shell am instrument -w -e class org.libreomi.app.inference.InferenceDeviceTest \
  -e wav /data/local/tmp/sample.wav -e lang ko \
  org.libreomi.app.next.test/androidx.test.runner.AndroidJUnitRunner
```

기기 테스트를 하는 동안 화면이 꺼지거나 잠기면 `ScreensTest`가 실패한다. 화면 자동 꺼짐 시간을 늘리고 잠금을 푼다.

macOS에서는 `NativeInferenceTest`가 같은 코드를 돌린다. `LIBREOMI_MODELS`에 `<모델 ID>/<파일>`로 모델을 두고,
`LIBREOMI_NATIVE_LIBS`에 sherpa-onnx의 `osx-arm64-jni` 배포판에 든 `libsherpa-onnx-jni.dylib`,
`libonnxruntime.dylib`와 `litertlm-jvm` JAR에서 꺼내 `liblitertlm_jni.dylib`로 이름을 바꾼 파일을 둔다.
LiteRT-LM의 클래스가 Java 25용이라 `LIBREOMI_NATIVE_JAVA`에 Java 25의 `java`를 준다. 음성과 언어는
`LIBREOMI_WAV`, `LIBREOMI_LANG`이다.

```bash
mise exec -- apps/android/gradlew -p apps/android :app:testDebugUnitTest --rerun --tests '*NativeInferenceTest*' -i
```

## 문제 해결

- **버전이 맞지 않는다는 오류**: `mise trust && mise install`을 실행한다.
- **패키지를 복원하지 못함**: `pubspec.yaml`을 바꿨다면 `mise exec -- flutter pub get`으로 잠금 파일을
  갱신하고 함께 커밋한다.
- **`INSTALL_FAILED_UPDATE_INCOMPATIBLE`**: 설치된 앱과 서명이 다르다. 앱을 지우면 대화와 녹음도
  지워지므로 먼저 설정에서 데이터를 내보낸다. SD 카드에서 동기화한 녹음 파일은 내보내기에 들어가지 않는다.
- **테스트가 `미실행`으로 표시됨**: 모델이나 네트워크가 필요한 테스트다. 조건은
  `./build.sh test --help`에 있다.
