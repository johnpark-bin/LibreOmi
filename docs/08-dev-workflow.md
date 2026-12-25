# 08 — 개발 워크플로

## 1. 언어 정책

기본은 한국어다. 식별자, 제품명, 명령, 로그, 에러 메시지, 외부 라이선스, 자동 생성물은 원문을 유지한다.

| 산출물 | 기준 |
|--------|------|
| 문서, 주석, 커밋, 이슈, PR | 한국어 |
| 새 Android 앱의 문자열 | `values/strings.xml`(영어)과 `values-ko/strings.xml`에 함께 넣는다. 한쪽에만 있으면 린트가 실패한다 |
| Flutter 앱의 문자열 | `app_en.arb`가 템플릿이고 `app_ko.arb`를 같은 PR에서 번역한다. `test/l10n/arb_parity_test.dart`가 어긋남을 잡는다 |
| §8.1 Play Console 선언문 | English. Play Console에 그대로 붙여넣는 원문이다 |
| 기존 영문 주석 | 일괄 번역하지 않는다. 고치는 주석만 한국어로 바꾼다 |
| 기존 영문 문서 | 실질적으로 고치는 PR에서 통째로 한국어로 옮긴다. 링크나 사실 한두 줄만 고칠 때는 그대로 둔다 |

외부 기여자의 이슈는 어떤 언어든 받고 그 언어로 답한다.

## 2. 브랜치, 커밋, 병합

GitHub Actions는 크레딧이 없어 쓰지 않는다. CI가 없는 것으로 보고 병합 전에 로컬에서 다음을 모두
실행한다. 워크플로 파일은 남아 있지만 그 결과를 기다리거나 병합 근거로 삼지 않는다.

```bash
mise exec -- flutter analyze --no-fatal-infos --no-fatal-warnings   # 물려받은 경고 외에 에러가 없어야 한다
./scripts/build_test.sh
./build.sh test
./build.sh build                                                    # Android SDK 필요
```

실행하지 못한 항목은 PR과 결과 보고에 이유와 함께 적는다.

### 2.1 브랜치

- 이름은 `<type>/YYYY-MM-DD-<slug>`다. 예: `feat/2026-12-24-ble-mtu`. type은 `feat`, `fix`,
  `docs`, `refactor`, `test`, `build`, `ci`, `chore` 중 하나다. 이슈 번호는 PR 본문에 적는다.
- 이미 있던 미커밋 변경은 건드리지 않고 요청 범위만 커밋한다.
- 병렬 작업은 담당 코드별로 브랜치와 worktree를 나누고 의존 관계를 PR에 적는다.

### 2.2 커밋

- 제목은 `<gitmoji> <한국어 요약>`, 50자 이내다. 본문에는 바꾼 이유를 적는다.
- 유형별로 나눈다. 한 파일에 유형이 섞였으면 hunk 단위로 나눈다. 코드와 그 코드를 확인하는 테스트는
  같은 커밋에 둘 수 있다.

| gitmoji | 유형 | gitmoji | 유형 |
|---------|------|---------|------|
| ✨ | 기능 | 📦 | 빌드 |
| 🐛 | 버그 수정 | ⬆️ | 의존성 변경 |
| ♻️ | 리팩터링 | 👷 | CI |
| ⚡️ | 성능 | 🔧 | 설정 |
| ✅ | 테스트 | 🔥 | 삭제 |
| 📝 | 문서 | 🔒 | 보안 |

### 2.3 PR

- 제목은 커밋과 같은 형식이고 본문은 [템플릿](../.github/pull_request_template.md)을 채운다.
  GitHub Release 노트가 PR 제목으로 만들어지므로 사용자가 이해할 수 있게 쓴다.
- `device/`, `audio/`, `session/`, `platform/`을 건드리면 §5의 기기 스모크 체크리스트를 채운다.

### 2.4 병합

1. `main`의 현재 커밋을 복구용 참조로 남긴다: `git branch backup/<날짜>-<slug> main`.
2. 브랜치를 최신 `main` 위로 rebase하고 충돌 해결과 검증을 마친다. `main`이 바뀌면 다시 한다. 이미
   원격에 올린 브랜치는 force push가 금지이므로 rebase하지 말고 새 이름의 브랜치로 올린다.
3. `git merge --no-ff <branch>`로 병합하고 Git 기본 병합 메시지를 쓴다.
4. 통합 결과를 다시 검증한다. push는 요청받았을 때만 일반 push로 한다.

