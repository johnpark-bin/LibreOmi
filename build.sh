#!/usr/bin/env bash
# LibreOmi 공통 빌드 진입점. 동작 계약은 docs/specs/build-entrypoint.md에 있다.
# macOS 기본 bash 3.2에서도 돌아야 하므로 연관 배열, mapfile, 빈 배열 전개를 쓰지 않는다.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$repo_root"

app_id="org.libreomi.app"
stamp_dir="build/.build-sh"

die() {
    echo "오류: $1" >&2
    exit "${2:-1}"
}

usage() {
    cat <<'EOF'
사용법: ./build.sh <명령> [옵션]

명령
  build     앱을 빌드한다
  run       Android 기기에 설치하고 바로 실행한다
  install   Android 기기에 설치만 한다
  test      테스트를 실행한다 (자세히: ./build.sh test --help)
  clean     이 스크립트의 빌드가 만든 파일을 지운다 (--scope 필수)

옵션
  --platform <android|ios>   대상 플랫폼 (기본 android, ios는 macOS에서 build·clean·test만)
  --mode <dev|release>       빌드 모드 (기본 dev)
  --target <app|next|core|server>
                             대상 (기본 app). app은 Flutter, next는 새 Android 앱(apps/android)이다.
                             core와 server는 Rust이고 build·test만 받는다.
                             test에서 생략하면 전부 실행한다
  --format <형식>            android: apk(기본), aab(release 전용) / ios: app
  --device <ID>              run·install 대상 기기 (adb devices의 ID, 한 대면 생략 가능)
  --scope <intermediate|output|all>   clean 범위
  -h, --help                 도움말

요구사항 (해당 작업에 필요한 것만 점검한다)
  build android   mise.toml의 Flutter·JDK, Android SDK
  build ios       macOS, mise.toml의 Flutter, Xcode, CocoaPods
  run·install     adb, 기기. 산출물이 최신이 아니면 build android 요구사항도 필요
  test            mise.toml의 Flutter와 Rust 중 고른 대상에 필요한 것
  core·server     mise.toml의 Rust. build core는 cargo-ndk와 Android NDK도 필요
  next            core와 같고 mise.toml의 JDK, Android SDK도 필요
  clean           없음
Dart 패키지는 pubspec.lock 그대로 자동 복원한다. SDK와 시스템 도구는 설치하지 않는다.

산출물
  android dev apk       build/app/outputs/flutter-apk/app-debug.apk (arm64)
  android release apk   build/app/outputs/flutter-apk/app-{arm64-v8a,armeabi-v7a}-release.apk
  android release aab   build/app/outputs/bundle/release/app-release.aab
  ios app               build/ios/iphoneos/Runner.app (서명 없음, 설치 불가)
  next                  apps/android/app/build/outputs/apk/{debug,release}/
                        (release는 서명 설정이 없으면 app-release-unsigned.apk이고 설치할 수 없음)
  next ios              apps/ios/build/{Debug,Release}-iphoneos/LibreOmi.app (서명 없음)
  core                  target/jniLibs/arm64-v8a/liblibreomi.so
  server                target/{debug,release}/libreomi-server

예시
  ./build.sh build
  ./build.sh build --mode release --format aab
  ./build.sh build --platform ios
  ./build.sh run --device R3CN30XXXXX
  ./build.sh install --mode release
  ./build.sh test --type unit
  ./build.sh run --target next
  ./build.sh test --target core
  ./build.sh build --target server --mode release
  ./build.sh clean --scope output --mode dev
EOF
}

