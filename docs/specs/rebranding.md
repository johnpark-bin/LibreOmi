# 스펙: Weft 리브랜딩 및 하위 호환 이행

[`../17-macos-desktop-plan.md`](../17-macos-desktop-plan.md) `DT-02`–`DT-04`의 기준 스펙이다.
프로젝트명을 `LibreOmi`에서 **Weft**로 단계적 완전 전환할 때의 식별자 매핑과 구 데이터 무손실 이행
계약을 정한다.

## 범위

- Rust 워크스페이스 크레이트·라이브러리·실행 파일 이름 전환(`DT-03`)
- SQLite DB, 서버 데이터 폴더, 프로토콜 헤더, Obsidian 날짜 노트 마커, 백업 파일명, 환경변수의
  하위 호환 읽기·자동 이행(`DT-03`)
- Android·iOS 앱 ID(`org.weft.app`), 표시명(`Weft`), 앱 아이콘([`../../assets/app-icon/`](../../assets/app-icon/README.md)),
  `build.sh`·`scripts/build_test.sh`·`scripts/release.sh` 전환(`DT-04`)
- 신규 `apps/macos`는 처음부터 `weft-macos`(`Weft.app`, `org.weft.app`)로 작성한다(`DT-20`)

포크 출처(`kbdevs/omibutfree`, MIT), `LICENSE`, 과거 계획 문서(`docs/12`·`15`·`16`)와 감사 기록의
역사적 명칭(`LibreOmi`)은 원형을 유지한다(DA-19).

## 전환 매핑

| 영역 | 현행 (`LibreOmi`) | 목표 (`Weft`) | 담당 |
|------|-------------------|---------------|------|
| 코어 크레이트 | `libreomi-core` (`libreomi_core`) | `weft-core` (`weft_core`) | DT-03 |
| FFI 크레이트·산출물 | `libreomi-ffi` (`liblibreomi.{so,a,dylib}`) | `weft-ffi` (`libweft.{so,a,dylib}`) | DT-03 |
| 서버 크레이트·실행 파일 | `libreomi-server` | `weft-server` | DT-03 |
| macOS 크레이트·번들 | (신규) | `weft-macos` (`Weft.app`, `WeftWidget.appex`) | DT-20, DT-62 |
| 앱 표시명 | `LibreOmi` | `Weft` (`Weft 서버`) | DT-03, DT-04, DT-20 |
| 앱/번들 ID | `org.libreomi.app` (dev `.next`) | `org.weft.app` (dev `.next`) | DT-04, DT-20 |
| SQLite DB 파일 | `libreomi.db` | `weft.db` | DT-03 |
| 서버 데이터 폴더 | `.../libreomi-server` | `.../weft-server` | DT-03 |
| macOS 앱 데이터 폴더 | (신규) | `~/Library/Application Support/Weft` | DT-20 |
| 프로토콜 헤더 | `X-LibreOmi-Protocol: 1`, `X-LibreOmi-Admin: 1`, `X-LibreOmi-Local-Only: 1` | `X-Weft-Protocol: 1`, `X-Weft-Admin: 1`, `X-Weft-Local-Only: 1` | DT-03, DT-12 |
| User-Agent / 서버 식별명 | `LibreOmi` / `"libreomi-server"` | `Weft` / `"weft-server"` | DT-03 |
| Obsidian 날짜 노트 마커·태그 | `%% libreomi:begin/end %%`, `libreomi/daily` | `%% weft:begin/end %%`, `weft/daily` | DT-03 |
| 백업 JSON 파일명 | `libreomi-export-YYYYMMDD-HHMM.json` | `weft-export-YYYYMMDD-HHMM.json` | DT-03 |
| 환경변수 | `LIBREOMI_KEYSTORE_*`, `LIBREOMI_BUILD`, `LIBREOMI_IOS_SDK` | `WEFT_KEYSTORE_*`, `WEFT_BUILD*`, `WEFT_IOS_SDK` | DT-03, DT-04 |
| 로그 타깃 | `libreomi` | `weft` | DT-03 |

## 동작 계약 (하위 호환·무손실 이행)

1. **SQLite DB 이행 (`weft-core::store`).**
   - 대상 디렉터리에서 `weft.db`가 이미 존재하면 그대로 `weft.db`를 연다(기존 `libreomi.db`가 함께 남아 있어도 덮어쓰지 않는다).
   - `weft.db`가 없고 `libreomi.db`만 있으면 `libreomi.db`(및 함께 있는 `-wal`, `-shm` 사이드카 파일)를 `weft.db`(`weft.db-wal`, `weft.db-shm`)로 원자적 이름 변경 후 연다.
   - 이름 변경 도중 실패(예: 대상 권한 문제)하면 원본 `libreomi.db`를 건드리지 않고 오류를 반환하거나 원본 경로를 손실 없이 보존한다.
