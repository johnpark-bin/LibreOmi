# 빌드, 실행, 테스트

[README로 돌아가기](../../README.md)

macOS와 Linux에서 `./build.sh`를 쓴다. 전체 옵션, 요구사항, 산출물 경로는 `./build.sh --help`에 있다.

## 준비

```bash
mise trust && mise install
```

Android SDK는 [`docs/04-android-platform-notes.md`](../04-android-platform-notes.md) §1대로 한 번
설치한다. Linux에서는 `ANDROID_HOME`을 직접 지정한다. `mise.toml`의 기본값은 macOS 경로다.

## 자주 쓰는 명령

| 할 일 | 명령 |
|-------|------|
| 폰에 설치하고 실행 | `./build.sh run` |
| 폰에 설치만 | `./build.sh install` |
| 디버그 APK 빌드 | `./build.sh build` |
| 릴리스 APK 빌드 | `./build.sh build --mode release` |
| macOS 앱 빌드·설치 | `./build.sh install --platform macos` (`--mode release` 가능) |
| macOS 앱 빌드·실행 | `./build.sh run --platform macos` |
| iOS 셸 빌드 (macOS) | `./build.sh build --platform ios` |
| 서버 빌드 | `./build.sh build --target server --mode release` |
| 전체 테스트 | `./build.sh test` |
| 하나만 테스트 | `./build.sh test --target core` (`server`, `app`) |
| 빌드 파일 삭제 | `cargo clean`, `apps/android/gradlew -p apps/android clean` |

폰이 여러 대면 `--device <ID>`를 붙인다. ID는 `adb devices`로 확인한다. macOS `install`은
`~/Applications/Weft.app`에 원자적으로 설치하며 `--device`를 받지 않는다(`WEFT_MACOS_INSTALL_DIR`로 설치 폴더를
바꿀 수 있다).

릴리스는 서명 설정([`docs/08-dev-workflow.md`](../08-dev-workflow.md) §7.2)이 있어야 설치된다. 디버그 앱과 id가 달라 함께
설치되고 기록은 나누지 않는다. 배포할 빌드는 서명까지 확인하는 `scripts/release.sh`로 만든다
([`docs/08-dev-workflow.md`](../08-dev-workflow.md) §7.3).

## 온디바이스 모델 시험

실제 모델이 필요한 시험은 따로 준비해야 하고 평소에는 건너뛴다. 음성은 16 kHz 모노 PCM16 WAV(헤더 44바이트)다.

기기나 arm64 에뮬레이터에서는 앱이 모델을 직접 받는다. 전사는 3 GB, LLM은 5 GB의 빈 공간이 필요하다. 시간과
메모리는 `adb logcat -s LibreOmi`에 `test=inference`로 나온다.

```bash
export ANDROID_HOME="$HOME/Library/Android/sdk"
./build.sh build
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

- **설치한 것이 어느 빌드인지 모를 때**: 앱은 `설정` → `Weft 정보`, 서버는 관리 화면의 `i`나 `--version`에 커밋과 그
  날짜가 나온다. `-dirty`는 커밋하지 않은 변경이 들어 있다는 뜻이다.
- **버전이 맞지 않는다는 오류**: `mise trust && mise install`을 실행한다.
- **`INSTALL_FAILED_UPDATE_INCOMPATIBLE`**: 설치된 앱과 서명이 다르다. 앱을 지우면 대화와 녹음도
  지워지므로 먼저 설정에서 데이터를 내보낸다. SD 카드에서 동기화한 녹음 파일은 내보내기에 들어가지 않는다.
- **폐쇄망·Zscaler 보안 프록시 환경(TLS 인증서 오류)**:
  - **런타임(Rust 코어·macOS·자체 서버)**: OS 신뢰 저장소(macOS Keychain, Linux `/etc/ssl/certs`, Android 시스템 CA)를 기본 신뢰하며, 인증서 검증 비활성화 우회는 제공하지 않는다. 추가 사내 루트 CA가 필요하면 PEM 파일 경로를 `WEFT_CA_BUNDLE`(또는 `SSL_CERT_FILE`) 환경변수로 지정한다(OS 저장소와 병합, 손상·누락 시 fail-closed).
  - **Android 앱**: `network_security_config.xml`로 `system` + `user` CA를 신뢰하고 평문 HTTP는 계속 차단한다. `Core.open()` 이전과 앱 복귀 시마다 `KeyStore("AndroidCAStore")`의 `user:*`·`system:*` CA DER을 FFI(`set_extra_ca_ders`, 빈 목록 포함)로 Rust 코어에 동기화해 클라우드·자체 서버 HTTPS/WSS에서도 동일하게 신뢰한다(코어는 `/apex/com.android.conscrypt/cacerts`, `/system/etc/security/cacerts`, 보조 `/data/misc/user/0/cacerts-added`도 함께 읽는다).
  - **빌드 타임(Gradle `fetchSherpa` AAR 다운로드 등)**: JVM은 기본 `cacerts`만 참조하므로 사내 TLS Inspection 프록시 환경에서는 macOS Keychain 저장소나 별도 trustStore·프록시 옵션을 전달한다.
    ```bash
    # macOS Keychain 신뢰 (임시 실행 예)
    JAVA_TOOL_OPTIONS="-Djavax.net.ssl.trustStoreType=KeychainStore" \
      ./build.sh build

    # Linux/커스텀 JKS trustStore 및 HTTP/HTTPS 프록시 사용 예
    JAVA_TOOL_OPTIONS="-Djavax.net.ssl.trustStore=/path/to/corp-truststore.jks -Djavax.net.ssl.trustStorePassword=<pw> -Dhttps.proxyHost=<proxy> -Dhttps.proxyPort=<port>" \
      ./build.sh build
    ```
    보안상 인증서 검증을 끄는 옵션은 쓰지 않는다.
