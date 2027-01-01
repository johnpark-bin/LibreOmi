# 08 — 개발 워크플로

## 1. 언어 정책

기본은 한국어다. 식별자, 제품명, 명령, 로그, 에러 메시지, 외부 라이선스, 자동 생성물은 원문을 유지한다.

| 산출물 | 기준 |
|--------|------|
| 문서, 주석, 사용자 문구, 커밋, 이슈, PR | 한국어 |
| Android 앱의 문자열 | `values/strings.xml`(영어)과 `values-ko/strings.xml`에 함께 넣는다. 한쪽에만 있으면 린트가 실패한다 |
| 기존 영문 주석 | 일괄 번역하지 않는다. 고치는 주석만 한국어로 바꾼다 |
| 기존 영문 문서 | 실질적으로 고치는 PR에서 통째로 한국어로 옮긴다. 링크나 사실 한두 줄만 고칠 때는 그대로 둔다 |

외부 기여자의 이슈는 어떤 언어든 받고 그 언어로 답한다.
변경 이력은 Git·이슈·PR로 관리하고 별도 `CHANGELOG`와 생성 설정을 두지 않는다. 운영 절차는 `docs/manual/`에 보존하고, 외부 자료·다른 용도의 Changelog·의미가 불분명한 OKF는 일괄 삭제하지 않는다.

## 2. 브랜치, 커밋, 병합

GitHub Actions는 크레딧 때문에 쓰지 않는다. 워크플로를 지우고 저장소 설정에서도 껐다(2026-12-25, 소유자 결정).
병합 전에 로컬에서 다음을 모두 실행한다.