test_usage() {
    cat <<'EOF'
사용법: ./build.sh test [--target <app|next|core|server>] [--type <유형>] [--platform <android|ios>]

기본값은 전체 스위트다. core와 server는 rustfmt 검사, clippy(경고도 실패), cargo test를 돌린다.
next는 호스트용 코어를 빌드해 JVM 테스트와 Android 린트를 돌린다.
--type과 --platform은 app에만 적용되고, 대상 없이 주면 app만 실행한다. app의 모든 스위트가 호스트에서 도는 공통 Dart 테스트이므로
--platform을 생략하거나 어느 값을 줘도 같은 테스트를 한 번만 실행한다.

유형
  unit      testWidgets를 쓰지 않는 테스트
  widget    testWidgets를 쓰는 화면 테스트
  native    실제 sherpa-onnx 모델을 쓰는 테스트 (@Tags(['native']))
            SHERPA_NATIVE_DIR과 파일별 SHERPA_* 환경변수가 필요하다
  network   실제 서버와 통신하는 테스트 (@Tags(['network']))
            LIBREOMI_NETWORK_TESTS=1이 필요하다

실행 조건이 없는 native·network 파일은 '미실행'으로 따로 표시한다.
선택한 테스트를 하나도 실행할 수 없으면 실패한다.
BLE와 실기기 동작은 docs/09-device-verification.md로 확인한다.

예시
  ./build.sh test
  ./build.sh test --type widget
  ./build.sh test --target app --type unit --platform android
  LIBREOMI_NETWORK_TESTS=1 ./build.sh test --type network
EOF
}

# --- 인자 ---------------------------------------------------------------------

command_name=""
platform="" mode="" target="" format="" device="" scope="" test_type=""
help=false

[ $# -gt 0 ] || { usage >&2; exit 2; }
while [ $# -gt 0 ]; do
    case "$1" in
        -h|--help) help=true ;;
        --platform|--mode|--target|--format|--device|--scope|--type)
            if [ $# -lt 2 ] || [ -z "$2" ] || [ "${2#--}" != "$2" ]; then
                die "${1}에 값이 필요합니다." 2
            fi
            case "$1" in
                --platform) platform="$2" ;;
                --mode) mode="$2" ;;
                --target) target="$2" ;;
                --format) format="$2" ;;
                --device) device="$2" ;;
                --scope) scope="$2" ;;
                --type) test_type="$2" ;;
            esac
            shift
            ;;
        -*) die "알 수 없는 옵션: $1 (./build.sh --help 참고)" 2 ;;
        *)
            [ -z "$command_name" ] || die "명령은 하나만 지정합니다: $command_name, $1" 2
            command_name="$1"
            ;;
    esac
    shift
done

case "$command_name" in
    build|run|install|clean|test) ;;
    "") if [ "$help" = true ]; then usage; exit 0; fi
        die "명령이 필요합니다: build, run, install, clean, test" 2 ;;
    *) die "알 수 없는 명령: $command_name (가능한 값: build, run, install, clean, test)" 2 ;;
esac
if [ "$help" = true ]; then
    if [ "$command_name" = test ]; then test_usage; else usage; fi
    exit 0
fi

# 명령이 쓰지 않는 옵션을 조용히 무시하면 의도와 다른 결과를 성공으로 알리게 된다.
reject() { [ -z "$2" ] || die "$command_name 명령은 $1 옵션을 받지 않습니다." 2; }
[ "$command_name" = clean ] || reject --scope "$scope"
[ "$command_name" = test ] || reject --type "$test_type"
case "$command_name" in run|install) ;; *) reject --device "$device" ;; esac
if [ "$command_name" = test ]; then
    reject --mode "$mode"
    reject --format "$format"
fi

case "$platform" in
    ""|android|ios) ;;
    *) die "지원하지 않는 플랫폼: $platform (가능한 값: android, ios)" 2 ;;
esac
if [ -z "$target" ]; then
    # 유형과 플랫폼은 Flutter 스위트의 구분이라, 주어지면 그 대상을 뜻한다.
    if [ "$command_name" = test ] && [ -z "$test_type$platform" ]; then target=all; else target=app; fi
