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
mkdir -p "$repo" "$bin" "$none" "$sdk/platforms/android-36" "$sdk/platforms/android-37.2" "$sdk/build-tools/36.0.0"
(cd "$root" && git ls-files -co --exclude-standard -z -- \
    build.sh lib/main.dart android/app/build.gradle.kts apps/android/app/build.gradle.kts ios/Podfile.lock test \
    crates Cargo.toml Cargo.lock pubspec.yaml pubspec.lock l10n.yaml mise.toml .gitignore | xargs -0 tar cf - ) | tar xf - -C "$repo"
cd "$repo"
git init -q .

export CALLS="$work/calls"
flutter_version="$(sed -n 's/^flutter = "\(.*\)"/\1/p' mise.toml)"

cat >"$bin/flutter" <<EOF
#!/bin/sh
case "\$*" in "--version --machine") echo '{"frameworkVersion": "$flutter_version"}'; exit 0 ;; esac
echo "flutter \$*" >>"\$CALLS"
out=build/app/outputs
case "\$*" in
    "pub get"*) exit "\${PUB_EXIT:-0}" ;;
    "build apk"*--debug*) mkdir -p \$out/flutter-apk build/app/intermediates/dex/debug; echo d >\$out/flutter-apk/app-debug.apk ;;
    "build apk"*--release*) mkdir -p \$out/flutter-apk build/app/intermediates/dex/release
        echo a >\$out/flutter-apk/app-arm64-v8a-release.apk; echo b >\$out/flutter-apk/app-armeabi-v7a-release.apk ;;
    "build appbundle"*) mkdir -p \$out/bundle/release; echo c >\$out/bundle/release/app-release.aab ;;
    test*) exit "\${TEST_EXIT:-0}" ;;
esac
EOF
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
    *assembleRelease*) apk release "${NEXT_RELEASE:-app-release-unsigned.apk}" ;;
