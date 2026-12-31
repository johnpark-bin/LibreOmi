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
    build.sh apps/android/app/build.gradle.kts mise.toml .gitignore | xargs -0 tar cf - ) | tar xf - -C "$repo"
cd "$repo"
git init -q .

export CALLS="$work/calls"
printf '#!/bin/sh\necho "openjdk version \\"17.0.1\\"" >&2\n' >"$bin/java"
rust_version="$(sed -n 's/^rust = .*version = "\([^"]*\)".*/\1/p' mise.toml)"
printf '#!/bin/sh\necho "rustc %s (대역)"\n' "$rust_version" >"$bin/rustc"
printf '#!/bin/sh\necho "cargo $*" >>"$CALLS"\ncase "$1" in "$CARGO_FAIL") exit 1 ;; esac\n' >"$bin/cargo"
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
mkdir -p "$sdk/ndk/$(sed -n 's/^ANDROID_NDK_VERSION = "\(.*\)"/\1/p' mise.toml)"
expect 0 "libweft.so" build --target core
called "cargo ndk -t arm64-v8a"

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
rm "$bin/uname"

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
printf '#!/bin/sh\necho "cargo $*" >>"$CALLS"\ncase "$1" in "$CARGO_FAIL") exit 1 ;; esac\n' >"$bin/cargo"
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