fi
case "$target" in
    app) ;;
    all) [ "$command_name" = test ] || die "알 수 없는 대상: all (가능한 값: app, next, core, server)" 2 ;;
    core|server|next)
        case "$target/$command_name" in
            */build|*/test|next/install|next/run) ;;
            next/*) die "next 대상은 clean을 지원하지 않습니다. apps/android의 ./gradlew clean을 씁니다." 2 ;;
            *) die "$target 대상은 build와 test만 지원합니다. 정리는 cargo clean을 씁니다." 2 ;;
        esac
        [ "$target/$command_name" = next/build ] || reject --platform "$platform"
        reject --format "$format"
        reject --type "$test_type"
        ;;
    *) die "알 수 없는 대상: $target (가능한 값: app, next, core, server)" 2 ;;
esac
case "${mode:=dev}" in
    dev|release) ;;
    *) die "알 수 없는 모드: $mode (가능한 값: dev, release)" 2 ;;
esac

if [ "$command_name" != test ]; then
    : "${platform:=android}"
    if [ "$platform" = ios ]; then : "${format:=app}"; else : "${format:=apk}"; fi
    case "$platform/$mode/$format" in
        android/dev/apk|android/release/apk|android/release/aab|ios/dev/app|ios/release/app) ;;
        *) die "지원하지 않는 조합: $platform/$mode/$format (가능한 값: android/dev/apk, android/release/apk, android/release/aab, ios/dev/app, ios/release/app)" 2 ;;
    esac
fi
case "$command_name" in
    run|install)
        [ "$platform/$format" = "android/apk" ] ||
            die "${command_name}은 android의 apk만 지원합니다. iOS는 서명 없는 빌드 확인만 하고, aab는 기기에 직접 설치할 수 없습니다." 2
        ;;
esac

stamp="$stamp_dir/$platform-$mode-$format"

# --- 도구 ---------------------------------------------------------------------

# 버전 고정의 원본은 mise.toml이다. mise가 없는 CI는 PATH의 도구를 같은 값과 비교한다.
pinned() { sed -n "s/^$1[[:space:]]*=[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p" mise.toml | head -n1; }

with_tools() {
    if command -v mise >/dev/null 2>&1; then
        # mise exec의 자동 설치를 끈다. 없는 도구는 설치하지 않고 안내만 한다.
        MISE_EXEC_AUTO_INSTALL=false mise exec -- "$@"
    else
        "$@"
    fi
}

require_flutter() {
    local want got
    want="$(pinned flutter)"
    got="$(with_tools flutter --version --machine 2>/dev/null |
        sed -n 's/.*"frameworkVersion":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n1 || true)"
    [ "$got" = "$want" ] ||
        die "Flutter 버전이 맞지 않습니다. 요구: $want, 감지: ${got:-없음}. 해결: mise trust && mise install"
}

require_java() {
    local want got
    want="$(pinned java)"
    want="${want#temurin-}"
    # shellcheck disable=SC2016 # JAVA_HOME은 mise가 넣어 준 값으로 안쪽 셸에서 펼친다.
    got="$(with_tools sh -c '"${JAVA_HOME:+$JAVA_HOME/bin/}java" -version' 2>&1 |
        sed -n 's/.*version "\([0-9]*\).*/\1/p' | head -n1 || true)"
    [ "$got" = "$want" ] ||
        die "JDK 버전이 맞지 않습니다. 요구: $want, 감지: ${got:-없음}. 해결: mise trust && mise install"
}

