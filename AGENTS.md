# AGENTS.md — LibreOmi 작업 규칙

이 저장소에서 일하는 모든 코딩 에이전트와 사람이 따르는 규칙 원본이다. `CLAUDE.md`는 이
파일을 가리키는 상대 심볼릭 링크로 유지한다. 규칙이 현실과 맞지 않으면 같은 PR에서 고친다.

## 1. 프로젝트와 고유 제약

Omi 웨어러블용 Flutter 앱이다. BLE로 받은 오디오를 전사(Deepgram 또는 온디바이스
sherpa-onnx)하고 대화·메모리·태스크를 로컬 SQLite에 저장한다. 서버와 계정은 없다. Android가
지원 대상이고 iOS는 빌드 가능한 상태만 유지한다. `kbdevs/omibutfree`(MIT)에서 포크했다.

- `Platform.isAndroid` 분기는 `lib/platform/`에만 둔다. 네이티브 코드(플랫폼 채널)는 문서에
  근거가 있을 때만 추가한다.
- BLE 프로토콜 상수는 [`docs/05-omi-ble-protocol.md`](docs/05-omi-ble-protocol.md)에만 기록한다.
- 파서·상태 머신·저장소를 바꾸면 단위 테스트를 함께 넣는다. BLE는 자동 테스트로 확인할 수 없으므로
  `FakeOmiDevice` 픽스처와 실기기 확인 절차를 남긴다.
- 새 앱 문자열은 `lib/l10n/app_en.arb`와 `app_ko.arb`에 함께 넣는다.
- 문서가 코드와 어긋나면 같은 PR에서 문서를 고친다.

## 2. 금지와 승인 조건

- `flutter_blue_plus`, `opus_flutter`, `sherpa_onnx`, `flutter_foreground_task`의 버전은 전용
  이슈 없이 바꾸지 않는다.
- 비밀 키, 토큰, 개인정보, 기기 시리얼을 커밋하지 않는다.
- `v*` 태그, GitHub Release, Play 게시는 소유자가 요청할 때만 한다.
- `main` 직접 커밋·fast-forward 병합, squash, force push, 강제 삭제를 하지 않는다. push는
  요청받았을 때만 한다.
- 테스트를 지우거나 건너뛰거나 약화해서 통과시키지 않는다. 검증을 줄여야 하면 사유, 복구 조건,
  대체 검증을 제시하고 소유자 확인을 받는다.
- 필수 검증이 실패했거나 빠졌으면 병합하지 않는다. GitHub Actions는 크레딧이 없어 CI가 없는 것으로
  보고, §3의 명령을 로컬에서 실행한 결과로 판단한다.

## 3. 검증 명령

```bash
mise trust && mise install        # 클론마다 한 번
mise exec -- flutter analyze      # 바꾼 파일에 새 경고가 없어야 한다
./build.sh test                   # 전체 테스트
./build.sh build                  # Android 디버그 APK (Android SDK 필요)
./scripts/build_test.sh           # build.sh나 테스트 분류를 바꿨을 때
```

명령과 옵션은 `./build.sh --help`에, Android SDK 준비는
[`docs/04-android-platform-notes.md`](docs/04-android-platform-notes.md) §1에 있다.

## 4. 작업별로 읽을 문서

| 언제 | 문서 |
|------|------|
| 모듈이나 인터페이스를 바꿀 때 | [`docs/03-architecture.md`](docs/03-architecture.md) |
| 비동기, 워커, DB, 로그를 설계하거나 검증 계층을 고를 때 | [`docs/10-design-principles.md`](docs/10-design-principles.md) |
| 화면이나 조작 흐름을 바꿀 때 | [`docs/11-ui-guide.md`](docs/11-ui-guide.md) |
| 권한, 포그라운드 서비스, 빌드 도구, iOS를 다룰 때 | [`docs/04-android-platform-notes.md`](docs/04-android-platform-notes.md) |
| 로드맵 항목을 구현할 때 | [`docs/06-roadmap.md`](docs/06-roadmap.md) |
| `build.sh`를 바꿀 때 | [`docs/specs/build-entrypoint.md`](docs/specs/build-entrypoint.md) |
| 브랜치, 커밋, 테스트 변경, 병합, 정리, 릴리스를 할 때 | [`docs/08-dev-workflow.md`](docs/08-dev-workflow.md) |
| 실기기에서 확인할 때 | [`docs/09-device-verification.md`](docs/09-device-verification.md) |

## 5. 언어와 문서

- 직접 쓰는 문서, 주석, 커밋, 이슈, PR은 한국어로 쓴다. 식별자, 제품명, 명령, 로그, 외부
  라이선스, 자동 생성물은 원문을 유지한다. 예외는
  [`docs/08-dev-workflow.md`](docs/08-dev-workflow.md) §1에 있다.
- 구현 스펙은 `docs/specs/<주제>.md`에 범위, 동작 계약, 수용 기준, 검증 방법, 미결 사항을 적고
  구현·테스트와 함께 고친다. 여러 작업에 걸리는 판단 기준만 이 파일에 올린다.
- `README.md`는 매뉴얼의 진입점이다. 150줄을 넘기지 말고 긴 내용은 `docs/manual/<주제>.md`로
  나눈다. 새 문서는 README의 문서 지도에 등록한다.
- 사용자 동작을 바꾸면 매뉴얼도 고친다. 변경 이력은 Git, 이슈, PR로 관리하고 별도 CHANGELOG는
  두지 않는다.

아래 Graft 블록은 도구가 관리하므로 손으로 고치지 않는다. `graft` 명령이 없으면 일반 검색을 쓴다.

<!-- graft:start -->
## Graft — repo context graph

This repo is indexed in `graft/`: small linked markdown nodes that explain each
system and carry exact file:line spans, kept in sync with the code through git.

For ANY task here — understanding how something works, finding where code lives,
or scoping a change — get context from the graph before grepping or opening
source files. Re-ask freely (it's cheap) and reuse literal identifiers you
already have (symbol, error string, file name) as the query. New to this repo?
Run `graft map` first — a token-budgeted orientation (dir clusters, hubs,
hotspots), no LLM, no key.

- Run `graft ask "<your question>" --source` → ranked nodes with the relevant
  code spans inlined (each hit's ≤8-line crux by default; `--full` for whole
  definitions when the crux isn't enough). Match the tool to the task shape:
  for understanding or editing, the top node IS the answer — cite its
  `covers:` file:line spans and edit straight from `--source`. For
  exhaustive tasks ("every occurrence / every caller of this pattern"), ranked
  results are top-N, not complete — run `graft grep "<literal>"` instead
  (exhaustive over indexed files, grouped by enclosing symbol), falling back
  to raw `grep -rn` only for unindexed files.
- `graft skeleton <file>` → every definition's signature + span, ~10× cheaper
  than reading the file; use it to skim an API surface.
- `graft callers <symbol>` gives precomputed, exact edges — who calls this.
  Add `--direction out` for what it calls, or `--depth N` to walk
  transitively for the full blast radius. For structural questions, skip
  ranking and use this directly.
- Or browse: `graft/INDEX.md` lists every node; follow the links.
- Monorepos and folders of multiple repos rank fairly across sub-projects —
  hits carry `[scope/]` labels naming which one they're from. Narrow with
  `graft ask "<task>" --in <scope>/` once you know where you're working.

If a returned span is truncated ("+N more lines"), open the file at that exact
range before finalizing. Only open source files when a node genuinely lacks a
needed detail, and then at the exact file:line the node points to — never
re-read whole files.

After big code changes, refresh the graph with `graft build` (deterministic,
no API key, $0).
<!-- graft:end -->