```bash
./scripts/build_test.sh
./build.sh test
./build.sh build                    # Android SDK와 NDK 필요
./build.sh build --platform ios     # 코어나 바인딩을 바꿨을 때 (macOS)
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

병렬 구현을 마쳐도 병합은 **한 세션**이 맡아 의존 순서대로 **한 번에 하나씩** 처리한다. 독립 브랜치마다 아래 1–4단계를 처음부터 반복한다.

1. 실제 기본 브랜치(`main`)를 확인하고 원격이 있으면 `git fetch`한다. 원격 최신 커밋과 앞선 로컬 병합을 모두 포함한 로컬 `main`의 SHA를 `B`로 기록한다. 복구용 참조도 남긴다(`git branch backup/<날짜>-<slug> main`). 원격 추적 브랜치(`origin/main`)만 기준으로 삼거나 여러 브랜치를 미리 일괄 rebase하지 않는다.
2. 작업 브랜치에서 `git rebase main`을 실행하고 충돌 해결과 회귀 검증을 마친다. `main`을 작업 브랜치에 merge해 대신하지 않는다. 검증 대상 커밋 SHA를 `T`로 기록한다. 이미 원격에 올린 브랜치는 force push가 금지이므로 rebase하지 말고 새 이름의 브랜치로 올린다.
3. 병합 직전 `main`으로 전환하고 원격이 있으면 다시 `git fetch`해 원격 기본 브랜치 끝이 `B`이거나 `B`의 조상인지 확인한다. 로컬 `main`의 `HEAD`가 `B`, 작업 브랜치 끝이 `T`인지 확인한다. 아래 조건을 모두 만족할 때만 진행한다.
   - `git merge-base --is-ancestor "$B" "$T"` 성공
   - `git rev-list --merges "$B..$T"` 출력이 비어 있음
   - `"$B..$T"`에 해당 작업 커밋만 있음(중복·예상 밖 커밋 없음)
   기준이나 작업 브랜치가 바뀌었으면 1단계부터 반복하고, 검사 실패·중복·예상 밖 이력은 해소 전 병합하지 않는다.
4. `main`에서 `git merge --no-ff <작업브랜치>`를 실행하고 Git 기본 병합 메시지를 쓴다. 직후 `git rev-parse HEAD^1 HEAD^2` 결과가 순서대로 `B`와 `T`인지 확인하고, 불일치하면 후속 병합과 `push`를 중단한다. 통합 결과를 다시 검증한 뒤, 이 merge 커밋을 포함한 새 `main`에서 다음 브랜치를 1단계부터 처리한다.

- 작업 브랜치 A에서 갈라진 하위 브랜치만 의존 순서대로 최신 A 위로 rebase하고 검증한 뒤 A에 반영한다(`--ff-only` 가능). 커밋이 모두 들어갔는지 확인하고 A만 `main`에 병합한다.
- 브랜치별 merge 커밋과 유형별 커밋을 보존한다. 독립 브랜치 일괄 병합, 커밋별 병합, squash, fixup, `reset --soft` 후 재커밋, `main` fast-forward와 직접 커밋, force push는 하지 않는다. GitHub의 squash·rebase 병합 버튼도 쓰지 않는다.
- push는 요청받았을 때만 일반 push로 한다. 끝나면 변경 요약, 검사 결과, 브랜치별 커밋과 병합, push 결과를 보고한다.

### 2.5 병합 후 정리

`main` 반영·검증과 요청받은 push의 원격 반영을 확인한 뒤 이번 작업의 worktree와 병합된 로컬 브랜치만 정리한다.

1. 미커밋·미추적 파일, 미병합 커밋, 진행 중인 작업과 다른 worktree 사용 여부를 확인한다. 하나라도 있으면 남긴다. 기본 작업 디렉터리, 기본·보호 브랜치, 다른 작업은 보존한다.
2. 대상 worktree 밖에서 `git worktree remove <경로>`, `git branch -d <branch>` 순서로 지운다. `--force`와 `-D`는 쓰지 않는다.
3. 원격 브랜치는 병합과 push가 끝났고 다른 PR이나 작업이 쓰지 않을 때만 지운다.
4. 복구용 참조는 더 필요 없을 때 정리한다. 삭제 대상과 보존 이유를 보고한다.

## 3. 완료 정의

1. 이슈나 스펙의 수용 기준을 충족했고 PR에 적었다. 재작성
   작업(RW-nn)은 [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md), 기능 확장 작업(FX-nn)은
   [`15-feature-expansion-plan.md`](15-feature-expansion-plan.md), 운영·UX 개선 작업(OP-nn)은
   [`16-operations-ux-plan.md`](16-operations-ux-plan.md), macOS 데스크톱·회의 전사·보안 모드·캘린더·다화자 작업(DT-nn)은
   [`17-macos-desktop-plan.md`](17-macos-desktop-plan.md), 완성도 보완·재귀 검수(PL-nn)는
   [`19-polish-and-audit-loop-plan.md`](19-polish-and-audit-loop-plan.md), 타임스탬프·영속화·모바일 정합(UX-nn)은
   [`20-ux-parity-models-timestamp-plan.md`](20-ux-parity-models-timestamp-plan.md), 설정 계층·클라우드·오디오 버그·Galaxy Fold·동등화·위젯 소스(PF-nn)는
   [`21-parity-settings-audio-fold-plan.md`](21-parity-settings-audio-fold-plan.md), 3종 위젯·Omi 버튼·Fold/Live 재설계·macOS ACP·권한/캘린더/검색(WF-nn)은
   [`22-widgets-omi-fold-acp-search-plan.md`](22-widgets-omi-fold-acp-search-plan.md), macOS·Android 온디바이스 모델 교체·실행(OM-nn)은
   [`23-ondevice-model-switching-plan.md`](23-ondevice-model-switching-plan.md), 통합 온디바이스 모델·공용 화자 구분·유형별 UI(UM-nn)는
   [`24-unified-ondevice-models-diarization-plan.md`](24-unified-ondevice-models-diarization-plan.md), 폐쇄망·Zscaler 시스템 인증서 TLS 대응(TLS-nn)은
   [`25-corporate-tls-system-certs-plan.md`](25-corporate-tls-system-certs-plan.md)가 기준이고, 열
   문서에 있는 작업은 그 문서의 상태와 검증 근거까지 고쳐야 끝난다.
2. `./build.sh test`가 통과했고, 화면이나 조작 흐름을 바꿨으면 [`11-ui-guide.md`](11-ui-guide.md) §9, [`14-server-ui-guide.md`](14-server-ui-guide.md) §7, 또는 [`18-desktop-ui-guide.md`](18-desktop-ui-guide.md) §6을 확인했다.
3. 동작이나 프로토콜 가정이 바뀌면 스펙, 매뉴얼, `05-omi-ble-protocol.md`를 함께 고쳤다.
4. 의존성 버전을 범위로 열어 두지 않았다. Rust는 `Cargo.lock`, Gradle은 정확한 버전으로 고정한다.
5. §7.1의 개발 버전 기준을 확인했다.

### 3.1 회귀 테스트

- 바꾸기 전에 유지할 동작, 기존 테스트, 실행 경로, 가능한 변경 전 결과, 공유 코드의 영향 범위를 확인한다. 기능 변경에는 정상, 경계, 실패, 상태 전이 테스트를 넣는다. 버그는 재현 테스트가 실패하는 것을 본 뒤 고친다.
- 구현을 복제한 기대값, 목 출력 확인, 단순 not-throw만으로 검증을 대신하지 않는다.
- 실패는 제품 회귀, 테스트 결함, 환경 문제로 나눈다. 요청된 동작 변경·기능 제거 또는 확인된 테스트 결함일 때만 기존 테스트를 고치고, 근거와 동등 이상의 대체 검증을 PR에 적는다.
- 통과시키려고 테스트를 삭제하거나 주석 처리하지 않는다. `skip`/`xfail`, `only`/`solo`, 실행 대상·CI 제외, assertion 약화, 과도한 목, snapshot·golden 일괄 갱신도 금지다. 검증 축소, 불명확한 변경, 불안정한(flaky) 테스트 격리는 사유, 복구 조건, 대체 검증을 제시하고 소유자 확인을 받는다.
- 테스트와 설정·스크립트·CI diff에서 기존 검증이 계속 수집되고 실제 실행되는지 확인한다.
- 실행한 명령과 결과, 기존 실패와 새 실패, 미실행·삭제·격리·대체한 항목, 잔여 위험을 보고한다. 필수 검증이 실패하거나 누락되면 병합·배포를 중단한다.

## 4. AI 코딩 에이전트와 작업하기

요구사항은 이슈에만 두지 않는다. 이슈나 댓글에서 정한 것은 같은 PR에서 해당 스펙이나 계획에 옮긴다. 이슈를
위임할 때:

1. 이슈 본문을 붙이고, 에이전트가 [`AGENTS.md`](../AGENTS.md)와 그 문서가 링크하는
   문서를 읽게 한다.
2. 어떤 문서 절을 근거로 삼았는지 보고하고, 틀렸으면 같은 PR에서 고치게 한다.
3. 에이전트는 BLE를 테스트할 수 없다. 순수 로직 단위 테스트, 필요한 경우
   재생 픽스처(`crates/core/tests/fixtures/`), 소유자가 폰에서 실행할 정확한 `adb logcat` 필터와 수동 절차를
   산출물로 내야 한다.
4. 소유자가 기기 스모크 체크리스트를 실행하고 결과를 PR에 붙인다.

재작성 작업(RW-nn)은 이슈 본문 대신 [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md)의 작업
항목이 위임 단위다. 인계 절차는 그 문서 §9에 있다. 기능 확장(FX-nn), 운영·UX 개선(OP-nn),
macOS 데스크톱(DT-nn), 완성도 보완(PL-nn), 타임스탬프·모바일 정합(UX-nn), 설정 계층·Fold·동등화(PF-nn), 3종 위젯·ACP·권한·캘린더·검색(WF-nn), 온디바이스 모델 교체·실행(OM-nn), 통합 온디바이스 모델·화자 구분(UM-nn), 폐쇄망·Zscaler 시스템 인증서 TLS 대응(TLS-nn)도
[`15`](15-feature-expansion-plan.md)·[`16`](16-operations-ux-plan.md)·[`17`](17-macos-desktop-plan.md)·[`19`](19-polish-and-audit-loop-plan.md)·[`20`](20-ux-parity-models-timestamp-plan.md)·[`21`](21-parity-settings-audio-fold-plan.md)·[`22`](22-widgets-omi-fold-acp-search-plan.md)·[`23`](23-ondevice-model-switching-plan.md)·[`24`](24-unified-ondevice-models-diarization-plan.md)·[`25`](25-corporate-tls-system-certs-plan.md)의 작업 항목과 §9(또는 §8)를 같은 방식으로 쓴다. 폰이 개발 Mac에 USB로 연결돼 있으면 설치와
`adb logcat` 수집은 에이전트가 하고, 손으로 해야 하는 조작만 소유자가 한다.

## 5. 기기 스모크 체크리스트 (PR에 복사)

`device/`, `session/`, `platform/`을 건드리는 모든 PR에 들어가는 짧은 형식이다. 자세한 절차는
[`09-device-verification.md`](09-device-verification.md) §11–§12에 있고, 바꾼 부분의 절을 수행해 결과를 적는다.
둘이 어긋나면 같은 PR에서 함께 고친다.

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
adb logcat -s LibreOmi LibreOmiDebug BluetoothGatt:V
adb shell dumpsys activity services | grep -i foreground
adb shell dumpsys deviceidle whitelist | grep libreomi
```