require_rust() {
    local want got
    want="$(sed -n 's/^rust = .*version = "\([^"]*\)".*/\1/p' mise.toml)"
    got="$(with_tools rustc --version 2>/dev/null | cut -d' ' -f2 || true)"
    [ "$got" = "$want" ] ||
        die "Rust 버전이 맞지 않습니다. 요구: $want, 감지: ${got:-없음}. 해결: mise trust && mise install"
}

android_sdk() {
    # shellcheck disable=SC2016 # 위와 같은 이유로 안쪽 셸에서 펼친다.
    with_tools sh -c 'printf %s "${ANDROID_HOME:-}"' 2>/dev/null || true
}

require_android_sdk() {
    local sdk api
    sdk="$(android_sdk)"
    api="${1:-}"
    [ -n "$api" ] || api="$(sed -n 's/^[[:space:]]*compileSdk[[:space:]]*=[[:space:]]*\([0-9]*\).*/\1/p' android/app/build.gradle.kts | head -n1)"
    if [ -z "$sdk" ] || [ ! -d "$sdk/platforms/android-$api" ] || [ ! -d "$sdk/build-tools" ]; then
        die "Android SDK가 준비되지 않았습니다. 요구: platforms;android-${api}와 build-tools, 확인한 위치: ${sdk:-ANDROID_HOME 없음}. 해결: docs/04-android-platform-notes.md §1"
    fi
}

require_ios_tools() {
    [ "$(uname -s)" = Darwin ] || die "ios 빌드는 macOS에서만 됩니다. 감지: $(uname -s)"
    xcodebuild -version >/dev/null 2>&1 || die "Xcode가 필요합니다. 해결: docs/04-android-platform-notes.md §13.1"
    command -v pod >/dev/null 2>&1 || die "CocoaPods(pod)가 필요합니다. 해결: docs/04-android-platform-notes.md §13.1"
}

restore_packages() {
    echo "==> flutter pub get --enforce-lockfile"
    with_tools flutter pub get --enforce-lockfile ||
        die "Dart 패키지를 pubspec.lock대로 복원하지 못했습니다. pubspec.yaml과 pubspec.lock이 어긋났다면 flutter pub get으로 잠금 파일을 갱신해 함께 커밋하세요."
}

# --- 산출물 -------------------------------------------------------------------

artifacts() {
    case "$platform/$mode/$format" in
        android/dev/apk) echo build/app/outputs/flutter-apk/app-debug.apk ;;
        android/release/apk)
            echo build/app/outputs/flutter-apk/app-arm64-v8a-release.apk
            echo build/app/outputs/flutter-apk/app-armeabi-v7a-release.apk ;;
        android/release/aab) echo build/app/outputs/bundle/release/app-release.aab ;;
        ios/*) echo build/ios/iphoneos/Runner.app ;;
    esac
}

hash_stdin() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum; else shasum -a 256; fi | cut -d' ' -f1
}

# 앱에 들어가는 입력의 지문. 수정 시각이 아니라 내용을 보므로 checkout이나 파일 삭제에도 맞다.
# 서명 설정도 결과를 바꾸므로 넣되, 해시만 남긴다.
source_fingerprint() {
    {
        git ls-files -co --exclude-standard -- \
            lib assets android ios pubspec.yaml pubspec.lock l10n.yaml mise.toml build.sh |
            LC_ALL=C sort | while IFS= read -r file; do
                [ -f "$file" ] || continue
                printf '%s ' "$file"
                hash_stdin <"$file"
            done
        if [ "$mode" = release ]; then
            printf '%s\n' "${LIBREOMI_KEYSTORE_PATH:-}" "${LIBREOMI_KEYSTORE_ALIAS:-}"
            if [ -f android/key.properties ]; then cat android/key.properties; fi
        fi
    } | hash_stdin
}

artifact_fingerprint() {
    local path
    artifacts | while IFS= read -r path; do
        find "$path" -type f 2>/dev/null | LC_ALL=C sort | while IFS= read -r file; do
            hash_stdin <"$file"
        done
    done | hash_stdin
}

is_fresh() {
    local path
    [ -f "$stamp" ] || return 1
    for path in $(artifacts); do [ -e "$path" ] || return 1; done
    [ "$(cat "$stamp")" = "$(source_fingerprint) $(artifact_fingerprint)" ]
}

do_build() {
    local source path lock_before=""
    case "$target" in
        next) build_next; return ;;
        core|server) build_rust; return ;;
    esac
    require_flutter
    if [ "$platform" = android ]; then
        require_java
        require_android_sdk
    else
        require_ios_tools
        lock_before="$(cat ios/Podfile.lock)"
    fi
    restore_packages

    source="$(source_fingerprint)"
    rm -f "$stamp"
    echo "==> $target 빌드: $platform/$mode/$format"
    case "$platform/$mode/$format" in
        # Omi를 쓰는 개발 기기는 모두 arm64다 (docs/04 §7).
        android/dev/apk)
            with_tools flutter build apk --no-pub --debug --target-platform android-arm64 ;;
        # x86_64는 에뮬레이터용이라 배포하지 않는다. 넣으면 약 70 MiB가 늘어난다.
        android/release/apk)
            with_tools flutter build apk --no-pub --release --split-per-abi \
                --target-platform android-arm64,android-arm ;;
        android/release/aab) with_tools flutter build appbundle --no-pub --release ;;
        ios/dev/app) with_tools flutter build ios --no-pub --no-codesign --debug ;;
        ios/release/app) with_tools flutter build ios --no-pub --no-codesign --release ;;
    esac

    if [ "$platform" = ios ]; then
        if [ "$(cat ios/Podfile.lock)" != "$lock_before" ]; then
            printf '%s\n' "$lock_before" >ios/Podfile.lock
            die "ios/Podfile.lock이 현재 의존성과 맞지 않아 빌드 중 바뀌었습니다. 원래 내용으로 되돌렸습니다. pod install로 갱신해 함께 커밋하세요."
        fi
        # dev와 release가 같은 Runner.app을 쓰므로 마지막 빌드만 산출물의 주인이다.
        rm -f "$stamp_dir"/ios-*
    fi
    for path in $(artifacts); do
        [ -e "$path" ] || die "예상한 산출물이 없습니다: $path"
    done
    mkdir -p "$stamp_dir"
    echo "$source $(artifact_fingerprint)" >"$stamp"
    echo "==> 산출물"
    artifacts
}

# --- Rust ---------------------------------------------------------------------

ndk_version() { sed -n 's/^ANDROID_NDK_VERSION = "\(.*\)"/\1/p' mise.toml; }

build_rust() {
    local ndk profile=debug flag=""
    require_rust
    if [ "$mode" = release ]; then profile=release; flag=--release; fi
    if [ "$target" = server ]; then
        # shellcheck disable=SC2086 # 빈 플래그는 인자로 넘기지 않는다.
        with_tools cargo build --locked $flag -p libreomi-server
        echo "==> 산출물"
        echo "target/$profile/libreomi-server"
        return
    fi
    ndk="$(android_sdk)/ndk/$(ndk_version)"
    [ -d "$ndk" ] || die "Android NDK가 없습니다. 요구: ndk;$(ndk_version), 확인한 위치: $ndk. 해결: docs/04-android-platform-notes.md §1"
    with_tools cargo ndk --version >/dev/null 2>&1 || die "cargo-ndk가 필요합니다. 해결: mise trust && mise install"
    # shellcheck disable=SC2086
    ANDROID_NDK_HOME="$ndk" with_tools cargo ndk -t arm64-v8a -P 26 -o target/jniLibs \
        build --locked $flag -p libreomi-ffi
    echo "==> 산출물"
    echo target/jniLibs/arm64-v8a/liblibreomi.so
}

# compileSdk { version = release(37) { minorApiLevel = 2 } } -> 37.2
next_api() { sed -n 's/.*release(\([0-9]*\)) { minorApiLevel = \([0-9]*\) }.*/\1.\2/p' apps/android/app/build.gradle.kts; }

