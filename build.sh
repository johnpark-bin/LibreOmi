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
  run       Android 기기에 설치하고 바로 실행한다 (macos는 빌드 후 바로 실행)
  install   Android 기기 또는 macOS(~/Applications/Weft.app)에 설치만 한다
  test      테스트와 정적 검사를 실행한다

옵션
  --target <app|core|server>   대상 (기본 app, test에서 생략하면 전부).
                               app은 Android 앱·macOS 앱·iOS 셸, core와 server는 Rust이고 build·test만 받는다
  --platform <android|ios|macos> app을 build·run·install·test할 때의 플랫폼 (기본 android, ios/macos는 macOS 전용)
  --mode <dev|release>         빌드 모드 (기본 dev)
  --device <ID>                Android run·install 대상 기기 (adb devices의 ID, 한 대면 생략 가능)
  -h, --help                   도움말

테스트
  core·server   rustfmt 검사, clippy(경고도 실패), cargo test
  app           android는 호스트용 코어를 빌드해 JVM 테스트와 Android 린트, macos는 rustfmt·clippy·cargo test
  BLE와 실기기 동작은 docs/09-device-verification.md로 확인한다.

요구사항 (해당 작업에 필요한 것만 점검한다)
  server          mise.toml의 Rust
  core            Rust. build는 cargo-ndk와 Android NDK도 필요
  app             android는 core와 같고 mise.toml의 JDK, Android SDK도 필요. ios는 Rust와 Xcode, macos는 Rust(위젯은 swiftc 선택)
  run·install     android는 app과 같고 adb와 기기도 필요. macos install은 ditto·codesign도 필요
SDK와 시스템 도구는 설치하지 않는다.

산출물
  app android   apps/android/app/build/outputs/apk/{debug,release}/ (arm64)
                (release는 서명 설정이 없으면 app-release-unsigned.apk이고 설치할 수 없음)
  app ios       apps/ios/build/{Debug,Release}-iphoneos/Weft.app (서명 없음, 설치 불가)
  app macos     target/macos/Weft.app (로컬 서명, Weft.icns 포함. install 시 ~/Applications/Weft.app)
  core          target/jniLibs/arm64-v8a/{libweft,libweft_llama,libweft_llama_jni,libc++_shared}.so
  server        target/{debug,release}/weft-server
정리는 cargo clean과 apps/android의 ./gradlew clean을 쓴다.

예시
  ./build.sh run
  ./build.sh run --device R3CN30XXXXX
  ./build.sh build --mode release
  ./build.sh build --platform ios
  ./build.sh install --platform macos --mode release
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
    build/app|test/app|run/app|install/app) ;;
    *) reject --platform "$platform" ;;
esac
case "${platform:=android}" in
    android|ios|macos) ;;
    *) die "지원하지 않는 플랫폼: $platform (가능한 값: android, ios, macos)" 2 ;;
esac
if [ "$command_name" = run ] && [ "$platform" = ios ]; then
    die "run 명령은 --platform ios를 받지 않습니다." 2
fi
if [ "$command_name" = install ] && [ "$platform" = ios ]; then
    die "install 명령은 --platform ios를 받지 않습니다." 2
fi
if [ "$command_name" = test ] && [ "$platform" = ios ]; then
    die "test 명령은 --platform ios를 받지 않습니다." 2
fi
if [ "$platform" = macos ] && [ -n "$device" ]; then
    die "$command_name 명령은 --platform macos에서 --device 옵션을 받지 않습니다." 2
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