## 6. 비밀키와 테스트 계정

- Deepgram 키와 LLM 키는 앱에서만 입력하며 절대 커밋하지 않는다.
  테스트는 페이크를 쓴다.

## 7. 릴리스 (LO-63)

### 7.1 버전 관리

버전은 `apps/android/app/build.gradle.kts`의 `versionName`과 `versionCode`다. `versionName`을 바꾸면 `Cargo.toml`의
`version`도 같은 커밋에서 맞춘다. 내보내기 파일에 그 값이 들어간다. 다르면 `scripts/release.sh`가 멈춘다.
(예고: [`17-macos-desktop-plan.md`](17-macos-desktop-plan.md) `DT-04`·`DT-20`에서 Weft 리브랜딩과 macOS 앱을
반영하면 앱 ID는 `org.weft.app`으로 전환되고, `Info.plist`의 `CFBundleShortVersionString`(버전)·
`CFBundleVersion`(빌드 코드)과 정보 페이지의 빌드 메타데이터도 같은 정본과 자동 동기화한다.)

- `versionName`은 semver이고 `vX.Y.Z` 태그와 GitHub Release 이름이 이 값을 따른다.
- `versionCode`는 이 컴퓨터를 떠나는 모든 빌드에서 올린다. Android는 값이 내려간 업데이트를 거부한다.