- 작업 브랜치 A에서 갈라진 하위 브랜치는 의존 순서대로 최신 A 위로 rebase하고 검증한 뒤 A에
  반영한다(`--ff-only` 가능). 커밋이 모두 들어갔는지 확인하고 A만 `main`에 병합한다.
- 독립 브랜치는 하나씩, 앞선 병합이 들어간 최신 `main`에 rebase해서 병합한다. 다른 브랜치의 커밋을
  중복해서 넣지 않는다.
- 여러 독립 브랜치 일괄 병합, 커밋별 병합, squash, fixup, `reset --soft` 후 재커밋, `main`
  fast-forward와 직접 커밋, force push는 하지 않는다. GitHub의 squash·rebase 병합 버튼도 쓰지 않는다.
- 끝나면 변경 요약, 검사 결과, 브랜치별 커밋과 병합, push 결과를 보고한다.

### 2.5 병합 후 정리

`main` 반영과 검증, 요청받은 push의 원격 반영을 확인한 뒤 이번 작업의 것만 정리한다.

1. 미커밋·미추적 파일, 미병합 커밋, 다른 worktree의 사용 여부를 확인한다. 하나라도 있으면 남긴다.
2. 대상 worktree 밖에서 `git worktree remove <경로>`, `git branch -d <branch>` 순서로 지운다.
   `--force`와 `-D`는 쓰지 않는다.
3. 원격 브랜치는 병합과 push가 끝났고 다른 PR이나 작업이 쓰지 않을 때만 지운다.
4. 복구용 참조는 더 필요 없을 때 지운다. 지운 것과 남긴 이유를 보고한다.

## 3. 완료 정의

1. 이슈나 스펙의 수용 기준을 충족했고 PR에 적었다. Flutter 항목(LO-nn)은
   [`07-backlog.ko.md`](07-backlog.ko.md), 재작성
   작업(RW-nn)은 [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md), 기능 확장 작업(FX-nn)은
   [`15-feature-expansion-plan.md`](15-feature-expansion-plan.md)가 기준이고, 뒤의 두
   문서에 있는 작업은 그 문서의 상태와 검증 근거까지 고쳐야 끝난다.
2. 바꾼 파일에 새 `flutter analyze` 경고가 없고 `./build.sh test`가 통과했다.
3. 동작이나 프로토콜 가정이 바뀌면 스펙, 매뉴얼, `05-omi-ble-protocol.md`를 함께 고쳤다.
4. 네이티브 플러그인(BLE, opus, sherpa, foreground task)에 새 `^` 버전 범위를 추가하지 않았다.
5. §7.1의 개발 버전 기준을 확인했다.

### 3.1 회귀 테스트

- 바꾸기 전에 유지할 동작, 기존 테스트, 공유 코드를 쓰는 곳을 확인한다. 기능 변경에는 정상, 경계,
  실패, 상태 전이 테스트를 넣는다. 버그는 재현 테스트가 실패하는 것을 본 뒤 고친다.
- 구현을 복제한 기대값, 목 출력 확인, 예외가 없다는 확인만으로 검증을 대신하지 않는다.
- 실패는 제품 회귀, 테스트 결함, 환경 문제로 나눈다. 요청된 동작 변경이나 확인된 테스트 결함일 때만
  기존 테스트를 고치고, 근거와 같은 수준 이상의 대체 검증을 PR에 적는다.
- 통과시키려고 테스트를 삭제하거나 주석 처리하지 않는다. `skip`, `solo`, 실행 대상 제외, assertion
  약화, 과도한 목, golden 일괄 갱신도 마찬가지다. 불안정한 테스트를 격리하려면 사유, 복구 조건, 대체
  검증을 제시하고 소유자 확인을 받는다.
- 테스트, `dart_test.yaml`, `build.sh`를 바꾸면 기존 테스트가 계속 수집되고 실행되는지 확인한다.
- 실행한 명령과 결과, 기존 실패와 새 실패, 미실행·삭제·격리·대체한 항목, 남은 위험을 보고한다.

## 4. AI 코딩 에이전트와 작업하기

요구사항은 이슈에만 두지 않는다. 이슈나 댓글에서 정한 것은 같은 PR에서 해당 스펙이나 계획에 옮긴다. 이슈를
위임할 때:

1. 이슈 본문을 붙이고, 에이전트가 [`AGENTS.md`](../AGENTS.md)와 그 문서가 링크하는
   문서를 읽게 한다.