require_next() {
    require_java
    require_rust
    require_android_sdk "$(next_api)"
}

gradle_next() {
    # Kotlin 바인딩은 호스트용 코어에서 만들고 JVM 테스트도 이것을 부른다.
    with_tools cargo build --locked -p libreomi-ffi --lib
    ANDROID_HOME="$(android_sdk)" with_tools apps/android/gradlew -p apps/android --console=plain "$@"
}

# 서명 설정이 있으면 app-release.apk, 없으면 app-release-unsigned.apk다. 앞선 빌드의 파일과 헷갈리지 않게
# Gradle이 이번에 적은 이름을 읽는다.
next_apk() {
    local dir=apps/android/app/build/outputs/apk/debug name
    [ "$mode" = dev ] || dir=apps/android/app/build/outputs/apk/release
    name="$(sed -n 's/.*"outputFile": *"\([^"]*\)".*/\1/p' "$dir/output-metadata.json" 2>/dev/null | head -n1)"
    if [ -z "$name" ] || [ ! -f "$dir/$name" ]; then die "예상한 산출물이 없습니다: $dir"; fi
    echo "$dir/$name"
}

# 서명 없이 iOS 셸을 만든다. 시뮬레이터에서 볼 때는 LIBREOMI_IOS_SDK=iphonesimulator를 준다.
build_next_ios() {
    local sdk="${LIBREOMI_IOS_SDK:-iphoneos}" triple=aarch64-apple-ios profile=debug configuration=Debug flag="" out
    [ "$(uname -s)" = Darwin ] || die "ios 빌드는 macOS에서만 됩니다. 감지: $(uname -s)"
    xcodebuild -version >/dev/null 2>&1 || die "Xcode가 필요합니다. 해결: docs/04-android-platform-notes.md §13.1"
    require_rust
    [ "$sdk" = iphoneos ] || triple=aarch64-apple-ios-sim
    if [ "$mode" = release ]; then profile=release; configuration=Release; flag=--release; fi
    # shellcheck disable=SC2086
    IPHONEOS_DEPLOYMENT_TARGET=17.0 with_tools cargo build --locked $flag -p libreomi-ffi --lib --target "$triple"
    out=apps/ios/Generated
    with_tools cargo run --locked --quiet -p libreomi-ffi --features bindgen --bin uniffi-bindgen -- \
        generate --library "target/$triple/$profile/liblibreomi.a" --language swift --out-dir "$out"
    mv "$out/libreomiFFI.modulemap" "$out/module.modulemap"
    # Xcode 프로젝트의 상대 경로와 섞이지 않게 산출물 폴더는 절대 경로로 준다.
    xcodebuild -quiet -project apps/ios/LibreOmi.xcodeproj -target LibreOmi -configuration "$configuration" \
        -sdk "$sdk" SYMROOT="$repo_root/apps/ios/build" OBJROOT="$repo_root/apps/ios/build/obj" \
        CODE_SIGNING_ALLOWED=NO build
    # dylib로 링크되면 이 Mac의 경로를 찾다가 폰에서 뜨지 않는다.
    if otool -L "apps/ios/build/$configuration-$sdk/LibreOmi.app/LibreOmi"* | grep -q 'liblibreomi.dylib'; then
        die "코어가 정적으로 링크되지 않았습니다."
    fi
    echo "==> 산출물"
    echo "apps/ios/build/$configuration-$sdk/LibreOmi.app"
}

build_next() {
    if [ "$platform" = ios ]; then build_next_ios; return; fi
    require_next
    build_rust
    if [ "$mode" = release ]; then gradle_next :app:assembleRelease; else gradle_next :app:assembleDebug; fi
    next_apk
}

test_next() {
    require_next
    echo "==> 새 Android 앱 검사"
    gradle_next :app:testDebugUnitTest :app:lintDebug || die "새 Android 앱의 테스트나 린트가 실패했습니다."
}

test_rust() {
    require_rust
    echo "==> Rust 검사: $*"
    with_tools cargo fmt --check "$@" || die "rustfmt 검사가 실패했습니다. 해결: cargo fmt"
    with_tools cargo clippy --locked --all-targets "$@" -- -D warnings || die "clippy가 실패했습니다."
    with_tools cargo test --locked "$@" || die "Rust 테스트가 실패했습니다."
}

# --- 기기 ---------------------------------------------------------------------

adb_bin=""
find_adb() {
    local sdk
    adb_bin="$(command -v adb || true)"
    if [ -z "$adb_bin" ]; then
        sdk="$(android_sdk)"
        if [ -n "$sdk" ] && [ -x "$sdk/platform-tools/adb" ]; then adb_bin="$sdk/platform-tools/adb"; fi
    fi
    [ -n "$adb_bin" ] || die "adb가 필요합니다. 해결: docs/04-android-platform-notes.md §1의 platform-tools 설치"
}

select_device() {
    local listing connected
    listing="$("$adb_bin" devices)" || die "adb devices 실행에 실패했습니다."
    connected="$(printf '%s\n' "$listing" | awk '$2 == "device" { print $1 }')"
    [ -n "$connected" ] || die "연결된 Android 기기가 없습니다. USB 디버깅과 연결 승인을 확인하세요."
    if [ -n "$device" ]; then
        printf '%s\n' "$connected" | grep -Fxq -- "$device" ||
            die "기기를 찾을 수 없습니다: $device (연결됨: $(echo $connected))"
    elif [ "$(printf '%s\n' "$connected" | wc -l)" -eq 1 ]; then
        device="$connected"
    else
        die "기기가 여러 대입니다. --device로 고르세요: $(echo $connected)"
    fi
}

do_install() {
    local abi apk
    find_adb
    select_device
    if [ "$target" = next ]; then
        build_next
        apk="$(next_apk)"
        case "$apk" in
            *-unsigned.apk) die "서명 설정이 없어 release를 설치할 수 없습니다. 해결: docs/08-dev-workflow.md §7.2, 또는 --mode dev" ;;
        esac
        install_apk "$apk"
        return
    fi
    abi="$("$adb_bin" -s "$device" shell getprop ro.product.cpu.abi | tr -d '\r')"
    case "$mode/$abi" in
        dev/arm64-v8a) apk=build/app/outputs/flutter-apk/app-debug.apk ;;
        release/arm64-v8a|release/armeabi-v7a) apk="build/app/outputs/flutter-apk/app-$abi-release.apk" ;;
        *) die "$mode 빌드는 이 기기의 ABI를 지원하지 않습니다: ${abi:-확인 불가} (dev: arm64-v8a, release: arm64-v8a·armeabi-v7a)" ;;
    esac
    if is_fresh; then
        echo "==> 최신 산출물을 재사용합니다."
    else
        do_build
    fi
    install_apk "$apk"
}

