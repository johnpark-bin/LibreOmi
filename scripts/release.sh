#!/usr/bin/env bash
# 릴리스 APK를 빌드하고, --dry-run이 아니면 드래프트 GitHub Release에 붙인다.
# .github/workflows/release.yml도 이 스크립트를 쓴다. 절차는 docs/08-dev-workflow.md §7.
#
# 사용법:
#   scripts/release.sh --dry-run     # 빌드와 확인만 한다. GitHub는 건드리지 않는다
#   scripts/release.sh               # 이어서 `gh release create vX.Y.Z --draft`
#
# 서명 키는 Gradle이 LIBREOMI_KEYSTORE_* 환경변수나 apps/android/key.properties에서 읽는다. 이 스크립트는
# 키를 다루거나 출력하지 않는다. 서명 설정이 없으면 서명 없는 APK가 나오고 게시를 거부한다.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

dry_run=false
case "${1:-}" in
    "") ;;
    --dry-run) dry_run=true ;;
    -h|--help) sed -n '2,11p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "알 수 없는 인자: $1" >&2; exit 2 ;;
esac

gradle_file=apps/android/app/build.gradle.kts
version="$(sed -n 's/^[[:space:]]*versionName = "\([^"]*\)".*/\1/p' "$gradle_file")"
code="$(sed -n 's/^[[:space:]]*versionCode = \([0-9]*\).*/\1/p' "$gradle_file")"
core_version="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n1)"
if [ -z "$version" ] || [ -z "$code" ]; then
    echo "오류: $gradle_file에서 버전을 읽지 못했습니다." >&2
    exit 1
fi
if [ "$version" != "$core_version" ]; then
    echo "오류: 앱($version)과 Cargo.toml($core_version)의 버전이 다릅니다." >&2
    exit 1
fi
tag="v$version"

echo "==> LibreOmi $version (versionCode $code) -> $tag"
if ! git diff --quiet || ! git diff --cached --quiet; then
    echo "    경고: 커밋하지 않은 변경이 빌드에 들어갑니다"
fi

./build.sh build --mode release
out=apps/android/app/build/outputs/apk/release
name="$(sed -n 's/.*"outputFile": *"\([^"]*\)".*/\1/p' "$out/output-metadata.json" | head -n1)"
apk="$out/$name"

if command -v sha256sum >/dev/null 2>&1; then sum="$(sha256sum "$apk")"; else sum="$(shasum -a 256 "$apk")"; fi
echo "==> $apk"
echo "    크기 $(du -h "$apk" | cut -f1 | tr -d ' '), sha256 ${sum%% *}"

# 어느 키로 서명했는지 본다. 서명이 없거나 디버그 키면 배포할 수 없다.
apksigner="$(command -v apksigner || true)"
if [ -z "$apksigner" ]; then
    sdk="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
    apksigner="$(find "$sdk/build-tools" -mindepth 2 -maxdepth 2 -name apksigner 2>/dev/null | sort -V | tail -n1)"
fi
problem=""
if [ -z "$apksigner" ]; then
    problem="apksigner가 없어 서명을 확인하지 못했습니다"
elif ! certs="$("$apksigner" verify --print-certs "$apk" 2>&1)"; then
    problem="서명되지 않은 APK입니다"
else
    echo "$certs" | grep -E 'certificate (DN|SHA-256 digest)' || true
    case "$certs" in *"CN=Android Debug"*) problem="디버그 키로 서명한 APK입니다" ;; esac
fi

if [ "$dry_run" = true ]; then
    [ -z "$problem" ] || echo "    경고: $problem. 배포하지 마세요 (docs/08-dev-workflow.md §7.2)"
    echo "==> 확인만 했습니다. 아무것도 올리지 않았습니다."
    exit 0
fi
if [ -n "$problem" ]; then
    echo "오류: $problem. 릴리스를 만들지 않습니다 (docs/08-dev-workflow.md §7.2)." >&2
    exit 1
fi

command -v gh >/dev/null 2>&1 || { echo "오류: gh가 필요합니다." >&2; exit 1; }
if ! git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
    echo "오류: 태그 $tag가 없습니다. 먼저 만들고 push하세요: git tag $tag && git push origin $tag" >&2
    exit 1
fi
if gh release view "$tag" >/dev/null 2>&1; then
    echo "오류: $tag의 GitHub Release가 이미 있습니다." >&2
    exit 1
fi

# 서명한 APK만 여기에 온다.
gh release create "$tag" "$apk" --draft --title "LibreOmi $version" --generate-notes
echo "==> 드래프트를 만들었습니다. GitHub에서 확인하고 직접 공개하세요."
