# 10 — 설계와 검증 원칙

모듈 경계와 인터페이스는 [`03-architecture.md`](03-architecture.md)에, 기술 선택의 비교와 근거는
[`02-tech-stack-decision.md`](02-tech-stack-decision.md)에 있다. 이 문서는 새 코드를 설계하고
검증 방법을 고를 때 쓰는 공통 기준이다.

## 1. 대상과 주요 부하

대상은 Android 폰(arm64 중심)이고 iOS는 빌드만 유지한다. 현재 구현에는 서버와 데스크톱 클라이언트가
없다. 자체 서버와 Rust 코어는 [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md)에서 추가한다.

| 부하 | 성격 | 처리 위치 |
|------|------|-----------|
| BLE 오디오 수신 (83바이트 알림 패킷이 계속 도착) | I/O, 끊기면 유실 | 메인 isolate의 비동기 스트림 |
| 온디바이스 전사 (sherpa-onnx, VAD) | CPU, FFI 블로킹 | 전용 워커 isolate (`transcription/isolate_channel.dart`) |
| 모델 압축 해제, 백업 JSON 변환 | CPU, 일회성 | `Isolate.run`, `compute` |
| Deepgram, LLM 호출 | 네트워크 대기 | 비동기, 요약은 `FinalizationQueue`에서 재시도 |
| 대화·메모리·태스크 저장과 조회 | 로컬 I/O | `sqflite` |

## 2. 기술 선택

| 선택 | 근거 | 확인 방법 |
|------|------|-----------|
| Rust 코어 + Kotlin·Swift 앱으로 재작성 (2026-12-24 소유자 결정, 진행 중) | 코어를 앱, 자체 서버, 데스크톱이 공유한다. 성능 때문이 아니다. 전환이 끝날 때까지 Flutter/Dart 구현을 유지하고 아래 두 행은 그 구현에 적용된다 | [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md) §7 |
| 동시성은 isolate 메시지 전달 | 메모리를 공유하지 않아 잠금이 필요 없다 | `test/transcription/isolate_channel_test.dart`, `sherpa_worker_test.dart`, `offline_worker_test.dart` |
| 백그라운드는 포그라운드 서비스로 메인 isolate 유지 | BLE 콜백과 상태를 한 isolate에 둔다 ([`03-architecture-flutter.md`](03-architecture-flutter.md) §5) | `test/platform/`, 화면을 끈 실기기 확인 |

§3과 §4의 원칙(상태 소유자, 중복 요청, 진행 표시, 로그, 검증 계층)은 새 구조에도 적용한다. Dart에 묶인
수단은 다음으로 바뀐다. 자세한 규칙은 [`03-architecture.md`](03-architecture.md) §3에 있다.

| Flutter 구현 | 새 구조 |
|--------------|---------|
| 메인 isolate의 비동기 스트림 | 엔진 스레드 하나가 명령을 도착 순서대로 처리 |
| 워커 isolate, `compute` | 역할이 정해진 스레드와 채널. 비동기 런타임은 서버에만 둔다 |
| `sqflite` | `rusqlite`. 쿼리와 마이그레이션은 `crates/core/src/store.rs`에만 있다 |
| `core/log.dart` | `log` 크레이트의 `key=value` 한 줄 |
| `flutter test`의 unit·widget | `cargo test`, Android 앱의 단위 테스트와 에뮬레이터 확인 |

## 3. 실행 구조

- **역할**: 업무 규칙과 상태 전이는 `session/`, `controllers/`, `services/`가 맡고 화면은 입력
  전달과 결과 표시만 한다. `session/` 아래 계층은 Flutter 위젯을 import하지 않는다.
- **메인 isolate**: 한 프레임을 넘길 수 있는 CPU 연산과 블로킹 FFI 호출은 워커로 보낸다.
- **상태 소유자**: 상태마다 바꾸는 객체를 하나로 정한다. 세션 상태는 `RecordingSession`, 재시도
  대기열은 `FinalizationQueue`가 소유한다. `await` 뒤에는 세션이 바뀌었거나 화면이 사라졌을 수
  있으므로 상태를 다시 확인한다.