install_apk() {
    local apk="$1" output
    echo "==> 설치: $apk -> $device"
    # -r은 앱 데이터를 보존한다. 서명이 다르면 실패하는데, 삭제 후 재설치는 데이터를 지우므로 하지 않는다.
    # 오래된 adb는 설치에 실패해도 0으로 끝나므로 출력도 확인한다.
    # 사용자를 정하지 않으면 앱 클론(듀얼 앱) 프로필에도 설치된다.
    output="$("$adb_bin" -s "$device" install -r --user 0 "$apk" 2>&1)" || { echo "$output" >&2; die "설치에 실패했습니다."; }
    echo "$output"
    case "$output" in *Success*) ;; *) die "설치에 실패했습니다." ;; esac
}

do_run() {
    local output component="$app_id/.MainActivity"
    [ "$target/$mode" != next/dev ] || component="$app_id.next/$app_id.MainActivity"
    do_install
    echo "==> 실행: $component"
    # am start도 실패를 종료 코드로 알리지 않을 때가 있다.
    output="$("$adb_bin" -s "$device" shell am start -n "$component" 2>&1)" ||
        { echo "$output" >&2; die "앱을 실행하지 못했습니다."; }
    echo "$output"
    case "$output" in *Error*) die "앱을 실행하지 못했습니다." ;; esac
}