2. 어떤 문서 절을 근거로 삼았는지 보고하고, 틀렸으면 같은 PR에서 고치게 한다.
3. 에이전트는 BLE를 테스트할 수 없다. 순수 로직 단위 테스트, 필요한 경우
   `FakeOmiDevice` 픽스처, 소유자가 폰에서 실행할 정확한 `adb logcat` 필터와 수동 절차를
   산출물로 내야 한다.
4. 소유자가 기기 스모크 체크리스트를 실행하고 결과를 PR에 붙인다.

재작성 작업(RW-nn)은 이슈 본문 대신 [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md)의 작업
항목이 위임 단위다. 인계 절차는 그 문서 §9에 있다. 기능 확장 작업(FX-nn)도
[`15-feature-expansion-plan.md`](15-feature-expansion-plan.md)의 작업 항목과 §9를 같은 방식으로 쓴다. 폰이 개발 Mac에 USB로 연결돼 있으면 설치와
`adb logcat` 수집은 에이전트가 하고, 손으로 해야 하는 조작만 소유자가 한다.

## 5. 기기 스모크 체크리스트 (PR에 복사)

`device/`, `audio/`, `session/`, `platform/`을 건드리는 **모든 PR**에 들어가는 짧은
형식이다. 긴 형식은 PR #40–#86의 소유자 검증 단계를 중복 제거·재정렬한 하나의
워크스루로, 기대값과 캡처 방법까지 담고 있다:
**[`09-device-verification.md`](09-device-verification.md)**. 배치 검증 세션에서는 긴
형식을, PR마다는 아래 체크리스트를 쓴다. 둘이 어긋나면 같은 PR에서 둘 다 고친다.
아래는 Flutter 앱 기준이다. 새 Android 앱은 [`09-device-verification.md`](09-device-verification.md) §11–§12에서 바꾼
부분의 절을 수행하고 결과를 적는다.

```
기기: <제조사/모델/Android 버전>   펌웨어: <Omi firmware>   빌드: <commit>
[ ] 권한 요청 순서 정상 (알림 → BLE → (마이크))
[ ] 스캔에서 Omi 표시, 연결 10초 이내
[ ] logcat 에서 MTU >= 86 확인, 오디오 패킷 길이 83
[ ] 라이브 자막 2초 이내 표시
[ ] 화면 끄고 10분 후에도 자막 누적 (M2 이후)
[ ] 범위 이탈 → 복귀 시 30초 내 재연결 (M2 이후)
[ ] 더블탭 → 대화 저장 알림, History 에 표시
[ ] 싱글탭 → 질문 → 싱글탭 → 알림으로 답변
[ ] 배터리/펌웨어/게인/LED 읽기·쓰기
[ ] 앱 종료 후 재시작 시 자동 재연결
```

유용한 logcat 필터:

```bash
adb logcat -s flutter:V FlutterBluePlus:V BluetoothGatt:V
adb shell dumpsys activity services | grep -i foreground
adb shell dumpsys deviceidle whitelist | grep libreomi
```

## 6. 비밀키와 테스트 계정

- Deepgram 키와 LLM 키는 앱에서만 입력하며 절대 커밋하지 않는다. CI에는 키가 없고,
  테스트는 페이크를 쓴다.
- 노트북에서 도는 에이전트를 위해 테스트에는 `sqflite_common_ffi`를 써서 기기 DB가
  필요 없다.

## 7. 릴리스 (LO-63)

### 7.1 버전 관리

`pubspec.yaml`이 `version: <name>+<code>`를 갖는다. LibreOmi는 `0.1.0+1`에서 다시
시작한다. 업스트림 omibutfree의 `2.1.0`은 이 포크를 설명하지 않으므로 이어 쓰지 않는다.

- `<name>`은 semver이고, `vX.Y.Z` 태그와 GitHub Release 이름이 이 값을 따른다.
- `<code>`는 Android `versionCode`가 되며 **항상 증가**한다. 버전 이름이 내려가도
  마찬가지다. Android와 Play 모두 code가 뒤로 간 업데이트를 거부한다. 이 머신을 떠나는
  모든 빌드에서 올리고, 버전 이름을 올릴 때만 올리는 것이 아니다.
- `--split-per-abi`를 쓰면 Flutter Gradle 플러그인이 APK마다 `1000 * ABI_VERSION`을
  더하므로, 한 빌드의 arm64·armeabi APK가 자동으로 서로 다른 순서의 code를 갖는다.
- 버전의 정본은 `pubspec.yaml`이다. 이름을 바꾸면 `lib/data/export_import.dart`의
  `exportAppVersion`도 같은 커밋에서 맞춘다.