- **중복 요청**: 종류, 대상, 입력이 같은 요청은 진행 중인 작업에 합치거나 멱등하게 처리한다.
  대화 하나에 활성 요약 대기 행이 하나만 있는 것이 예다. 새 질문처럼 의도한 반복은 막지 않는다.
- **진행 표시**: 중복을 막더라도 대기와 진행 상태는 바로 보여 주고, 완료·실패·취소와 다음 행동을
  알린다. 표시 방식은 [`11-ui-guide.md`](11-ui-guide.md)를 따른다.
- **로그**: `core/log.dart`를 쓴다. 오래 걸리거나 재시도하는 작업을 새로 만들거나 고칠 때는 작업
  ID, 종류, 대기·실행 시간, 결과, 오류, 중복 처리 여부를 `key=value`로 남긴다. 전사 내용, API 키,
  기기 식별자는 남기지 않는다.
- **백그라운드**: 캡처 중에만 포그라운드 서비스를 유지하고 유휴 상태에서는 내린다. 급하지 않은
  작업은 미루고, 복귀하거나 재연결할 때 스트림 구독과 작업이 중복되지 않는지 확인한다.
- **SQLite**: 목록 쿼리나 대기열 조회를 바꾸면 실제 규모의 데이터로 `EXPLAIN QUERY PLAN`과 시간을
  재고, 필요할 때만 인덱스를 추가한다. 스키마 변경은 `lib/data/db.dart`의 버전과 단계별
  마이그레이션, `test/data/db_test.dart`를 함께 고친다. SQLite에는 구체화 뷰가 없고 서버도 없으므로
  구체화 뷰와 서버 캐시는 쓰지 않는다.

## 4. 검증 계층

결함을 잡을 수 있는 가장 저렴한 계층에서 확인한다.

| 계층 | 맡는 것 | 실행 |
|------|---------|------|
| unit | 파서, 상태 머신, 저장소, 재시도, 워커의 데이터·오류·취소 전달 | `./build.sh test --type unit` |
| widget | 화면 구성, 입력, 상태 표시, 한국어 렌더링 | `./build.sh test --type widget` |
| native | 실제 모델로 하는 전사 | `./build.sh test --type native` (모델 필요) |
| network | 모델 다운로드 주소와 파일 | `./build.sh test --type network` |
| build | 컴파일, 플러그인 결합 | `./build.sh build` |
| 실기기 | BLE, 권한, OS 대화상자, 백그라운드, 네이티브 라이브러리 로드, 서명 빌드 | [`09-device-verification.md`](09-device-verification.md) |

- 화면 테스트는 `test/pages/controller_harness.dart`의 페이크를 공통 상태로 쓰고, 오디오 흐름은
  `test/fixtures/`를 재생한다. 같은 시나리오를 화면마다 따로 만들지 않는다.
- 배치나 테마 회귀를 자동으로 잡아야 하면 기기 스크린샷보다 `flutter test`의 golden 비교를 먼저 쓴다.
- 기기 E2E를 추가하면 더 저렴한 계층으로 안 되는 이유를 남기고, 정기 실행과 출시 전에 돌린다.
  기기 하나는 한 작업만 쓴다.
- 테스트는 변경 경로로 나누지 않고 항상 전체를 돌린다. 2026-12-24 Apple Silicon Mac 실측에서 전체
  864건의 실행이 11초였다. 테스트가 3분을 넘으면 느린 계층부터 원인을 찾고, 그래도 넘으면
  변경 경로 선택을 도입하되 생략한 계층과 이유를 출력한다.

## 5. 알려진 공백

- golden 테스트와 기기 E2E가 없다. 배치 회귀는 사람이 비교해야 한다.
- CI가 없어 검증은 각자 로컬 실행에 달려 있다. native와 network 테스트는 조건을 갖춰 따로 실행한다.
- 구조화 로그는 아직 일부 작업에도 적용되지 않았다. 해당 작업을 고칠 때 적용한다.
- 저장 데이터가 많을 때의 쿼리 시간을 잰 기록이 없고, 테이블에 별도 인덱스가 없다.