# --- 정리 ---------------------------------------------------------------------

remove() {
    local path
    for path in "$@"; do
        if [ -e "$path" ]; then
            rm -rf -- "$path"
            echo "삭제: $path"
        fi
    done
}

do_clean() {
    local variant dir
    case "$scope" in
        intermediate|output|all) ;;
        "") die "clean에는 --scope가 필요합니다 (가능한 값: intermediate, output, all)" 2 ;;
        *) die "알 수 없는 범위: $scope (가능한 값: intermediate, output, all)" 2 ;;
    esac
    # build가 링크라면 저장소 밖을 지우게 된다.
    [ ! -L build ] || die "build가 심볼릭 링크라 정리하지 않습니다."

    if [ "$scope" != intermediate ]; then
        case "$platform/$mode/$format" in
            android/dev/apk)
                remove build/app/outputs/flutter-apk/app-debug.apk \
                    build/app/outputs/flutter-apk/app-debug.apk.sha1 build/app/outputs/apk/debug ;;
            android/release/apk)
                for dir in arm64-v8a armeabi-v7a; do
                    remove "build/app/outputs/flutter-apk/app-$dir-release.apk" \
                        "build/app/outputs/flutter-apk/app-$dir-release.apk.sha1"
                done
                remove build/app/outputs/apk/release ;;
            android/release/aab) remove build/app/outputs/bundle/release ;;
            ios/*)
                # 두 모드가 같은 경로를 쓰므로 이 모드로 빌드한 기록이 있을 때만 지운다.
                if [ -f "$stamp" ]; then remove build/ios/iphoneos/Runner.app; fi ;;
        esac
        remove "$stamp"
    fi
    if [ "$scope" != output ] && [ -d build ]; then
        # apk와 aab는 release 중간 파일을 함께 쓴다. 지워도 다음 빌드가 다시 만든다.
        if [ "$platform" = android ]; then
            variant=debug
            [ "$mode" = dev ] || variant=release
            find build -mindepth 4 -maxdepth 4 -type d -path "build/*/intermediates/*/$variant"
        else
            variant=Debug
            [ "$mode" = dev ] || variant=Release
            find build -mindepth 2 -maxdepth 3 -type d -path "build/ios/*$variant-iphoneos" -prune
        fi | while IFS= read -r dir; do remove "$dir"; done
    fi
    echo "==> 정리 완료: $platform/$mode/$format ($scope)"
}

# --- 테스트 -------------------------------------------------------------------

type_of() {
    if grep -q "^@Tags(\['native'\])" "$1"; then echo native
    elif grep -q "^@Tags(\['network'\])" "$1"; then echo network
    elif grep -q 'testWidgets(' "$1"; then echo widget
    else echo unit; fi
}

# 파일이 읽는 환경변수 중 비어 있는 것. 이름을 여기 복제하지 않고 테스트에서 읽는다.
missing_env() {
    local name
    for name in $(sed -n "s/.*Platform\\.environment\\['\\([A-Z_]*\\)'\\].*/\\1/p" "$1" | sort -u); do
        if [ -z "${!name:-}" ]; then printf '%s ' "$name"; fi
    done
}

