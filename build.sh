#!/usr/bin/env bash
# Weft 공통 빌드 진입점. 동작 계약은 docs/specs/build-entrypoint.md에 있다.
# macOS 기본 bash 3.2에서도 돌아야 하므로 연관 배열, mapfile, 빈 배열 전개를 쓰지 않는다.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$repo_root"

app_id="org.weft.app"
# Android Kotlin 네임스페이스는 최소 변경 원칙에 따라 org.libreomi.app을 유지한다.
app_ns="org.libreomi.app"

die() {
    echo "오류: $1" >&2
    exit "${2:-1}"
}

usage() {
    cat <<'EOF'
사용법: ./build.sh <명령> [옵션]

명령
  build     빌드한다
  run       Android 기기에 설치하고 바로 실행한다
  install   Android 기기에 설치만 한다
  test      테스트와 정적 검사를 실행한다

옵션
  --target <app|core|server>   대상 (기본 app, test에서 생략하면 전부).
                               app은 Android 앱과 iOS 셸, core와 server는 Rust이고 build·test만 받는다
  --platform <android|ios|macos> app을 build·run·test할 때의 플랫폼 (기본 android, ios/macos는 macOS 전용)
  --mode <dev|release>         빌드 모드 (기본 dev)
  --device <ID>                run·install 대상 기기 (adb devices의 ID, 한 대면 생략 가능)
  -h, --help                   도움말

테스트
  core·server   rustfmt 검사, clippy(경고도 실패), cargo test
  app           호스트용 코어를 빌드해 JVM 테스트와 Android 린트
  BLE와 실기기 동작은 docs/09-device-verification.md로 확인한다.

요구사항 (해당 작업에 필요한 것만 점검한다)
  server          mise.toml의 Rust
  core            Rust. build는 cargo-ndk와 Android NDK도 필요
  app             core와 같고 mise.toml의 JDK, Android SDK도 필요. ios는 Rust와 Xcode
  run·install     app과 같고 adb와 기기도 필요
SDK와 시스템 도구는 설치하지 않는다.

산출물
  app android   apps/android/app/build/outputs/apk/{debug,release}/ (arm64)
                (release는 서명 설정이 없으면 app-release-unsigned.apk이고 설치할 수 없음)
  app ios       apps/ios/build/{Debug,Release}-iphoneos/Weft.app (서명 없음, 설치 불가)
  app macos     target/macos/Weft.app (Ad-hoc 서명, Weft.icns 포함)
  core          target/jniLibs/arm64-v8a/libweft.so
  server        target/{debug,release}/weft-server
정리는 cargo clean과 apps/android의 ./gradlew clean을 쓴다.

예시
  ./build.sh run
  ./build.sh run --device R3CN30XXXXX
  ./build.sh build --mode release
  ./build.sh build --platform ios
  ./build.sh test --target core
  ./build.sh build --target server --mode release
EOF
}

# --- 인자 ---------------------------------------------------------------------

command_name=""
platform="" mode="" target="" device=""
help=false

[ $# -gt 0 ] || { usage >&2; exit 2; }
while [ $# -gt 0 ]; do
    case "$1" in
        -h|--help) help=true ;;
        --platform|--mode|--target|--device)
            if [ $# -lt 2 ] || [ -z "$2" ] || [ "${2#--}" != "$2" ]; then
                die "${1}에 값이 필요합니다." 2
            fi
            case "$1" in
                --platform) platform="$2" ;;
                --mode) mode="$2" ;;
                --target) target="$2" ;;
                --device) device="$2" ;;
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
    build|run|install|test) ;;
    "") if [ "$help" = true ]; then usage; exit 0; fi
        die "명령이 필요합니다: build, run, install, test" 2 ;;
    *) die "알 수 없는 명령: $command_name (가능한 값: build, run, install, test)" 2 ;;
esac
if [ "$help" = true ]; then
    usage
    exit 0
fi

# 명령이 쓰지 않는 옵션을 조용히 무시하면 의도와 다른 결과를 성공으로 알리게 된다.
reject() { [ -z "$2" ] || die "$command_name 명령은 $1 옵션을 받지 않습니다." 2; }
case "$command_name" in run|install) ;; *) reject --device "$device" ;; esac
[ "$command_name" != test ] || reject --mode "$mode"

if [ -z "$target" ]; then
    if [ "$command_name" = test ]; then target=all; else target=app; fi
else
    case "$target" in
        app|core|server) ;;
        *) die "알 수 없는 대상: $target (가능한 값: app, core, server)" 2 ;;
    esac
fi
case "$command_name/$target" in
    run/core|run/server|install/core|install/server) die "$target 대상은 build와 test만 지원합니다." 2 ;;