**개발 버전.** 첫 공개 릴리스는 `0.1.0`으로 정해져 있으므로 그 전까지 이름을 올리지 않는다. 첫 공개
이후에는 작업을 마칠 때 마지막 버전 변경 뒤에 쌓인 차이를 확인한다. 새 기능이나 주요 동작 개선이
완성됐으면 요청이 없어도 마이너 버전을 한 번 올린다. 문구·서식 수정이나 시간이 지났다는 이유로는
올리지 않는다.

**고객용 버전.** 직전 공개 이후의 누적 변경과 설정·저장 데이터·백업 형식의 호환성으로 정한다. 개발
버전을 올렸다고 태그, 게시, 배포를 하지 않는다.

### 7.2 서명 키

키는 소유자의 것이고 커밋되지 않으며 재생성할 수 없다. **키를 잃으면 이후 어떤 빌드도
설치된 앱을 업데이트할 수 없다.** 키스토어와 비밀번호를 이 저장소도, 이 노트북 하나도
아닌 곳에 백업한다.

한 번만 생성한다:

```bash
keytool -genkey -v -keystore ~/libreomi-release.jks \
  -keyalg RSA -keysize 4096 -validity 10000 -alias libreomi
```

그다음 `android/key.properties`로 빌드가 키를 찾게 한다. 이 파일은 git-ignore이며
`.gitignore`가 `*.jks` / `*.keystore`도 덮어 키스토어가 실수로 추가되지 않는다:

```properties
storeFile=/absolute/path/to/libreomi-release.jks
storePassword=<store password>
keyAlias=libreomi
keyPassword=<key password>
```

`android/app/build.gradle.kts`는 서명 자료를 다음 순서로 찾는다.

1. `LIBREOMI_KEYSTORE_PATH`, `LIBREOMI_KEYSTORE_PASSWORD`, `LIBREOMI_KEYSTORE_ALIAS`,
   `LIBREOMI_KEY_PASSWORD` 환경변수 — CI가 시크릿으로 주입하는 경로
2. `android/key.properties`
3. 둘 다 없으면 릴리스 빌드가 **디버그** 키로 대체되고, 빠진 항목을 이름으로 알리는
   Gradle 경고를 남긴다. 기여자와 CI 컴파일 확인에서 `flutter build apk --release`가
   계속 동작하게 하기 위해서다. 디버그로 서명된 APK는 절대 배포하지 않는다.

`flutter build`는 Gradle 출력을 걸러 내므로 그 경고는 직접 Gradle을 실행할 때만 보인다
(`cd android && ./gradlew :app:signingReport`). **권위 있는 확인은 서명 인증서이지,
경고의 부재가 아니다.** `scripts/release.sh`는 실행할 때마다 인증서를 출력하고,
디버그로 서명된 산출물의 GitHub Release 생성을 거부한다.

**새 Android 앱**(`apps/android`)은 같은 환경변수와 `apps/android/key.properties`(git-ignore)를 읽는다.
`storeFile`의 상대 경로는 `apps/android`가 기준이다. 하나라도 없으면 디버그 키로 바꾸지 않고 빠진 항목을
Gradle 경고로 알린 뒤 `app-release-unsigned.apk`를 만든다. 서명한 release는 `app-release.apk`이고 id가
Flutter 앱과 같은 `org.libreomi.app`이라, 같은 키로 설치하면 Flutter 앱을 덮어쓴다.

어떤 키가 APK에 서명했는지 확인한다. `scripts/release.sh`가 이 값을 출력하고
`CN=Android Debug`를 보면 크게 경고한다:

```bash
# newest installed build-tools, the same one release.yml picks (release.sh prefers an
# apksigner already on PATH, then falls back to this)
"$(find "$ANDROID_HOME/build-tools" -mindepth 2 -maxdepth 2 -name apksigner | sort -V | tail -n1)" \
  verify --print-certs build/app/outputs/flutter-apk/app-arm64-v8a-release.apk
```

CI에서는 같은 키스토어를 저장소 시크릿 `LIBREOMI_KEYSTORE_BASE64`
(`base64 -i ~/libreomi-release.jks`), `LIBREOMI_KEYSTORE_PASSWORD`,
`LIBREOMI_KEYSTORE_ALIAS`, `LIBREOMI_KEY_PASSWORD`에 넣는다.

### 7.3 릴리스 체크리스트

