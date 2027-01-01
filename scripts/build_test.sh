#!/usr/bin/env bash
# build.sh의 동작 계약(docs/specs/build-entrypoint.md)을 SDK와 기기 없이 확인한다.
# 외부 도구만 대역으로 바꾸고, 무엇이 호출됐는지와 파일·종료 코드를 본다. 실제 빌드는 ./build.sh build로 확인한다.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
repo="$work/repo"
bin="$work/bin"
none="$work/none"
sdk="$work/sdk"
mkdir -p "$repo" "$bin" "$none" "$sdk/platforms/android-37.2"
(cd "$root" && git ls-files -co --exclude-standard -z -- \
    build.sh apps/android/app/build.gradle.kts apps/android/app/src/main/cpp/weft_llama_jni.c \
    apps/macos/Info.plist.in apps/macos/assets/Weft.icns apps/macos/assets/weft-menubar-template.svg \
    mise.toml .gitignore | xargs -0 tar cf - ) | tar xf - -C "$repo"
cd "$repo"
git init -q .

export CALLS="$work/calls"
printf '#!/bin/sh\necho "openjdk version \\"17.0.1\\"" >&2\n' >"$bin/java"
rust_version="$(sed -n 's/^rust = .*version = "\([^"]*\)".*/\1/p' mise.toml)"
printf '#!/bin/sh\necho "rustc %s (대역)"\n' "$rust_version" >"$bin/rustc"
cat >"$bin/cargo" <<'EOF'
#!/bin/sh
echo "cargo $*" >>"$CALLS"
case "$1" in "$CARGO_FAIL") exit 1 ;; esac
case "$*" in
    *-p\ weft-llama*)
        mkdir -p target/jniLibs/arm64-v8a
        touch target/jniLibs/arm64-v8a/libweft_llama.so
        ;;
esac
EOF
export CARGO_FAIL=none
cat >"$bin/adb" <<'EOF'
#!/bin/sh
echo "adb $*" >>"$CALLS"
case "$*" in
    devices) printf 'List of devices attached\n'; for d in $DEVICES; do printf '%s\tdevice\n' "$d"; done ;;
    *getprop*) echo arm64-v8a ;;
    *install*) echo "${INSTALL_RESULT:-Success}" ;;
esac
EOF
cat >"$repo/apps/android/gradlew" <<'EOF'
#!/bin/sh
echo "gradlew $*" >>"$CALLS"
out=apps/android/app/build/outputs/apk
apk() { mkdir -p "$out/$1"; echo n >"$out/$1/$2"; printf '{\n      "outputFile": "%s"\n}\n' "$2" >"$out/$1/output-metadata.json"; }
case "$*" in
    *assembleDebug*) apk debug app-debug.apk ;;
    *assembleRelease*) apk release "${RELEASE_APK:-app-release-unsigned.apk}" ;;