esac
case "$command_name/$target" in
    build/app|test/app|run/app) ;;
    *) reject --platform "$platform" ;;
esac
case "${platform:=android}" in
    android|ios|macos) ;;
    *) die "지원하지 않는 플랫폼: $platform (가능한 값: android, ios, macos)" 2 ;;
esac
if [ "$command_name" = run ] && [ "$platform" = ios ]; then
    die "run 명령은 --platform ios를 받지 않습니다." 2
fi
if [ "$command_name" = test ] && [ "$platform" = ios ]; then
    die "test 명령은 --platform ios를 받지 않습니다." 2
fi
case "${mode:=dev}" in
    dev|release) ;;
    *) die "알 수 없는 모드: $mode (가능한 값: dev, release)" 2 ;;
esac

# --- 도구 ---------------------------------------------------------------------

# 버전 고정의 원본은 mise.toml이다. mise가 없으면 PATH의 도구를 같은 값과 비교한다.
pinned() { sed -n "s/^$1[[:space:]]*=[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p" mise.toml | head -n1; }

with_tools() {
    if command -v mise >/dev/null 2>&1; then
        # mise exec의 자동 설치를 끈다. 없는 도구는 설치하지 않고 안내만 한다.
        MISE_EXEC_AUTO_INSTALL=false mise exec -- "$@"
    else
        "$@"
    fi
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

# compileSdk { version = release(37) { minorApiLevel = 2 } } -> 37.2
compile_api() { sed -n 's/.*release(\([0-9]*\)) { minorApiLevel = \([0-9]*\) }.*/\1.\2/p' apps/android/app/build.gradle.kts; }

require_android_sdk() {
    local sdk api
    sdk="$(android_sdk)"
    api="$(compile_api)"
    if [ -z "$sdk" ] || [ ! -d "$sdk/platforms/android-$api" ]; then
        die "Android SDK가 준비되지 않았습니다. 요구: platforms;android-${api}, 확인한 위치: ${sdk:-ANDROID_HOME 없음}. 해결: docs/04-android-platform-notes.md §1"
    fi
}

# --- Rust ---------------------------------------------------------------------

ndk_version() { sed -n 's/^ANDROID_NDK_VERSION = "\(.*\)"/\1/p' mise.toml; }

build_rust() {
    local ndk profile=debug flag=""
    require_rust
    if [ "$mode" = release ]; then profile=release; flag=--release; fi
    if [ "$target" = server ]; then
        # shellcheck disable=SC2086 # 빈 플래그는 인자로 넘기지 않는다.
        with_tools cargo build --locked $flag -p weft-server
        echo "==> 산출물"
        echo "target/$profile/weft-server"
        return
    fi
    ndk="$(android_sdk)/ndk/$(ndk_version)"
    [ -d "$ndk" ] || die "Android NDK가 없습니다. 요구: ndk;$(ndk_version), 확인한 위치: $ndk. 해결: docs/04-android-platform-notes.md §1"
    with_tools cargo ndk --version >/dev/null 2>&1 || die "cargo-ndk가 필요합니다. 해결: mise trust && mise install"
    # shellcheck disable=SC2086
    ANDROID_NDK_HOME="$ndk" with_tools cargo ndk -t arm64-v8a -P 26 -o target/jniLibs \
        build --locked $flag -p weft-ffi
    echo "==> 산출물"
    echo target/jniLibs/arm64-v8a/libweft.so
}

# --- 앱 -----------------------------------------------------------------------

require_app() {
    require_java
    require_rust
    require_android_sdk
}

gradle_app() {
    # Kotlin 바인딩은 호스트용 코어에서 만들고 JVM 테스트도 이것을 부른다.
    with_tools cargo build --locked -p weft-ffi --lib
    ANDROID_HOME="$(android_sdk)" with_tools apps/android/gradlew -p apps/android --console=plain "$@"
}

# 서명 설정이 있으면 app-release.apk, 없으면 app-release-unsigned.apk다. 앞선 빌드의 파일과 헷갈리지 않게
# Gradle이 이번에 적은 이름을 읽는다.
app_apk() {
    local dir=apps/android/app/build/outputs/apk/debug name
    [ "$mode" = dev ] || dir=apps/android/app/build/outputs/apk/release
    name="$(sed -n 's/.*"outputFile": *"\([^"]*\)".*/\1/p' "$dir/output-metadata.json" 2>/dev/null | head -n1)"
    if [ -z "$name" ] || [ ! -f "$dir/$name" ]; then die "예상한 산출물이 없습니다: $dir"; fi
    echo "$dir/$name"
}

# 서명 없이 iOS 셸을 만든다. 시뮬레이터에서 볼 때는 WEFT_IOS_SDK=iphonesimulator를 준다(구 LIBREOMI_IOS_SDK 폴백).
build_ios() {
    local sdk="${WEFT_IOS_SDK:-${LIBREOMI_IOS_SDK:-iphoneos}}" triple=aarch64-apple-ios profile=debug configuration=Debug flag="" out
    [ "$(uname -s)" = Darwin ] || die "ios 빌드는 macOS에서만 됩니다. 감지: $(uname -s)"
    xcodebuild -version >/dev/null 2>&1 || die "Xcode가 필요합니다. 해결: docs/04-android-platform-notes.md §11"
    require_rust
    [ "$sdk" = iphoneos ] || triple=aarch64-apple-ios-sim
    if [ "$mode" = release ]; then profile=release; configuration=Release; flag=--release; fi
    # shellcheck disable=SC2086
    IPHONEOS_DEPLOYMENT_TARGET=17.0 with_tools cargo build --locked $flag -p weft-ffi --lib --target "$triple"
    out=apps/ios/Generated
    with_tools cargo run --locked --quiet -p weft-ffi --features bindgen --bin uniffi-bindgen -- \
        generate --library "target/$triple/$profile/libweft.a" --language swift --out-dir "$out"
    mv "$out/weftFFI.modulemap" "$out/module.modulemap"
    # Xcode 프로젝트의 상대 경로와 섞이지 않게 산출물 폴더는 절대 경로로 준다.
    xcodebuild -quiet -project apps/ios/Weft.xcodeproj -target Weft -configuration "$configuration" \
        -sdk "$sdk" SYMROOT="$repo_root/apps/ios/build" OBJROOT="$repo_root/apps/ios/build/obj" \
        CODE_SIGNING_ALLOWED=NO build
    # dylib로 링크되면 이 Mac의 경로를 찾다가 폰에서 뜨지 않는다.
    if otool -L "apps/ios/build/$configuration-$sdk/Weft.app/Weft"* | grep -q 'libweft.dylib'; then
        die "코어가 정적으로 링크되지 않았습니다."
    fi
    echo "==> 산출물"
    echo "apps/ios/build/$configuration-$sdk/Weft.app"
}

build_macos() {
    local profile=debug flag="" bundle="target/macos/Weft.app" contents version build_code bundle_id
    [ "$(uname -s)" = Darwin ] || die "macos 빌드는 macOS에서만 됩니다. 감지: $(uname -s)"
    require_rust
    if [ "$mode" = release ]; then profile=release; flag=--release; fi
    # shellcheck disable=SC2086
    with_tools cargo build --locked $flag -p weft-macos
    version="$(sed -n 's/.*versionName[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' apps/android/app/build.gradle.kts | head -n1)"
    build_code="$(sed -n 's/.*versionCode[[:space:]]*=[[:space:]]*\([0-9][0-9]*\).*/\1/p' apps/android/app/build.gradle.kts | head -n1)"
    bundle_id="$app_id"
    [ "$mode" = release ] || bundle_id="$app_id.next"
    contents="$bundle/Contents"
    rm -rf "$bundle"
    mkdir -p "$contents/MacOS" "$contents/Resources"
    cp "target/$profile/weft-macos" "$contents/MacOS/weft-macos"
    cp apps/macos/assets/Weft.icns "$contents/Resources/Weft.icns"
    cp apps/macos/assets/weft-menubar-template.svg "$contents/Resources/weft-menubar-template.svg"
    sed -e "s/@BUNDLE_ID@/${bundle_id}/g" \
        -e "s/@VERSION@/${version:-0.1.0}/g" \
        -e "s/@BUILD_CODE@/${build_code:-1}/g" \
        apps/macos/Info.plist.in >"$contents/Info.plist"
    local sign_id="${WEFT_SIGNING_IDENTITY:-}"
    if [ -z "$sign_id" ] && command -v security >/dev/null 2>&1; then
        sign_id="$(security find-identity -v -p codesigning 2>/dev/null \
            | sed -n 's/.*"\(Apple Development:[^"]*\)".*/\1/p' \
            | head -n 1 || true)"
    fi
    sign_id="${sign_id:--}"
    # WidgetKit 데스크톱 위젯(.appex) 자동 빌드·번들링 (DQ-6: 로컬 개발 서명 기본 지원)
    local widget_swift="apps/macos/widget/WeftWidget.swift"
    if [ -f "$widget_swift" ] && command -v xcrun >/dev/null 2>&1 && xcrun --find swiftc >/dev/null 2>&1; then
        local appex="$contents/PlugIns/WeftWidget.appex"
        local widget_ent="apps/macos/widget/WeftWidget.local.entitlements"
        if [ -n "${WEFT_SIGNING_TEAM:-}" ] && [ -f "apps/macos/widget/WeftWidget.entitlements" ]; then
            widget_ent="apps/macos/widget/WeftWidget.entitlements"
        fi
        mkdir -p "$appex/Contents/MacOS"
        if xcrun swiftc -parse-as-library -O \
            -target arm64-apple-macosx14.4 \
            -framework SwiftUI -framework WidgetKit -framework Foundation \
            -Xlinker -e -Xlinker _NSExtensionMain \
            -Xlinker -rpath -Xlinker @executable_path/../../../../Frameworks \
            "$widget_swift" -o "$appex/Contents/MacOS/WeftWidget"; then
            sed -e "s/org\.weft\.app\.widget/${bundle_id}.widget/g" \
                -e "s/<string>0\.1\.0<\/string>/<string>${version:-0.1.0}<\/string>/g" \
                -e "s/<string>1<\/string>/<string>${build_code:-1}<\/string>/g" \
                apps/macos/widget/Info.plist >"$appex/Contents/Info.plist"
            if command -v codesign >/dev/null 2>&1; then
                codesign --force --sign "$sign_id" --entitlements "$widget_ent" "$appex" >/dev/null 2>&1 \
                    || codesign --force --sign - --entitlements "$widget_ent" "$appex" >/dev/null 2>&1 \
                    || true
            fi
            echo "==> WidgetKit 번들 포함: WeftWidget.appex ($widget_ent)"
        else
            rm -rf "$appex"
            echo "참고: WeftWidget.appex 컴파일에 실패해 메뉴 막대 위젯만 포함합니다."
        fi
    fi
    if command -v codesign >/dev/null 2>&1; then
        codesign --force --sign "$sign_id" "$bundle" >/dev/null 2>&1 || codesign --force --sign - "$bundle" >/dev/null 2>&1 || true
        echo "==> 서명: $sign_id"
    fi
    echo "==> 산출물"
    echo "$bundle"
}

do_build() {
    if [ "$target" != app ]; then build_rust; return; fi
    if [ "$platform" = ios ]; then build_ios; return; fi
    if [ "$platform" = macos ]; then build_macos; return; fi
    require_app
    build_rust
    if [ "$mode" = release ]; then gradle_app :app:assembleRelease; else gradle_app :app:assembleDebug; fi
    app_apk
}

test_app() {
    if [ "$platform" = macos ]; then
        [ "$(uname -s)" = Darwin ] || die "macos 검사는 macOS에서만 됩니다. 감지: $(uname -s)"
        test_rust -p weft-macos
        return
    fi
    require_app
    echo "==> Android 앱 검사"
    gradle_app :app:testDebugUnitTest :app:lintDebug || die "Android 앱의 테스트나 린트가 실패했습니다."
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
    local apk output
    find_adb
    select_device
    do_build
    apk="$(app_apk)"
    case "$apk" in
        *-unsigned.apk) die "서명 설정이 없어 release를 설치할 수 없습니다. 해결: docs/08-dev-workflow.md §7.2, 또는 --mode dev" ;;
    esac
    echo "==> 설치: $apk -> $device"
    # -r은 앱 데이터를 보존한다. 서명이 다르면 실패하는데, 삭제 후 재설치는 데이터를 지우므로 하지 않는다.
    # 오래된 adb는 설치에 실패해도 0으로 끝나므로 출력도 확인한다.
    # 사용자를 정하지 않으면 앱 클론(듀얼 앱) 프로필에도 설치된다.
    output="$("$adb_bin" -s "$device" install -r --user 0 "$apk" 2>&1)" || { echo "$output" >&2; die "설치에 실패했습니다."; }
    echo "$output"
    case "$output" in *Success*) ;; *) die "설치에 실패했습니다." ;; esac
}

do_run() {
    if [ "$platform" = macos ]; then
        build_macos
        echo "==> 실행: target/macos/Weft.app"
        open "target/macos/Weft.app"
        return
    fi
    local output component="$app_id/$app_ns.MainActivity"
    [ "$mode" = release ] || component="$app_id.next/$app_ns.MainActivity"
    do_install
    echo "==> 실행: $component"
    # am start도 실패를 종료 코드로 알리지 않을 때가 있다.
    output="$("$adb_bin" -s "$device" shell am start -n "$component" 2>&1)" ||
        { echo "$output" >&2; die "앱을 실행하지 못했습니다."; }
    echo "$output"
    case "$output" in *Error*) die "앱을 실행하지 못했습니다." ;; esac
}

# --- 테스트 -------------------------------------------------------------------

do_test() {
    case "$target" in
        core) test_rust -p weft-core -p weft-ffi ;;
        server) test_rust -p weft-server ;;
        app) test_app ;;
        all)
            test_rust -p weft-core -p weft-ffi -p weft-server
            test_app
            ;;
    esac
}

"do_$command_name"