1. 직전 공개 이후의 병합을 확인해 §7.1에 따라 버전을 정하고 병합한다.
2. §7.4의 업그레이드 확인을 마친다.
3. `scripts/release.sh --dry-run` — `build.sh`로 `app-arm64-v8a-release.apk`,
   `app-armeabi-v7a-release.apk`, `app-release.aab`을 빌드하고 크기·sha256·서명 인증서를
   출력하며 아무것도 업로드하지 않는다. 인증서가 디버그 키가 **아님**을 확인한다.
4. arm64 APK를 폰에 설치하고 §5 스모크 체크리스트를 기기 두 대에서 실행한다.
5. 소유자가 요청하면 `git tag vX.Y.Z && git push origin vX.Y.Z`를 실행한 뒤 `scripts/release.sh`를
   `--dry-run` 없이 로컬에서 실행한다. 산출물 세 개가 붙은 드래프트 릴리스가 만들어진다.
   `.github/workflows/release.yml`에는 기대지 않는다. 드래프트가 이미 있으면 스크립트가 멈춘다.
6. 드래프트의 노트는 병합된 PR 제목으로 자동 생성된다. 사용자 관점의 한국어로 다듬고, 호환성이
   바뀌었으면 사용자가 할 일을 적은 뒤 공개한다.