esac
exit "${GRADLE_EXIT:-0}"
EOF
chmod +x "$bin"/* "$repo/apps/android/gradlew"

# 실제 mise와 adb가 섞이지 않도록 시스템 경로만 남긴다. /usr/bin에 adb가 있어도 대역이 앞선다.
system_path=/usr/bin:/bin:/usr/sbin:/sbin
passed=0
fail() { echo "실패: $1" >&2; cat "$work/out" >&2; exit 1; }
# expect <종료 코드> <출력에 있어야 할 문구> <인자...>
expect() {
    local want="$1" text="$2" got=0
    shift 2
    : >"$CALLS"
    env -u JAVA_HOME PATH="$tools:$system_path" ANDROID_HOME="$sdk" \
        "${BASH_UNDER_TEST:-/bin/bash}" ./build.sh "$@" >"$work/out" 2>&1 || got=$?
    [ "$got" = "$want" ] || fail "$* -> 종료 코드 $got, 기대 $want"
    grep -Fq -- "$text" "$work/out" || fail "$* -> '$text' 없음"
    passed=$((passed + 1))
}
called() { grep -Fq -- "$1" "$CALLS" || fail "호출되지 않음: $1"; }
not_called() { if grep -Fq -- "$1" "$CALLS"; then fail "호출되면 안 됨: $1"; fi; }

debug_apk=apps/android/app/build/outputs/apk/debug/app-debug.apk
release_apk=apps/android/app/build/outputs/apk/release/app-release.apk
export DEVICES="one"

# 도구가 없어도 되는 것: 도움말, 잘못된 인자.
tools="$none"
expect 0 "사용법" --help
expect 0 "사용법" test --help
expect 2 "사용법"
expect 2 "알 수 없는 명령" deploy
expect 2 "알 수 없는 옵션" build --format aab
expect 2 "android, ios, macos" build --platform windows
expect 2 "dev, release" build --mode debug
expect 2 "가능한 값: app, core, server" build --target api
expect 2 "가능한 값: app, core, server" test --target all
expect 2 "build와 test만" install --target core
expect 2 "build와 test만" run --target server
expect 2 "값이 필요" build --mode
expect 2 "값이 필요" build --mode --target app
expect 2 "받지 않습니다" build --device one
expect 2 "받지 않습니다" build --target server --platform ios
expect 2 "받지 않습니다" test --platform ios
expect 2 "받지 않습니다" test --mode release
expect 2 "받지 않습니다" run --platform ios
expect 2 "받지 않습니다" install --platform ios
expect 2 "받지 않습니다" install --platform macos --device one
expect 2 "받지 않습니다" run --platform macos --device one
expect 2 "build와 test만" install --target server --platform macos
expect 1 "버전이 맞지 않습니다" build
expect 1 "Rust 버전이 맞지 않습니다" test --target core

# Rust 대상.
tools="$bin"
expect 0 "Rust 검사" test --target core
called "cargo fmt --check -p weft-core -p weft-ffi"
called "cargo clippy --locked --all-targets -p weft-core -p weft-ffi -- -D warnings"
called "cargo test --locked -p weft-core -p weft-ffi"
not_called "gradlew"
for step in fmt clippy test; do
    CARGO_FAIL=$step expect 1 "실패했습니다" test --target server
done
expect 0 "target/release/weft-server" build --target server --mode release
called "cargo build --locked --release -p weft-server"
expect 1 "Android NDK가 없습니다" build --target core
ndk_dir="$sdk/ndk/$(sed -n 's/^ANDROID_NDK_VERSION = "\(.*\)"/\1/p' mise.toml)"
mkdir -p "$ndk_dir/toolchains/llvm/prebuilt/darwin-x86_64/bin" \
    "$ndk_dir/toolchains/llvm/prebuilt/darwin-x86_64/sysroot/usr/lib/aarch64-linux-android"
cat >"$ndk_dir/toolchains/llvm/prebuilt/darwin-x86_64/bin/aarch64-linux-android26-clang" <<'EOF'
#!/bin/sh
echo "clang $*" >>"$CALLS"
out=""
prev=""
for a in "$@"; do
    if [ "$prev" = "-o" ]; then out="$a"; fi
    prev="$a"
done
if [ -n "$out" ]; then
    mkdir -p "$(dirname "$out")"
    touch "$out"
fi
EOF
cat >"$ndk_dir/toolchains/llvm/prebuilt/darwin-x86_64/bin/llvm-nm" <<'EOF'
#!/bin/sh
echo "llvm-nm $*" >>"$CALLS"
printf '0000000000001000 T weft_llama_complete\n'
printf '0000000000002000 T weft_llama_unload\n'
printf '0000000000003000 T weft_llama_free_string\n'
if [ "${NM_LEAK:-0}" = "1" ]; then
    printf '0000000000004000 T ggml_init\n'
fi
EOF
touch "$ndk_dir/toolchains/llvm/prebuilt/darwin-x86_64/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so"
chmod +x "$ndk_dir/toolchains/llvm/prebuilt/darwin-x86_64/bin/"*
expect 0 "libweft.so" build --target core
called "cargo ndk -t arm64-v8a"
called "build --locked -p weft-llama"
called "llvm-nm -D --defined-only target/jniLibs/arm64-v8a/libweft_llama.so"
called "clang -shared -fPIC"
[ -f target/jniLibs/arm64-v8a/libweft_llama_jni.so ] || fail "libweft_llama_jni.so 없음"
[ -f target/jniLibs/arm64-v8a/libc++_shared.so ] || fail "libc++_shared.so 없음"
NM_LEAK=1 expect 1 "허용되지 않은 심볼" build --target core

# 앱. 대상 없는 test는 전부 돌리고, 하나라도 실패하면 실패한다.
rmdir "$sdk/platforms/android-37.2"
expect 1 "platforms;android-37.2" test --target app
mkdir -p "$sdk/platforms/android-37.2"
expect 0 "Android 앱 검사" test --target app
called "cargo build --locked -p weft-ffi --lib"
called ":app:testDebugUnitTest :app:lintDebug"
not_called "cargo test"
GRADLE_EXIT=1 expect 1 "테스트나 린트가 실패했습니다" test
expect 0 "Rust 검사" test
called "gradlew"
called "cargo test --locked -p weft-core -p weft-ffi -p weft-server"
expect 0 "$debug_apk" build
called "cargo ndk -t arm64-v8a -P 26 -o target/jniLibs build --locked -p weft-ffi"
called ":app:assembleDebug"
expect 0 "apk/release/app-release-unsigned.apk" build --mode release
called "cargo ndk -t arm64-v8a -P 26 -o target/jniLibs build --locked --release"
called ":app:assembleRelease"
printf '#!/bin/sh\necho Linux\n' >"$bin/uname"
chmod +x "$bin/uname"
expect 1 "macOS에서만" build --platform ios
expect 1 "macOS에서만" install --platform macos
not_called "cargo"
rm "$bin/uname"

# macOS install 계약: 실제 ~/Applications/Weft.app을 건드리지 않고 WEFT_MACOS_INSTALL_DIR과 대역 도구로 검증한다.
macos_apps="$work/Applications"
macos_running="$work/macos_running"
mkdir -p "$macos_apps"
printf '#!/bin/sh\necho Darwin\n' >"$bin/uname"
printf '#!/bin/sh\necho "cargo $*" >>"$CALLS"\ncase "$*" in *--release*) mkdir -p target/release; touch target/release/weft-macos ;; *-p\\ weft-macos*) mkdir -p target/debug; touch target/debug/weft-macos ;; esac\n' >"$bin/cargo"
cat >"$bin/security" <<'EOF'
#!/bin/sh
exit 1
EOF
cat >"$bin/xcrun" <<'EOF'
#!/bin/sh
if [ "${1:-}" = "--sdk" ] && [ "${2:-}" = "macosx" ] && [ "${3:-}" = "--find" ]; then
    case "${4:-}" in
        metal|metallib)
            if [ "${METAL_MISSING:-0}" = "1" ] && [ ! -f "${METAL_INSTALLED_MARKER:-/nonexistent}" ]; then
                exit 1
            fi
            echo "/usr/bin/${4}"
            exit 0
            ;;
    esac
fi
exit 1
EOF
cat >"$bin/xcodebuild" <<'EOF'
#!/bin/sh
echo "xcodebuild $*" >>"$CALLS"
if [ "${1:-}" = "-downloadComponent" ] && [ "${2:-}" = "MetalToolchain" ]; then
    if [ "${METAL_INSTALL_FAIL:-0}" = "1" ]; then
        exit 1
    fi
    if [ -n "${METAL_INSTALLED_MARKER:-}" ]; then
        touch "$METAL_INSTALLED_MARKER"
    fi
    exit 0
fi
exit 0
EOF
cat >"$bin/pgrep" <<'EOF'
#!/bin/sh
if [ -f "$MACOS_RUNNING" ]; then
    cat "$MACOS_RUNNING"
    exit 0
fi
exit 1
EOF
cat >"$bin/osascript" <<'EOF'
#!/bin/sh
echo "osascript $*" >>"$CALLS"
if [ "${OSASCRIPT_STUCK:-0}" != "1" ]; then
    rm -f "$MACOS_RUNNING"
fi
EOF
cat >"$bin/pkill" <<'EOF'
#!/bin/sh
echo "pkill $*" >>"$CALLS"
rm -f "$MACOS_RUNNING"
EOF
cat >"$bin/ditto" <<'EOF'
#!/bin/sh
echo "ditto $*" >>"$CALLS"
if [ "${DITTO_FAIL:-0}" = "1" ]; then
    exit 1
fi
mkdir -p "$2"
cp -R "$1"/. "$2"/
EOF
cat >"$bin/codesign" <<'EOF'
#!/bin/sh
echo "codesign $*" >>"$CALLS"
if [ "${1:-}" = "--verify" ] && [ "${CODESIGN_VERIFY_FAIL:-0}" = "1" ]; then
    echo "invalid signature (대역)" >&2
    exit 1
fi
exit 0
EOF
chmod +x "$bin/uname" "$bin/cargo" "$bin/security" "$bin/xcrun" "$bin/xcodebuild" "$bin/pgrep" "$bin/osascript" "$bin/pkill" "$bin/ditto" "$bin/codesign"

order_lt() {
    local l1 l2
    l1="$(grep -nF -- "$1" "$CALLS" | head -n1 | cut -d: -f1)"
    l2="$(grep -nF -- "$2" "$CALLS" | head -n1 | cut -d: -f1)"
    [ -n "$l1" ] && [ -n "$l2" ] && [ "$l1" -lt "$l2" ] ||
        fail "호출 순서 오류: '$1'(${l1:-없음}) < '$2'(${l2:-없음})"
}

# 1) 존재하지 않는 설치 폴더는 빌드 전에 거부한다.
WEFT_MACOS_INSTALL_DIR="$work/missing-apps" expect 1 "설치 폴더가 없습니다" install --platform macos
not_called "cargo"

# 1-b) Metal Toolchain(metal/metallib) 미설치 시 자동 설치 후 빌드를 진행한다.
metal_marker="$work/metal_installed"
rm -f "$metal_marker"
METAL_MISSING=1 METAL_INSTALLED_MARKER="$metal_marker" \
    expect 0 "Metal Toolchain(metal, metallib)이 없어 설치를 시도합니다" build --platform macos --mode dev
called "xcodebuild -downloadComponent MetalToolchain"
called "cargo build --locked -p weft-macos"
order_lt "xcodebuild -downloadComponent MetalToolchain" "cargo build --locked -p weft-macos"

# 1-c) Metal Toolchain 자동 설치 실패 시 cargo 빌드 전에 중단한다.
rm -f "$metal_marker"
METAL_MISSING=1 METAL_INSTALL_FAIL=1 METAL_INSTALLED_MARKER="$metal_marker" \
    expect 1 "Metal Toolchain 자동 설치에 실패했습니다" build --platform macos --mode dev
called "xcodebuild -downloadComponent MetalToolchain"
not_called "cargo"

# 2) dev 설치: 기존 앱 교체, 정상 종료(osascript), 빌드→스테이징→종료→서명 재검증 순서 확인.
rm -rf "$macos_apps/Weft.app"
mkdir -p "$macos_apps/Weft.app/Contents"
touch "$macos_apps/Weft.app/Contents/old-marker"
printf '4242 %s/Weft.app/Contents/MacOS/weft-macos\n' "$macos_apps" >"$macos_running"
MACOS_RUNNING="$macos_running" WEFT_MACOS_INSTALL_DIR="$macos_apps" \
    expect 0 "설치 완료: $macos_apps/Weft.app" install --platform macos --mode dev
called "cargo build --locked -p weft-macos"
called "ditto target/macos/Weft.app "
called "osascript -e tell application \"$macos_apps/Weft.app\" to quit"
not_called "pkill -x weft-macos"
called "codesign --verify --deep --strict $macos_apps/Weft.app"
order_lt "cargo build --locked -p weft-macos" "ditto target/macos/Weft.app"
order_lt "ditto target/macos/Weft.app" "osascript -e"
order_lt "osascript -e" "codesign --verify --deep --strict $macos_apps/Weft.app"
[ ! -e "$macos_apps/Weft.app/Contents/old-marker" ] || fail "기존 앱 파일이 남아 있음"
[ -f "$macos_apps/Weft.app/Contents/MacOS/weft-macos" ] || fail "새 실행 파일 없음"
grep -Fq "<string>org.weft.app.next</string>" "$macos_apps/Weft.app/Contents/Info.plist" || fail "dev bundle id 오류"
[ -z "$(find "$macos_apps" -maxdepth 1 -name '.Weft.install.*')" ] || fail "임시 스테이징 폴더 잔류"

# 3) release 설치 + osascript 지연 시 TOCTOU pkill 대신 대상 PID만 종료 시도 확인.
rm -rf "$macos_apps/Weft.app"
mkdir -p "$macos_apps/Weft.app/Contents"
printf '4243 %s/Weft.app/Contents/MacOS/weft-macos\n' "$macos_apps" >"$macos_running"
MACOS_RUNNING="$macos_running" OSASCRIPT_STUCK=1 WEFT_MACOS_INSTALL_DIR="$macos_apps" \
    expect 1 "종료하지 못했습니다" install --platform macos --mode release
called "cargo build --locked --release -p weft-macos"
called "osascript -e"
not_called "pkill -x weft-macos"

# 4) 스테이징(ditto) 실패 시 기존 앱과 실행 프로세스를 건드리지 않는다.
rm -rf "$macos_apps/Weft.app" "$macos_running"
mkdir -p "$macos_apps/Weft.app/Contents"
touch "$macos_apps/Weft.app/Contents/old-marker"
printf '4244 %s/Weft.app/Contents/MacOS/weft-macos\n' "$macos_apps" >"$macos_running"
MACOS_RUNNING="$macos_running" DITTO_FAIL=1 WEFT_MACOS_INSTALL_DIR="$macos_apps" \
    expect 1 "스테이징(ditto)에 실패했습니다" install --platform macos
not_called "osascript -e"
not_called "codesign --verify"
[ -f "$macos_apps/Weft.app/Contents/old-marker" ] || fail "ditto 실패 후 기존 앱 유실"
[ -z "$(find "$macos_apps" -maxdepth 1 -name '.Weft.install.*')" ] || fail "ditto 실패 후 임시 폴더 잔류"
rm -f "$macos_running"

# 5) 서명 재검증 실패 시 기존 앱으로 롤백한다.
WEFT_MACOS_INSTALL_DIR="$macos_apps" CODESIGN_VERIFY_FAIL=1 \
    expect 1 "기존 앱을 복원합니다" install --platform macos
[ -f "$macos_apps/Weft.app/Contents/old-marker" ] || fail "서명 실패 후 기존 앱 롤백 실패"
[ -z "$(find "$macos_apps" -maxdepth 1 -name '.Weft.install.*')" ] || fail "서명 실패 후 임시 폴더 잔류"

# 6) 신규 설치에서 서명 재검증 실패 시 깨진 Weft.app을 남기지 않는다.
rm -rf "$macos_apps/Weft.app"
WEFT_MACOS_INSTALL_DIR="$macos_apps" CODESIGN_VERIFY_FAIL=1 \
    expect 1 "설치를 취소합니다" install --platform macos
[ ! -e "$macos_apps/Weft.app" ] || fail "신규 설치 서명 실패 후 Weft.app 잔류"
[ -z "$(find "$macos_apps" -maxdepth 1 -name '.Weft.install.*')" ] || fail "신규 설치 서명 실패 후 임시 폴더 잔류"

rm "$bin/uname" "$bin/security" "$bin/xcrun" "$bin/pgrep" "$bin/osascript" "$bin/pkill" "$bin/ditto" "$bin/codesign"
cat >"$bin/cargo" <<'EOF'
#!/bin/sh
echo "cargo $*" >>"$CALLS"
case "$1" in "$CARGO_FAIL") exit 1 ;; esac
case "$*" in
    *-p\ weft-llama*)
        mkdir -p target/jniLibs/arm64-v8a
        touch target/jniLibs/arm64-v8a/libweft_llama.so
        ;;
esac
EOF
chmod +x "$bin/cargo"

# iOS 환경변수(WEFT_IOS_SDK 우선, LIBREOMI_IOS_SDK 폴백).
printf '#!/bin/sh\necho Darwin\n' >"$bin/uname"
cat >"$bin/xcodebuild" <<'EOF'
#!/bin/sh
if [ "$1" = "-version" ]; then echo "Xcode 16.0"; exit 0; fi
echo "xcodebuild $*" >>"$CALLS"
exit 1
EOF
printf '#!/bin/sh\necho "cargo $*" >>"$CALLS"\ncase "$*" in *uniffi-bindgen*) mkdir -p apps/ios/Generated; touch apps/ios/Generated/weftFFI.modulemap ;; esac\n' >"$bin/cargo"
chmod +x "$bin/uname" "$bin/xcodebuild" "$bin/cargo"
: >"$CALLS"
got=0
env -u JAVA_HOME PATH="$tools:$system_path" ANDROID_HOME="$sdk" WEFT_IOS_SDK=iphonesimulator LIBREOMI_IOS_SDK=iphoneos \
    "${BASH_UNDER_TEST:-/bin/bash}" ./build.sh build --platform ios >"$work/out" 2>&1 || got=$?
[ "$got" = 1 ] || fail "WEFT_IOS_SDK -> 종료 코드 $got, 기대 1"
called "xcodebuild -quiet -project apps/ios/Weft.xcodeproj -target Weft -configuration Debug -sdk iphonesimulator"
called "target/aarch64-apple-ios-sim/debug/libweft.a"
passed=$((passed + 1))
: >"$CALLS"
got=0
env -u JAVA_HOME -u WEFT_IOS_SDK PATH="$tools:$system_path" ANDROID_HOME="$sdk" LIBREOMI_IOS_SDK=iphonesimulator \
    "${BASH_UNDER_TEST:-/bin/bash}" ./build.sh build --platform ios >"$work/out" 2>&1 || got=$?
[ "$got" = 1 ] || fail "LIBREOMI_IOS_SDK fallback -> 종료 코드 $got, 기대 1"
called "xcodebuild -quiet -project apps/ios/Weft.xcodeproj -target Weft -configuration Debug -sdk iphonesimulator"
passed=$((passed + 1))
rm "$bin/uname" "$bin/xcodebuild"
cat >"$bin/cargo" <<'EOF'
#!/bin/sh
echo "cargo $*" >>"$CALLS"
case "$1" in "$CARGO_FAIL") exit 1 ;; esac
case "$*" in
    *-p\ weft-llama*)
        mkdir -p target/jniLibs/arm64-v8a
        touch target/jniLibs/arm64-v8a/libweft_llama.so
        ;;
esac
EOF
chmod +x "$bin/cargo"

# 설치와 실행. 앱을 지우지 않고 본 프로필에만 설치한다.
expect 0 "설치" install
called "adb -s one install -r --user 0 $debug_apk"
not_called "am start"
expect 0 "org.weft.app.next/org.libreomi.app.MainActivity" run
called "am start -n org.weft.app.next/org.libreomi.app.MainActivity"
expect 1 "서명 설정이 없어" install --mode release
not_called "install -r"
# 앞선 빌드의 unsigned 파일이 남아 있어도 새 것을 고른다.
RELEASE_APK=app-release.apk expect 0 "실행: org.weft.app/org.libreomi.app.MainActivity" run --mode release
called "install -r --user 0 $release_apk"
DEVICES="" expect 1 "연결된 Android 기기가 없습니다" install
not_called "gradlew"
DEVICES="one two" expect 1 "여러 대" install
DEVICES="one two" expect 0 "-> two" install --device two
expect 1 "찾을 수 없습니다: three" install --device three
INSTALL_RESULT="Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE]" expect 1 "설치에 실패" run
not_called "am start"

echo "build.sh 계약 확인 ${passed}건 통과"