build_weft_llama_android() {
    local ndk="$1" flag="$2" out_dir="target/jniLibs/arm64-v8a"
    local cand="" prebuilt="" clang="" llvm_nm="" libcxx=""
    local jni_src="apps/android/app/src/main/cpp/weft_llama_jni.c" leaked=""

    # shellcheck disable=SC2086
    ANDROID_NDK_HOME="$ndk" ANDROID_NDK_ROOT="$ndk" with_tools cargo ndk -t arm64-v8a -P 26 -o target/jniLibs \
        build --locked $flag -p weft-llama

    for cand in "$ndk"/toolchains/llvm/prebuilt/*; do
        if [ -d "$cand" ]; then
            prebuilt="$cand"
            break
        fi
    done
    [ -n "$prebuilt" ] || die "NDK LLVM prebuilt 폴더를 찾을 수 없습니다: $ndk/toolchains/llvm/prebuilt"

    clang="$prebuilt/bin/aarch64-linux-android26-clang"
    llvm_nm="$prebuilt/bin/llvm-nm"
    libcxx="$prebuilt/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so"
    [ -x "$clang" ] || die "Android clang을 찾을 수 없습니다: $clang"
    [ -x "$llvm_nm" ] || die "llvm-nm을 찾을 수 없습니다: $llvm_nm"
    [ -f "$libcxx" ] || die "libc++_shared.so를 찾을 수 없습니다: $libcxx"
    [ -f "$out_dir/libweft_llama.so" ] || die "libweft_llama.so 산출물이 없습니다: $out_dir/libweft_llama.so"
    [ -f "$jni_src" ] || die "JNI 브리지 소스가 없습니다: $jni_src"

    # ggml_/llama_ 심볼 유출 0건 및 weft_llama_* C ABI 3종 격리를 자동 검증한다.
    leaked="$("$llvm_nm" -D --defined-only "$out_dir/libweft_llama.so" \
        | awk '{ sym=$NF } sym ~ /^(ggml_|llama_)/ || (sym != "" && sym != "weft_llama_complete" && sym != "weft_llama_unload" && sym != "weft_llama_free_string" && sym !~ /^(_init|_fini|__bss_start|_edata|_end)$/) { print sym }')"
    if [ -n "$leaked" ]; then
        echo "$leaked" >&2
        die "libweft_llama.so에 허용되지 않은 심볼이 노출됐습니다."
    fi

    # android-shared-stdcxx로 링크된 libweft_llama.so의 런타임 의존성 libc++_shared.so를 함께 배치한다.
    cp -f "$libcxx" "$out_dir/libc++_shared.so"

    "$clang" -shared -fPIC -O2 -fvisibility=hidden -Wall -Wextra -Werror \
        -Wl,-z,noexecstack -Wl,-z,max-page-size=16384 \
        "$jni_src" -o "$out_dir/libweft_llama_jni.so" -ldl
}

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
    build_weft_llama_android "$ndk" "$flag"
    echo "==> 산출물"
    echo target/jniLibs/arm64-v8a/libweft.so
    echo target/jniLibs/arm64-v8a/libweft_llama.so
    echo target/jniLibs/arm64-v8a/libweft_llama_jni.so
    echo target/jniLibs/arm64-v8a/libc++_shared.so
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

ensure_macos_metal_toolchain() {
    command -v xcrun >/dev/null 2>&1 ||
        die "Xcode Command Line Tools(xcrun)가 필요합니다. 해결: xcode-select --install 또는 Xcode 설치" 1
    if xcrun --sdk macosx --find metal >/dev/null 2>&1 &&
        xcrun --sdk macosx --find metallib >/dev/null 2>&1; then
        return 0
    fi
    if ! command -v xcodebuild >/dev/null 2>&1; then
        die "Xcode Metal Toolchain(metal, metallib)이 없습니다. Xcode를 설치하고 'sudo xcode-select -s /Applications/Xcode.app/Contents/Developer' 후 'xcodebuild -downloadComponent MetalToolchain'을 실행하세요." 1
    fi
    echo "==> Xcode Metal Toolchain(metal, metallib)이 없어 설치를 시도합니다..."
    if ! xcodebuild -downloadComponent MetalToolchain; then
        die "Xcode Metal Toolchain 자동 설치에 실패했습니다. 해결: 'xcodebuild -downloadComponent MetalToolchain' 또는 Xcode > Settings > Components에서 Metal Toolchain을 설치하세요." 1
    fi
    if ! xcrun --sdk macosx --find metal >/dev/null 2>&1 ||
        ! xcrun --sdk macosx --find metallib >/dev/null 2>&1; then
        die "Xcode Metal Toolchain 설치 후에도 metal/metallib을 찾지 못했습니다. 'sudo xcode-select -s /Applications/Xcode.app/Contents/Developer'로 활성 Xcode 경로를 확인하세요." 1
    fi
}

build_macos() {
    local profile=debug flag="" bundle="target/macos/Weft.app" contents version build_code bundle_id
    [ "$(uname -s)" = Darwin ] || die "macos 빌드는 macOS에서만 됩니다. 감지: $(uname -s)"
    require_rust
    ensure_macos_metal_toolchain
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
                if ! codesign --force --sign "$sign_id" --entitlements "$widget_ent" "$appex" >/dev/null \
                    && ! codesign --force --sign - --entitlements "$widget_ent" "$appex" >/dev/null; then
                    die "WeftWidget.appex 서명에 실패했습니다." 1
                fi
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
        ensure_macos_metal_toolchain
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

macos_stage_dir=""
macos_backup_app=""
macos_dest=""
macos_swapped=0
macos_had_existing=0

cleanup_macos_install() {
    local status=$?
    if [ "$status" -ne 0 ] && [ "$macos_swapped" -eq 1 ]; then
        if [ "$macos_had_existing" -eq 1 ] && [ -n "$macos_backup_app" ] && { [ -e "$macos_backup_app" ] || [ -L "$macos_backup_app" ]; }; then
            if [ -n "$macos_dest" ] && [ "$macos_dest" != "/" ]; then
                rm -rf "$macos_dest" 2>/dev/null || true
            fi
            if ! mv "$macos_backup_app" "$macos_dest"; then
                echo "오류: 기존 앱 롤백에 실패했습니다. 백업 위치: $macos_backup_app" >&2
                return
            fi
        elif [ "$macos_had_existing" -eq 0 ] && [ -n "$macos_dest" ] && [ "$macos_dest" != "/" ]; then
            rm -rf "$macos_dest" 2>/dev/null || true
        fi
    fi
    if [ -n "$macos_stage_dir" ] && [ -d "$macos_stage_dir" ]; then
        rm -rf "$macos_stage_dir"
    fi
}

macos_matching_pids() {
    local target_exec="$1"
    command -v pgrep >/dev/null 2>&1 || return 0
    pgrep -fl weft-macos 2>/dev/null | awk -v exec="$target_exec" '
        {
            pid = $1
            cmd = $0
            sub(/^[0-9]+[[:space:]]+/, "", cmd)
            if (cmd == exec || index(cmd, exec " ") == 1) print pid
        }
    ' || true
}

stop_macos_app() {
    local dest="$1" dest_exec="$1/Contents/MacOS/weft-macos" pids escaped_dest i=0
    pids="$(macos_matching_pids "$dest_exec")"
    [ -n "$pids" ] || return 0
    echo "==> 실행 중인 기존 앱 종료 요청: $dest"
    if command -v osascript >/dev/null 2>&1; then
        escaped_dest="$(printf '%s' "$dest" | sed 's/\\/\\\\/g; s/"/\\"/g')"
        osascript -e "tell application \"$escaped_dest\" to quit" >/dev/null 2>&1 || true
    fi
    while [ "$i" -lt 20 ]; do
        pids="$(macos_matching_pids "$dest_exec")"
        [ -n "$pids" ] || return 0
        sleep 0.25
        i=$((i + 1))
    done
    echo "참고: 정상 종료 응답이 지연되어 대상 weft-macos PID($pids) 종료를 시도합니다."
    # 다른 경로의 weft-macos를 건드리지 않도록(TOCTOU pkill 금지) 경로 매칭된 PID만 종료한다.
    # shellcheck disable=SC2086 # PID 목록은 공백/개행으로 나뉜다.
    kill $pids >/dev/null 2>&1 || true
    i=0
    while [ "$i" -lt 12 ]; do
        pids="$(macos_matching_pids "$dest_exec")"
        [ -n "$pids" ] || return 0
        sleep 0.25
        i=$((i + 1))
    done
    die "기존 Weft.app($dest)을 종료하지 못했습니다. 실행 중인 녹음이나 확인 창을 닫고 직접 종료한 뒤 다시 실행하세요."
}

# WEFT_MACOS_INSTALL_DIR로 설치 폴더를 바꿀 수 있다(기본 ~/Applications, 계약 테스트용).
install_macos() {
    local install_dir="${WEFT_MACOS_INSTALL_DIR:-$HOME/Applications}" src="target/macos/Weft.app"
    local stage_app="" verify_out=""
    [ "$(uname -s)" = Darwin ] || die "macos 설치는 macOS에서만 됩니다. 감지: $(uname -s)"
    command -v ditto >/dev/null 2>&1 || die "ditto가 필요합니다."
    command -v codesign >/dev/null 2>&1 || die "codesign이 필요합니다. Xcode Command Line Tools를 설치하세요."
    install_dir="${install_dir%/}"
    [ -n "$install_dir" ] || install_dir="/"
    [ -d "$install_dir" ] || die "설치 폴더가 없습니다: $install_dir"
    local dest="$install_dir/Weft.app"
    [ "$install_dir" != "/" ] || dest="/Weft.app"

    build_macos
    [ -d "$src" ] || die "빌드 산출물이 없습니다: $src"

    macos_stage_dir="$(mktemp -d "$install_dir/.Weft.install.XXXXXX")" ||
        die "임시 스테이징 폴더를 만들지 못했습니다: $install_dir"
    macos_backup_app="$macos_stage_dir/Weft.app.bak"
    macos_dest="$dest"
    macos_swapped=0
    macos_had_existing=0
    stage_app="$macos_stage_dir/Weft.app"
    trap cleanup_macos_install EXIT

    echo "==> 스테이징: $src -> $stage_app"
    ditto "$src" "$stage_app" || die "앱 스테이징(ditto)에 실패했습니다."

    stop_macos_app "$dest"

    echo "==> 설치: $dest"
    if [ -e "$dest" ] || [ -L "$dest" ]; then
        macos_had_existing=1
        mv "$dest" "$macos_backup_app" || die "기존 앱 백업 이동에 실패했습니다: $dest"
        macos_swapped=1
    fi
    if ! mv "$stage_app" "$dest"; then
        die "새 앱 이동에 실패했습니다: $dest"
    fi
    macos_swapped=1

    if ! verify_out="$(codesign --verify --deep --strict "$dest" 2>&1)"; then
        [ -z "$verify_out" ] || echo "$verify_out" >&2
        if [ "$macos_had_existing" -eq 1 ]; then
            die "서명 검증에 실패했습니다. 기존 앱을 복원합니다."
        fi
        die "서명 검증에 실패했습니다. 설치를 취소합니다."
    fi

    macos_swapped=0
    rm -rf "$macos_stage_dir"
    macos_stage_dir=""
    macos_backup_app=""
    macos_dest=""
    echo "==> 서명 검증 통과"
    echo "==> 설치 완료: $dest"
}

do_install() {
    if [ "$platform" = macos ]; then
        install_macos
        return
    fi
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