**개발 버전.** 작업을 마칠 때 마지막 개발 버전 변경 이후의 누적 차이를 확인한다. 새 기능·주요 동작 개선이나 작은 변경들이 한 기능을 완성했으면 별도 요청 없이 개발 마이너 버전을 한 번 올리고 정본(`apps/android/app/build.gradle.kts`)과 참조(`Cargo.toml`)를 동기화한다. 문구·서식 수정이나 경과 시간만으로는 올리지 않는다. (확인 대상: 기존 메모 "첫 공개 릴리스는 `0.1.0`으로 정해져 있으므로 그 전까지 이름을 올리지 않는다"와 충돌한다. 첫 공개 전 `0.1.0` 고정 유지 여부를 소유자 확인으로 확정한다.)

**고객용 버전.** 직전 배포 이후의 누적 변경과 공개 API·설정·저장 데이터·백업 형식의 호환성으로 정한다. 개발 버전 갱신만으로 고객용 태그, 게시, 배포를 하지 않는다.

### 7.2 서명 키

키는 소유자의 것이고 커밋되지 않으며 재생성할 수 없다. **키를 잃으면 이후 어떤 빌드도
설치된 앱을 업데이트할 수 없다.** 키스토어와 비밀번호를 이 저장소도, 이 노트북 하나도
아닌 곳에 백업한다.