do_test() {
    case "$target" in
        core) test_rust -p libreomi-core -p libreomi-ffi ;;
        server) test_rust -p libreomi-server ;;
        next) test_next ;;
        app) test_app ;;
        all)
            test_rust -p libreomi-core -p libreomi-ffi -p libreomi-server
            test_next
            test_app
            ;;
    esac
}

test_app() {
    local file kind missing selected="" skipped=""
    case "$test_type" in
        ""|unit|widget|native|network) ;;
        *) die "알 수 없는 유형: $test_type (가능한 값: unit, widget, native, network)" 2 ;;
    esac
    for file in $(find test -name '*_test.dart' | LC_ALL=C sort); do
        kind="$(type_of "$file")"
        [ -z "$test_type" ] || [ "$test_type" = "$kind" ] || continue
        missing=""
        case "$kind" in native|network) missing="$(missing_env "$file")" ;; esac
        if [ -n "$missing" ]; then
            skipped="$skipped  $file (필요: ${missing% })
"
        else
            selected="$selected $file"
        fi
    done
    if [ -z "$selected" ]; then
        printf '미실행:\n%s' "$skipped" >&2
        die "실행할 수 있는 테스트가 없습니다."
    fi

    require_flutter
    restore_packages
    echo "==> flutter test: ${test_type:-전체}, $(echo $selected | wc -w | tr -d ' ')개 파일"
    # 저장소의 테스트 경로에는 공백이 없으므로 단어로 나눠 넘긴다.
    # shellcheck disable=SC2086
    with_tools flutter test --no-pub $selected || die "테스트가 실패했습니다."
    if [ -n "$skipped" ]; then
        printf '==> 실행한 테스트는 통과했지만 전체 통과가 아닙니다. 미실행:\n%s' "$skipped"
    else
        echo "==> 선택한 테스트가 모두 통과했습니다."
    fi
}

"do_$command_name"