2. **서버 데이터 폴더 감지 (`weft-server::config`).**
   - 새 기본 경로(`~/Library/Application Support/weft-server`, `$XDG_DATA_HOME/weft-server`)가 이미 있으면 그곳을 쓴다.
   - 새 경로가 없고 구 `libreomi-server` 폴더가 있으면 기존 폴더를 그대로 사용해 설정·토큰·대기열·모델이 사라지지 않게 한다.
   - 사용자가 `--data-dir`를 명시하면 명시 경로를 항상 따른다.
3. **프로토콜 헤더·서버 식별명 듀얼 호환.**
   - 서버는 `X-Weft-Protocol`을 우선 확인하고 없으면 구 `X-LibreOmi-Protocol`을 수락한다(`426` 판정 기준 동일).
   - 웹 관리 API는 `X-Weft-Admin` 또는 구 `X-LibreOmi-Admin`이 있으면 수락한다.
   - 로컬 전용 요청 헤더(`DT-10`/`DT-12`)는 `X-Weft-Local-Only: 1` 또는 구 `X-LibreOmi-Local-Only: 1` 중 하나라도 있으면 강제한다(Fail-Closed).
   - 클라이언트는 `GET /v1/info`의 `name`이 `"weft-server"` 또는 `"libreomi-server"`이면 유효한 자체 서버로 인정한다.
   - 클라이언트는 새 헤더(`X-Weft-*`, `User-Agent: Weft`)를 보낸다. 단, 전환 기간 구 버전 서버 호환이 필요한 테스트는 서버가 두 헤더 세트를 모두 받는 것을 검증한다.
4. **Obsidian 날짜 노트 마커 듀얼 인식 (`weft-core::vault`).**
   - 새로 쓰는 날짜 노트 구간은 `%% weft:begin %%` / `%% weft:end %%`와 태그 `weft/daily`를 사용한다.
   - 기존 날짜 노트 파일에 `%% weft:begin %%`..`%% weft:end %%`가 없으면 구 `%% libreomi:begin %%`..`%% libreomi:end %%` 구간을 찾아 사용자 글을 보존한 채 해당 앱 구간만 새 마커로 교체·갱신한다.
   - 두 마커 중 하나라도 쌍이 깨져 있으면 사용자 글을 덮어쓰지 않는다(기존 안전 규칙 유지).
5. **백업 JSON v1 호환.**
   - `format_version: 1` 내부 스키마는 바꾸지 않는다.
   - 새 내보내기 파일명은 `weft-export-YYYYMMDD-HHMM.json`을 사용한다.
   - 가져오기는 `weft-export-*.json`, 구 `libreomi-export-*.json`, `flutter_export`를 구분 없이 읽는다.
6. **환경변수 폴백.**
   - `WEFT_*`가 비어 있지 않으면 우선 사용하고, 비어 있으면 구 `LIBREOMI_*`를 폴백으로 읽는다(`build.sh`, `scripts/release.sh`, 코어/서버 보조 환경변수).
7. **Android `applicationId` 변경 안내.**
   - `org.libreomi.app` → `org.weft.app` 변경은 Android에서 별도 앱으로 설치된다. 기존 설치 데이터를 옮기려면 JSON v1 백업을 내보낸 뒤 새 앱에서 가져오는 절차를 `docs/08-dev-workflow.md` §7.4와 `README.md`에 안내한다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| `weft.db` 없을 때 `libreomi.db`(+WAL/SHM)가 데이터 손실 없이 이행되고 `weft.db`가 있으면 그대로 유지 | `crates/core/src/store.rs` 단위 테스트 |
| 구 `libreomi-server` 폴더가 있으면 자동 감지해 그대로 사용 | `crates/server/src/config.rs` 단위 테스트 |
| `X-Weft-*`와 구 `X-LibreOmi-*` 헤더 모두 수락하고 `weft-server`/`libreomi-server` 모두 유효 서버로 인정 | `crates/server/tests/protocol.rs`, `crates/core/src/backend/server.rs` 테스트 |
| 구 `%% libreomi:begin/end %%` 날짜 노트의 사용자 글을 보존하며 `%% weft:begin/end %%`로 갱신 | `crates/core/src/vault.rs` 단위 테스트 |
| `flutter_export_survives_a_round_trip` 및 `weft-export-*` 파일명 규칙 통과 | `crates/core/src/backup.rs` 단위 테스트 |
| `WEFT_*` 우선 및 `LIBREOMI_*` 폴백, Android·iOS `org.weft.app` 및 Weft 아이콘 적용 | `scripts/build_test.sh`, `./build.sh test`, `./build.sh build --platform android`, `./build.sh build --platform ios` |

## 미결 사항

- 없음.