한 번만 생성한다:

```bash
keytool -genkey -v -keystore ~/libreomi-release.jks \
  -keyalg RSA -keysize 4096 -validity 10000 -alias libreomi
```

그다음 `apps/android/key.properties`(git-ignore)로 빌드가 키를 찾게 한다. `storeFile`의 상대 경로는 `apps/android`가
기준이다.

```properties
storeFile=/absolute/path/to/libreomi-release.jks
storePassword=<store password>
keyAlias=libreomi
keyPassword=<key password>
```

환경변수 `LIBREOMI_KEYSTORE_PATH`, `LIBREOMI_KEYSTORE_PASSWORD`, `LIBREOMI_KEYSTORE_ALIAS`, `LIBREOMI_KEY_PASSWORD`가
있으면 먼저 쓴다. 하나라도 없으면 빠진 항목을 Gradle 경고로 알리고 설치할 수 없는 `app-release-unsigned.apk`를
만든다. 서명한 release는 `app-release.apk`이고 id는 `org.libreomi.app`이다.

`scripts/release.sh`는 APK의 서명 인증서를 출력하고, 서명이 없거나 디버그 키면 게시를 거부한다.

### 7.3 릴리스 체크리스트

Play에는 배포하지 않는다(소유자 결정, 2026-12-25). GitHub Release만 만든다.

1. 직전 공개 이후의 병합을 확인해 §7.1에 따라 버전을 정하고 병합한다.
2. §7.4의 업그레이드 확인을 마친다.
3. `scripts/release.sh --dry-run`으로 arm64 APK를 만들고 크기, sha256, 서명 인증서를 본다. 아무것도 올리지 않는다.
4. APK를 폰에 설치하고 §5를 기기 두 대에서 실행한다.
5. 소유자가 요청하면 `git tag vX.Y.Z && git push origin vX.Y.Z`를 실행한 뒤 `scripts/release.sh`를 돌린다. APK가 붙은
   드래프트가 만들어진다. 태그를 push해도 저절로 빌드되거나 게시되지 않는다.
6. 자동으로 만들어진 노트를 사용자 관점의 한국어로 다듬고, 호환성이 바뀌었으면 할 일을 적은 뒤 공개한다.

### 7.4 업그레이드와 복구

- **지원 출발 버전과 경로**: 공개한 모든 버전을 지원 출발 버전으로 삼고, 업그레이드 경로를 릴리스 노트에 명시한다. 아직 공개 버전이 없으므로 첫 릴리스에는 이행 대상이 없다.
- **검증**: SQLite 스키마를 올리면 `crates/core/src/store.rs`에 이전 버전에서 올라오는 테스트를 넣는다. 릴리스 후보는 **중간 개발판을 거치지 않은** 직전 고객 배포 APK의 데이터·설정 위에 `adb install -r --user 0`으로 설치해 배포 후보까지 이행을 검증한다.
- **변환 순서와 고객 조치**: 단계를 건너뛸 수 없으면 필수 변환 순서와 거쳐야 할 중간 버전을 적고, 호환성이 바뀌면 고객이 먼저 해야 할 조치를 릴리스 노트에 명시한다.
- **복구**: Android는 `versionCode`가 낮은 APK로 되돌릴 수 없고 앱을 지우면 데이터가 사라진다. 문제가 생기면 수정한 버전을 더 높은 code로 낸다. 데이터 형식이나 `applicationId`(예: `DT-04` `org.libreomi.app` → `org.weft.app`)를 바꾸는 릴리스는 업데이트 전에 JSON으로 내보내라고 안내한다. 녹음 파일과 API 키는 내보내기에 들어가지 않는다.