7. Play 내부 테스트에는 `app-release.aab`를 쓴다. 이 저장소의 자동화 범위 밖이므로 Play
   Console에서 수동 업로드한다
   (<https://support.google.com/googleplay/android-developer/answer/9859152>). 업로드
   전에 §8을 다시 읽고 현재 앱 내 고지 문안을 Play Console의 민감 권한 선언에 붙여넣는다.
   Play는 양식의 주장과 앱이 보여 주는 내용을 대조한다.

### 7.4 업그레이드와 복구

- **지원 출발 버전**: 공개한 모든 버전이다. 아직 공개 버전이 없으므로 첫 릴리스에는 이행 대상이 없다.
  내부 빌드의 SQLite 스키마는 v1부터 현재 버전까지 `lib/data/db.dart`가 순서대로 올린다.
- **확인**: 스키마나 설정 저장 방식을 바꾸면 `test/data/db_test.dart`에 이전 버전에서 바로 올라오는
  테스트를 추가한다. 릴리스 후보는 직전 공개 APK에서 만든 데이터 위에 중간 개발판 없이
  `adb install -r --user 0`으로 설치해 확인한다. 절차는 [`09-device-verification.md`](09-device-verification.md) §8이다.
- **순서가 필요한 변환**: 단계를 건너뛸 수 없으면 순서와 거쳐야 할 버전을 릴리스 노트에 적는다.
- **복구**: Android는 `versionCode`가 낮은 APK로 되돌릴 수 없고 앱을 지우면 데이터가 사라진다.
  문제가 생기면 수정한 버전을 더 높은 code로 낸다. 데이터 형식을 바꾸는 릴리스는 업데이트 전에
  JSON으로 내보내라고 안내한다. SD 카드 녹음 파일과 API 키는 내보내기에 포함되지 않는다.

## 8. Play 민감 권한과 고지 (LO-64)

Play는 마이크·위치·항상 백그라운드 접근을 쓰는 앱이 **데이터 사용 전에, 앱 안에서**,
사용자가 놓칠 수 없는 화면으로 무엇을 왜 수집하는지 알리도록 요구한다. LibreOmi는
`lib/pages/permissions_rationale_page.dart`로 이를 수행한다. 첫 실행에서 한 번
(`SettingsService.rationaleShown`) 보여 주고, 이후에는 실시간 탭에서 다시 열 수 있다.
이 화면은 권한 상태를 **표시**만 하고, 각 권한은 실제 사용 시점에 요청한다.
`docs/04-android-platform-notes.md` §3이 요구하는 방식이다.

**이 절과 그 화면을 함께 유지한다.** 화면이 고지이고, 아래 문안은 그 화면을 Play
Console용으로 바꾼 것이다. 한쪽을 바꾸면 같은 PR에서 다른 쪽도 바꾼다.

### 8.1 선언 초안 (English, Play Console에 그대로 붙여넣기)

> LibreOmi records audio from a connected Omi wearable or from the phone's microphone, and only
> while the user has started a capture. The audio is transcribed either entirely on the device or,
> if the user enters their own Deepgram API key, by sending it to Deepgram. Conversation text is
> sent to an LLM endpoint only when the user supplies a key for one. LibreOmi has no server and no
> account: with no keys entered, no capture is sent to any service. Transcripts, conversations,
> memories, tasks and chat history are stored in the app's private SQLite database, and recordings
> synced from the wearable's SD card are stored as audio files in the app's private support
> directory. API keys are stored encrypted under a key held in the Android keystore. Android's
> automatic backup is left on (`allowBackup` default), so the database and the synced recordings
> are part of the user's Google account backup; the API keys and the downloaded speech models are
> excluded from it (`res/xml/backup_rules.xml`, `res/xml/data_extraction_rules.xml`). The user can
> export the four content tables as JSON or remove everything by clearing the app's data.
>
> Permissions and their purpose:
>
> - `BLUETOOTH_SCAN` / `BLUETOOTH_CONNECT` — discover and connect to the user's Omi wearable.
>   The scan is filtered to Omi devices and is never used to derive location; the manifest
>   carries `android:usesPermissionFlags="neverForLocation"`.
> - `ACCESS_FINE_LOCATION` (Android 11 and below only, `maxSdkVersion="30"`) — required by those
>   OS versions for any BLE scan. Location is never read.
> - `RECORD_AUDIO` — capture from the phone microphone when the user picks it as the source.
> - `POST_NOTIFICATIONS` — the ongoing capture notification and conversation-saved alerts.
> - `FOREGROUND_SERVICE` (`microphone` / `connectedDevice` types) — keep capture and transcription
>   running while the screen is off. No data is collected that is not already covered above.
> - `REQUEST_IGNORE_BATTERY_OPTIMIZATIONS` — optional; OEM battery managers otherwise stop the
>   capture service.
> - `SCHEDULE_EXACT_ALARM` — optional, and only used when the user turns on exact task reminders.
>   A reminder is delivered inexactly when the permission is absent; no additional data is
>   collected either way.

### 8.2 제출 전

- 각 항목을 `android/app/src/main/AndroidManifest.xml`과 대조한다. 매니페스트가
  권위이고 이 목록은 사본이다.
- 매니페스트의 모든 권한이 위 목록에 있고 고지 화면에 행이 있어야 한다. 앞으로 이슈가
  권한을 추가하면 같은 PR에서 둘 다 추가한다. 매니페스트보다 좁은 선언은 Play가
  거부하는 바로 그 형태다.
- 같은 사실로 데이터 안전성 양식을 채운다. 오디오와 "기타 사용자 생성 콘텐츠"는
  수집되며, 사용자가 직접 설정한 전사/LLM 엔드포인트 외에는 제3자와 공유하지 않고,
  광고나 분석에 쓰지 않는다.
- 백업 주장은 두 XML 규칙 파일이 사실일 때만 참이다. 앞으로 이슈가 데이터
  디렉터리를 추가하면(LO-50이 `<app support>/sdcard/`를 추가한 것처럼) 제외 여부를
  정하고 이 절, 고지 화면, `docs/04-android-platform-notes.md` §9를 함께 고친다.

### 8.3 새 Android 앱

고지 화면은 `apps/android/app/src/main/kotlin/org/libreomi/app/ui/PrivacyScreen.kt`, 문안은 두
`strings.xml`의 `privacy_*`다. 8.1은 Flutter 앱의 사실이므로 새 앱을 게시할 때는 아래에 맞춰 고친다.

- 처리는 온디바이스, 고른 클라우드 업체, 자기 서버 가운데 사용자가 고른 곳에서 한다. 온디바이스는 모델을
  내려받을 때만 네트워크를 쓴다.
- 사용자가 적은 이름과 용어를 요약하는 곳으로, Deepgram과 Gemini로 전사하면 그곳으로도 보낸다.
- 전사를 기다리는 오디오는 앱 전용 폴더에 두고 전사한 뒤 지운다.
- 사용자가 고른 폴더에 대화를 Markdown으로 쓴다. 다른 앱이 읽을 수 있다.
- 사용자가 켜면 Tailscale 주소에서 MCP 요청을 받는다. 토큰을 가진 클라이언트가 대화, 메모리, 태스크를 읽고 그
  클라이언트의 업체로 보낼 수 있다. 기본은 꺼짐이고 바꾸는 도구는 없다. 켜 두면
  녹음하지 않을 때도 포그라운드 서비스와 알림으로 열어 둔다.
- `allowBackup="false"`라 Android 자동 백업에 아무것도 들어가지 않는다. 기기 간 이전에서도
  `res/xml/data_extraction_rules.xml`로 모두 뺀다.
- 권한은 `apps/android/app/src/main/AndroidManifest.xml`과 대조한다.