esac
exit "${GRADLE_EXIT:-0}"
EOF
chmod +x "$bin"/* "$repo/apps/android/gradlew"

# 실제 mise·adb·flutter가 섞이지 않도록 시스템 경로만 남긴다. CI의 /usr/bin에 adb가 있어도 대역이 앞선다.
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

apk=build/app/outputs/flutter-apk/app-debug.apk
release_apk=build/app/outputs/flutter-apk/app-arm64-v8a-release.apk
aab=build/app/outputs/bundle/release/app-release.aab
export DEVICES="one"

# 도구가 없어도 되는 것: 도움말, 잘못된 인자, 파일 정리.
tools="$none"
expect 0 "사용법" --help
expect 0 "network" test --help
expect 2 "사용법"
expect 2 "알 수 없는 명령" deploy
expect 2 "android, ios" build --platform windows
expect 2 "지원하지 않는 조합" build --format docker
expect 2 "지원하지 않는 조합" build --format aab
expect 2 "가능한 값: app, next, core, server" build --target api
expect 2 "가능한 값: app, next, core, server" build --target all
expect 2 "build와 test만" install --target core
expect 2 "받지 않습니다" test --target core --type unit
expect 2 "받지 않습니다" build --target server --format apk
expect 1 "Rust 버전이 맞지 않습니다" test --target core
expect 2 "clean을 지원하지 않습니다" clean --target next --scope all
expect 2 "값이 필요" build --mode
expect 2 "값이 필요" build --mode --format apk
expect 2 "받지 않습니다" build --scope all
expect 2 "받지 않습니다" test --mode release
expect 2 "android의 apk만" run --platform ios
expect 2 "--scope가 필요" clean
expect 2 "알 수 없는 유형" test --type e2e
expect 0 "정리 완료" clean --scope all
expect 1 "Flutter 버전이 맞지 않습니다" build

# 의존성과 복원 실패.
tools="$bin"
mv "$sdk/platforms" "$sdk/away"
expect 1 "platforms;android-36" build
not_called "pub get"
mv "$sdk/away" "$sdk/platforms"
PUB_EXIT=1 expect 1 "복원하지 못했습니다" build
not_called "build apk"

# 빌드, 재사용, 내용 변경 감지.
expect 0 "$apk" build
called "flutter pub get --enforce-lockfile"
called "flutter build apk --no-pub --debug --target-platform android-arm64"
expect 0 "재사용" install
not_called "flutter build"
not_called "pub get"
called "adb -s one install -r --user 0 $apk"
not_called "am start"
expect 0 "재사용" run
called "am start -n org.libreomi.app/.MainActivity"
echo "// 변경" >>lib/main.dart
expect 0 "설치" install
called "flutter build apk"
echo tampered >"$apk"
expect 0 "설치" install
called "flutter build apk"

# 최신 산출물이 있으면 빌드 SDK 없이도 설치된다.
mkdir "$work/adb-only"
cp "$bin/adb" "$work/adb-only/"
tools="$work/adb-only"
expect 0 "재사용" install
tools="$bin"

# 기기 선택과 설치 실패.
DEVICES="" expect 1 "연결된 Android 기기가 없습니다" install
DEVICES="one two" expect 1 "여러 대" install
DEVICES="one two" expect 0 "-> two" install --device two
expect 1 "찾을 수 없습니다: three" install --device three
INSTALL_RESULT="Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE]" expect 1 "설치에 실패" run
not_called "am start"

# 정리는 고른 조합만 지우고, 되풀이해도 성공한다.
expect 0 "$aab" build --mode release --format aab
expect 0 "$release_apk" build --mode release
tools="$none"
expect 0 "삭제: $apk" clean --scope output
[ -e "$release_apk" ] && [ -e "$aab" ] && [ -d build/app/intermediates/dex/debug ] || fail "다른 산출물까지 지웠다"
expect 0 "정리 완료" clean --scope output
expect 0 "삭제: build/app/intermediates/dex/debug" clean --scope intermediate
[ -d build/app/intermediates/dex/release ] || fail "release 중간 파일까지 지웠다"
expect 0 "삭제: $release_apk" clean --scope output --mode release
[ -e "$aab" ] || fail "aab까지 지웠다"
mv build "$work/elsewhere"
ln -s "$work/elsewhere" build
expect 1 "심볼릭 링크" clean --scope all --mode release --format aab
rm build

# 테스트 선택: 유형은 겹치지 않고 합치면 전체다.
tools="$bin"
unset LIBREOMI_NETWORK_TESTS
count_files() { grep '^flutter test' "$CALLS" | grep -o '[^ ]*_test\.dart' | sort | tee "$work/files.$1" | wc -l; }
total="$(find test -name '*_test.dart' | wc -l)"
gated="$(grep -lE "^@Tags\(\['(native|network)'\]\)" -r test | wc -l)"
expect 0 "전체 통과가 아닙니다" test
[ "$(count_files all)" -eq $((total - gated)) ] || fail "전체 선택 수가 다르다"
expect 0 "모두 통과" test --type unit
count_files unit >/dev/null
expect 0 "모두 통과" test --target app --type widget --platform android
count_files widget >/dev/null
sort "$work/files.unit" "$work/files.widget" | diff - "$work/files.all" >/dev/null || fail "unit과 widget의 합이 전체와 다르다"
expect 1 "실행할 수 있는 테스트가 없습니다" test --type native
expect 1 "실행할 수 있는 테스트가 없습니다" test --type network
LIBREOMI_NETWORK_TESTS=1 expect 0 "모두 통과" test --type network
called model_store_network_test.dart
TEST_EXIT=1 expect 1 "테스트가 실패했습니다" test --type unit

# Rust 대상. 대상 없는 test는 Rust와 Flutter를 모두 돌리고, 단계 하나라도 실패하면 실패한다.
expect 0 "Rust 검사" test --target core
called "cargo fmt --check -p libreomi-core -p libreomi-ffi"
called "cargo clippy --locked --all-targets -p libreomi-core -p libreomi-ffi -- -D warnings"
called "cargo test --locked -p libreomi-core -p libreomi-ffi"
not_called "flutter test"
rmdir "$sdk/platforms/android-37.2"
expect 1 "platforms;android-37.2" test --target next
mkdir -p "$sdk/platforms/android-37.2"
expect 0 "새 Android 앱 검사" test --target next
called "cargo build --locked -p libreomi-ffi --lib"
called ":app:testDebugUnitTest :app:lintDebug"
GRADLE_EXIT=1 expect 1 "테스트나 린트가 실패했습니다" test --target next
expect 0 "Rust 검사" test
called "gradlew"
called "cargo test --locked -p libreomi-core -p libreomi-ffi -p libreomi-server"
called "flutter test"
for step in fmt clippy test; do
    CARGO_FAIL=$step expect 1 "실패했습니다" test --target server
done
expect 0 "target/release/libreomi-server" build --target server --mode release
called "cargo build --locked --release -p libreomi-server"
expect 1 "Android NDK가 없습니다" build --target core
mkdir -p "$sdk/ndk/$(sed -n 's/^ANDROID_NDK_VERSION = "\(.*\)"/\1/p' mise.toml)"
expect 0 "liblibreomi.so" build --target core
called "cargo ndk -t arm64-v8a"
expect 0 "apk/release/app-release-unsigned.apk" build --target next --mode release
called "cargo ndk -t arm64-v8a -P 26 -o target/jniLibs build --locked --release"
called ":app:assembleRelease"
expect 0 "org.libreomi.app.next/org.libreomi.app.MainActivity" run --target next
called "install -r --user 0 apps/android/app/build/outputs/apk/debug/app-debug.apk"
expect 1 "서명 설정이 없어" install --target next --mode release
not_called "install -r"
# 서명한 release는 Flutter 앱과 같은 id로 뜬다. 앞선 빌드의 unsigned 파일이 남아 있어도 새 것을 고른다.
NEXT_RELEASE=app-release.apk expect 0 "실행: org.libreomi.app/.MainActivity" run --target next --mode release
called "install -r --user 0 apps/android/app/build/outputs/apk/release/app-release.apk"
printf '#!/bin/sh\necho Linux\n' >"$bin/uname"
chmod +x "$bin/uname"
expect 1 "macOS에서만" build --target next --platform ios
rm "$bin/uname"

echo "build.sh 계약 확인 ${passed}건 통과"