## 8. 개인정보 고지

첫 실행에서 무엇을 왜 쓰는지 알리는 화면은 `apps/android/app/src/main/kotlin/org/libreomi/app/ui/PrivacyScreen.kt`,
문안은 두 `strings.xml`의 `privacy_*`다. 권한, 보내는 곳, 저장 위치가 바뀌면 같은 PR에서 화면과 아래 사실을 함께 고친다.

- 처리는 온디바이스, 고른 클라우드 업체, 자기 서버 가운데 사용자가 고른 곳에서 한다. 온디바이스는 모델을
  내려받을 때만 네트워크를 쓴다.
- 사용자가 예비 처리 경로(Fallback)에 클라우드 업체를 직접 추가하면, 앞선 경로가 실패·과부하·미준비일 때
  오디오나 전사문이 그 업체로 전송되고 비용이 발생할 수 있다. 기본값은 Fallback 없음이다.
- `weft-server`(구 `libreomi-server`)는 기본이 로컬 전용이지만, 사용자가 클라우드 전사·LLM(또는 ACP)과 API 키를 직접 설정하면
  서버가 해당 업체로 오디오나 전사문을 보낼 수 있다. 관리 화면과 개인정보 화면에서 그 사실을 알린다.
- 사용자가 적은 이름과 용어를 요약하는 곳으로, Deepgram과 Gemini로 전사하면 그곳으로도 보낸다.
- 전사를 기다리는 오디오는 앱 전용 폴더에 두고 전사한 뒤 지운다.
- 사용자가 고른 폴더에 대화를 Markdown으로 쓴다. 다른 앱이 읽을 수 있다.
- 사용자가 켜면 Tailscale 주소에서 MCP 요청을 받는다. 토큰을 가진 클라이언트가 대화, 메모리, 태스크를 읽고 그
  클라이언트의 업체로 보낼 수 있다. 기본은 꺼짐이고 바꾸는 도구는 없다. 켜 두면
  녹음하지 않을 때도 포그라운드 서비스와 알림으로 열어 둔다.
- `allowBackup="false"`라 Android 자동 백업에 아무것도 들어가지 않는다. 기기 간 이전에서도
  `res/xml/data_extraction_rules.xml`로 모두 뺀다.
- 권한은 `apps/android/app/src/main/AndroidManifest.xml`과 대조한다.
- **3단계 전송 정책(`EgressPolicy`)**: `표준` 외에 `사설망·로컬 전용`(외부 클라우드 및 서버의 클라우드·ACP Fallback을
  프로토콜 헤더 `X-Weft-Local-Only: 1`로 차단, 미보장 서버는 Fail-Closed)과 `기기 내 완결`(모든 원격 전송 차단,
  모델 다운로드·loopback MCP는 별도 opt-in)을 제공한다. `요약 끄기(전사 전용)`로 로컬 LLM 없이도 오프라인 전사를 쓸 수 있다.
- **선택적 로컬 캘린더 읽기(`EventKit`/`READ_CALENDAR`)**: OAuth 없이 기기에 이미 설정된 로컬 캘린더 중 사용자가
  선택한 캘린더만 메모리에서 읽기 전용으로 표시한다. SQLite·백업·LLM 요약·외부 API로 자동 복제/전송하지 않으며,
  권한을 거부해도 Weft 대화 캘린더 뷰는 정상 동작한다.
- **macOS 시스템 오디오·Omi BLE·2차 음성 프로필**: 시스템 오디오는 Core Audio Process Tap으로 수집하며
  전송 정책을 따른다. 2차 화자 음성 프로필은 임베딩 벡터만 로컬 SQLite에 두고 백업·외부 전송에서 제외한다.
