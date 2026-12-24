# 스펙: 업스트림 신기능 후보

[`../15-feature-expansion-plan.md`](../15-feature-expansion-plan.md) FX-01의 산출물이다. 소유자가 §3의
"결정" 열을 채우면(FQ-8), 고른 항목만 FX-51부터 작업이 된다. 결정 전에는 어떤 항목도 구현하지 않는다.

- 확인 날짜: 2026-12-24 (일부 자료는 자정을 넘겨 읽었다). 주소는 모두 이때 확인했다.
- 비교 기준: [`../01-upstream-analysis.md`](../01-upstream-analysis.md)의 분석 시점(2026-02-17) 이후.
- 프로토콜 상수는 [`../05-omi-ble-protocol.md`](../05-omi-ble-protocol.md)에만 적는다. 여기에는 차이가
  있다는 사실과 출처만 적는다.

## 1. 조사 범위

| 자료 | 읽은 것 | 읽지 못한 것 |
|------|---------|--------------|
| [BasedHardware/omi](https://github.com/BasedHardware/omi) (`main`의 2026-12-24 상태) | 릴리스 목록과 CV1 펌웨어 3.0.20–3.0.26의 노트, [모바일 변경 기록](https://github.com/BasedHardware/omi/tree/main/app/changelog)(1.0.553부터 미출시분까지)과 앱 릴리스 1.0.538의 노트, [개발자 변경 기록](https://github.com/BasedHardware/omi/blob/main/docs/doc/reference/changelog.mdx), #20450, #23683, #23853, #26199, #26698, #27272, #27665, #27893, #27953, #27967의 본문, 펌웨어 3.0.21·3.0.26의 저장·전송 소스 | 2월 이후 커밋이 5만 건을 넘어 전수 조사는 하지 않았다. 2–8월의 앱 변경은 기능별로 정리된 기록이 1.0.538 노트뿐이라 빠진 것이 있을 수 있다. 후보에 적은 나머지 PR은 제목과 변경 기록의 설명만 읽었다. 데스크톱 앱과 서버 내부는 대상에서 뺐다 |
| 공식 문서 | 저장소의 `docs/doc` 가운데 동작 설명, MCP 도구, 펌웨어 갱신 | 도움말 사이트와 제품 사이트는 읽지 않았다 |
| 공식 MCP | [도구 목록](https://github.com/BasedHardware/omi/blob/main/docs/doc/developer/mcp/tools.mdx) | 실제 호출은 하지 않았다 |
| [kbdevs/omibutfree](https://github.com/kbdevs/omibutfree) | `98b912f` 이후 `main`의 커밋은 **0건**이다. 열린 PR 3건(#1–#3)을 읽었다 | 다른 사람의 포크는 커밋 제목만 훑었다 |
| Discord의 공지 채널 | 화면에 올라와 있던 2026-10-08부터 12-19까지의 글. 기능 소식은 공개된 [변경 목록](https://omi-rating-survey.vercel.app/updates) 안내뿐이고 나머지는 모임 공지였다 | 그 이전 공지. 앱을 조작하지 않고 위로 넘기는 데 세 번 실패해 그만뒀다. 다른 채널은 열지 않았다 |

기능의 동작은 업스트림의 설명을 옮긴 것이고 공식 앱에서 직접 써 보지 않았다.

## 2. 호환성 이슈 (기능 후보와 별개)

소유자의 기기는 펌웨어 3.0.21에서 확인됐다. C-1, C-2, C-5, C-6은 새 펌웨어로 올린 뒤에만 생긴다. 코드는
`crates/core/src/ring.rs`와 `apps/android`를 읽어 확인했고 실기기로 재현하지 않았다. C-1은 저장소 밖의 사본에서
임시 테스트로 재현했다. 시계가 맞지 않은 레코드 하나와 정상 레코드 둘을 함께 보내면 녹음은 하나도 나오지 않고,
셋 다 지우라는 명령이 나간다.

| ID | 달라진 것 | 이 앱에 미치는 영향 | 권하는 처리 |
|----|-----------|---------------------|-------------|
| C-1 | 3.0.26은 기기의 시계가 맞지 않은 동안에도 녹음을 저장하고, 그 레코드의 시각을 현지 시각이 아닌 다른 표기로 적는다. 3.0.21은 그런 소리를 저장하지 않는다 ([`sd_card.c`](https://github.com/BasedHardware/omi/blob/Omi_CV1_v3.0.26/omi/firmware/omi/src/sd_card.c), [`custody.h`](https://github.com/BasedHardware/omi/blob/Omi_CV1_v3.0.26/omi/firmware/omi/src/lib/core/custody.h)) | **녹음을 잃는다.** `ring.rs`는 이 시각을 경계가 어긋난 것으로 보고 그 요청의 나머지를 버린 뒤, 완료 때 거기까지 지우라고 기기에 알린다. 같은 요청에 든 정상 녹음도 함께 사라질 수 있다 | 펌웨어를 올리기 전에 고친다. 표기를 해석하고, 받지 못한 레코드는 지우라고 하지 않는다. `ring.rs`의 단위 테스트로 검증할 수 있다. 크기 S |
| C-2 | 3.0.23부터는 연결돼 있어도 앱이 오디오를 구독하지 않으면 기기가 저장한다. 3.0.21은 버린다 ([`transport.c`](https://github.com/BasedHardware/omi/blob/Omi_CV1_v3.0.26/omi/firmware/omi/src/lib/core/transport.c)) | FX-12의 일시 중지 동안 연결만 유지하면 그 소리가 밀린 녹음으로 쌓였다가 나중에 옮겨진다. 연결 직후 구독하기 전의 짧은 소리도 쌓이므로 밀린 녹음이 0이 아닌 때가 잦아진다 | FX-12의 설계와 문구, FX-11의 표시 기준에 반영한다. 근본 해결은 UF-04다 |
| C-3 | 출고 때의 부트로더를 쓰는 CV1은 3.0.20·3.0.21에서 무선 갱신을 받지 못한다고 한다 ([#26199](https://github.com/BasedHardware/omi/pull/26199), [#27953](https://github.com/BasedHardware/omi/pull/27953)) | 소유자의 기기가 새 펌웨어를 받을 수 있는지 **모른다.** 새 펌웨어가 필요한 후보는 모두 여기에 걸린다 | 갱신을 시도하기 전에 밀린 녹음을 모두 옮기고 C-1을 고친다 |
| C-4 | 3.0.20·3.0.21은 옮기는 중에 연결이 자주 끊기면 같은 구간을 다시 보낼 수 있고, 배터리가 약한 기기는 전송 때문에 꺼지기를 되풀이할 수 있다고 한다. 공식 앱은 읽는 크기를 조절하고, 중복을 걸러 내고, 쉬었다 다시 한다 ([#27953](https://github.com/BasedHardware/omi/pull/27953)) | 이 앱은 요청을 나눠 읽고 같은 실행 안에서는 이어받는다. 앱이 다시 시작된 뒤의 중복 제거와 되풀이 끊김의 쉬는 시간은 없다 | 실기기에서 중복이나 되풀이가 보이면 고친다 |
| C-5 | 3.0.23부터 부팅에 거듭 실패한 기기는 오디오 서비스가 없는 복구 상태로 뜬다 ([GATT 지도](https://github.com/BasedHardware/omi/blob/main/omi/firmware/docs/gatt-map.md)) | 앱은 Omi가 아닌 기기라고 알린다. 녹음은 되지 않고 이유가 틀리게 보인다 | 드문 일이다. 펌웨어를 올린 뒤에 문구만 고친다 |
| C-6 | 3.0.23부터 기기 음소거가 재부팅 뒤에도 남는다 ([3.0.24 노트](https://github.com/BasedHardware/omi/releases/tag/Omi_CV1_v3.0.24)) | 공식 앱에서 음소거한 채 이 앱에 연결하면 소리가 오지 않고 저장도 되지 않는데, 이유를 보일 방법이 없다 | UF-04와 함께 음소거 상태를 읽는다 |

영향이 없는 것으로 확인한 변경: 두 번 누르기 알림과 저장소 위치 응답은 뒤에 값이 붙어 길어졌지만, 이 앱의
파서는 앞부분만 읽는다. 저장소 용량 값의 형식은 3.0.21과 3.0.26이 같다.

[`../05-omi-ble-protocol.md`](../05-omi-ble-protocol.md)의 "연결이 끊겼고 시계가 맞을 때만 저장한다"는 설명은
3.0.21까지만 맞다. C-1을 고치는 작업에서 함께 고친다.

## 3. 후보

### 3.1 판정 기준

[`../15-feature-expansion-plan.md`](../15-feature-expansion-plan.md) §5.6의 여섯 가지다. `○` 충족, `△`
조건부, `×` 불충족, `?` 확인하지 못함.

1. 계정과 공식 클라우드 없이 동작한다.
2. 로컬 우선과 "사용자가 설정한 곳으로만"을 지킨다.
3. 보유 기기와 펌웨어(3.0.21)에서 쓸 수 있다.
4. 소유자의 쓰임(하루 종일 녹음, Obsidian에서 질의)에 값이 있다.
5. 라이선스가 맞는다. 업스트림은 둘 다 MIT다. 모든 후보는 동작만 참고해 새로 구현한다.
6. 확장 계획의 다른 작업과 겹치지 않는다.

크기: S는 한 곳의 작은 변경, M은 코어와 앱에 걸친 변경, L은 새 하위 시스템이다.

### 3.2 후보표

| ID | 하는 일 | 출처 | 1 | 2 | 3 | 4 | 5 | 6 | 영향받는 코드 | 크기 | 권고 | 결정 |
|----|---------|------|---|---|---|---|---|---|---------------|------|------|------|
| UF-01 | 맞장구, 토막말, 잡음뿐인 짧은 대화를 가려내 하루에 한 줄로 접는다 | [#23853](https://github.com/BasedHardware/omi/pull/23853) | ○ | ○ | ○ | ○ | ○ | △ | `insights.rs`, `store.rs`, `vault.rs`, `HistoryScreen.kt` | M | **이식** | 미정 |
| UF-02 | 사람 이름과 전문 용어를 적어 두면 전사와 요약에 쓴다 | [#28576](https://github.com/BasedHardware/omi/pull/28576), [#28090](https://github.com/BasedHardware/omi/pull/28090) | ○ | ○ | ○ | ○ | ○ | ○ | `settings.rs`, `insights.rs`, `backend/deepgram.rs`, 설정 화면 | M | **이식** | 미정 |
| UF-03 | 하루 넘게 기기에서 소리도 밀린 녹음도 오지 않으면 알린다 | [1.0.603 변경 기록](https://github.com/BasedHardware/omi/blob/main/app/changelog/releases/1.0.603.json) | ○ | ○ | ○ | ○ | ○ | ○ | `DeviceAlerts.kt`, `Notifications.kt` | S | **이식** | 미정 |
| UF-04 | 일시 중지하면 기기도 음소거해 연결이 끊긴 동안에도 녹음하지 않는다 | [3.0.24 노트](https://github.com/BasedHardware/omi/releases/tag/Omi_CV1_v3.0.24), [GATT 지도](https://github.com/BasedHardware/omi/blob/main/omi/firmware/docs/gatt-map.md) | ○ | ○ | × | ○ | ○ | △ | `protocol.rs`, `BleController.kt`, `Recorder.kt` | S | 보류 | 미정 |
| UF-05 | 하루 전체를 몇 문장으로 요약한다 | [#27272](https://github.com/BasedHardware/omi/pull/27272) | ○ | ○ | ○ | ○ | ○ | △ | `insights.rs`, `engine/jobs.rs`, `vault.rs` | M | 보류 | 미정 |
| UF-06 | 화자에게 이름을 붙이고, 배운 목소리로 다음 대화의 화자를 알아본다 | [omibutfree #2](https://github.com/kbdevs/omibutfree/pull/2)(미병합), [공식 설명](https://github.com/BasedHardware/omi/blob/main/docs/doc/how-omi-works/capture-and-transcription.mdx) | ○ | △ | △ | ○ | ○ | ○ | `model.rs`, `store.rs`, `vault.rs`, `inference/`, 대화 화면 | L | 보류 | 미정 |
| UF-07 | 폰 캘린더의 일정과 시간이 겹치는 대화에 일정 이름을 붙인다 | [#27967](https://github.com/BasedHardware/omi/pull/27967) | ○ | ○ | ○ | ? | ○ | ○ | 매니페스트, `K/platform/`, `model.rs`, `vault.rs` | M | 보류 | 미정 |
| UF-08 | 대화의 소리를 남겨 두고 전사를 따라가며 다시 듣는다 | [1.0.554 변경 기록](https://github.com/BasedHardware/omi/blob/main/app/changelog/releases/1.0.554.json) | ○ | ○ | ○ | △ | ○ | ○ | `recording.rs`, `store.rs`, `ConversationScreen.kt` | L | 보류 | 미정 |
| UF-09 | 실시간으로 듣는 동안에도 기기에 사본을 두고, 폰이 저장한 뒤에 지운다 | [#20450](https://github.com/BasedHardware/omi/pull/20450) | ○ | ○ | × | △ | ○ | ○ | `ring.rs`, `session.rs`, `BleController.kt` | L | 보류 | 미정 |
| UF-10 | 폰이 뜨거우면 온디바이스 전사를 늦춘다 | [#27893](https://github.com/BasedHardware/omi/pull/27893) | ○ | ○ | ○ | ? | ○ | ○ | `SpeechStream.kt`, `LocalInference.kt` | S | 보류 | 미정 |
| UF-11 | 기기가 센 마이크·전송·저장 오류 수를 보인다 | [GATT 지도](https://github.com/BasedHardware/omi/blob/main/omi/firmware/docs/gatt-map.md) | ○ | ○ | × | △ | ○ | △ | `protocol.rs`, `DeviceScreen.kt` | S | 보류 | 미정 |
| UF-12 | 끝맺지 않은 약속을 하루 세 개까지 되묻는다 | [#23683](https://github.com/BasedHardware/omi/pull/23683) | ○ | ○ | ○ | × | ○ | ○ | `insights.rs`, `TasksScreen.kt` | M | 제외 | 미정 |
| UF-13 | 이어지는 대화 여럿을 한 사건으로 묶는다 | [1.0.603 변경 기록](https://github.com/BasedHardware/omi/blob/main/app/changelog/releases/1.0.603.json), [#26698](https://github.com/BasedHardware/omi/pull/26698) | ○ | ○ | ○ | △ | ○ | × | `insights.rs`, `vault.rs` | L | 제외 | 미정 |
| UF-14 | MCP에서 전사 원문을 낱말로 찾고 긴 대화를 개요부터 읽는다 | [#25527](https://github.com/BasedHardware/omi/pull/25527), [#25497](https://github.com/BasedHardware/omi/pull/25497) | ○ | ○ | ○ | ○ | ○ | × | FX-31의 새 모듈 | S | 제외 | 미정 |
| UF-15 | 다른 앱의 전사 파일(SRT, VTT, TXT)을 가져온다 | [#20647](https://github.com/BasedHardware/omi/pull/20647) | ○ | ○ | ○ | × | ○ | ○ | `backup.rs`, `Backup.kt` | M | 제외 | 미정 |
| UF-16 | 앱에서 기기의 펌웨어를 갱신한다 | [갱신 안내](https://github.com/BasedHardware/omi/blob/main/docs/doc/get_started/Flash_device.mdx) | △ | △ | ? | △ | ○ | ○ | 새 전송 모듈, `DeviceScreen.kt` | L | 제외 | 미정 |
| UF-17 | 소리가 멈추면 연결을 스스로 다시 맺는다 | [#27665](https://github.com/BasedHardware/omi/pull/27665) | ○ | ○ | × | △ | ○ | ○ | `BleController.kt`, `Recorder.kt` | S | 제외 | 미정 |
| UF-18 | 배터리, 할 일, 최근 대화를 홈 화면 위젯에 보인다 | [1.0.553 변경 기록](https://github.com/BasedHardware/omi/blob/main/app/changelog/releases/1.0.553.json) | ○ | △ | ○ | △ | ○ | × | FX-13의 위젯 | M | 제외 | 미정 |
| UF-19 | 언어에 맞는 온디바이스 전사 모델을 고른다 | [#26985](https://github.com/BasedHardware/omi/pull/26985) | ○ | ○ | ○ | × | △ | ○ | `ModelCatalog.kt` | S | 제외 | 미정 |

`K`는 `apps/android/app/src/main/kotlin/org/libreomi/app/`이다.

### 3.3 권고의 이유

**이식**

- **UF-01.** 하루 종일 켜 두면 2분 침묵마다 대화가 끊기고, 이 앱은 말이 한 조각만 있어도 대화와 노트를
  만든다. vault에 "음", "네"뿐인 노트가 쌓이면 Obsidian의 검색과 질의가 흐려진다. 업스트림은 짧은 대화만
  LLM에 물어 남길지 정하고, 접은 것을 지우지 않는다. 요약 결과에 판정을 하나 더하면 호출은 늘지 않는다.
  접힌 대화는 SQLite와 기록 화면에 남기고 노트만 쓰지 않는 방식을 권한다. 날짜 노트에서의 자리는 FX-20의
  예시에 함께 넣어 정한다(기준 6의 △).
- **UF-02.** 이름과 제품명이 틀리게 적히면 나중에 그 말로 찾을 수 없다. 지금은 용어를 넘기는 길이 없다.
  목록 하나를 두고 요약 프롬프트에는 늘, 전사에는 지원하는 업체에만 넘긴다. Deepgram Nova-3는 100개까지
  [받는다](https://developers.deepgram.com/docs/keyterm). Gemini, 온디바이스 모델, 자체 서버 모델의 지원과
  한국어에서의 효과는 확인하지 못했다. 온디바이스 전사에서는 전사문은 그대로이고 제목과 요약만 나아질 수
  있다. 용어도 요약과 함께 사용자가 고른 업체로 나가므로 고지 문안에 더한다.
- **UF-03.** 지금은 끊긴 순간에 한 번 알리고 만다. 그 알림을 놓치거나 기기가 방전되면 하루치가 비어도
  모른다. 일시 중지 중에는 알리지 않는다. 조용한 방에서는 소리가 오지 않는 것이 정상이므로 몇 분이 아니라
  하루 단위로 본다. 앱 프로세스가 죽어 있어도 울려야 하므로 예약 방식은 구현할 때 정한다. FX-10의 마지막
  확인 시각을 쓰면 되므로 그 뒤에 하는 것이 싸다.

**보류**

- **UF-04.** FD-2의 일시 중지를 진짜로 만드는 유일한 길이지만 3.0.21에는 이 기능이 없다. 펌웨어를 올리면
  이식을 권한다. 그때는 FX-12의 "연결이 끊긴 동안의 녹음은 막지 않는다"는 전제도 바뀐다.
- **UF-05.** 값은 크지만 날짜 노트의 모양에 달렸다. FX-20의 예시에 하루 요약이 있는 안을 넣어 보고 정한다.
  넣는다면 업스트림이 겪은 문제(긴 날의 앞부분 누락, 시간대, 늦게 온 녹음)를 테스트로 막는다.
- **UF-06.** 누가 한 말인지 알면 내 약속과 남의 약속을 나눌 수 있어 값이 크다. 그러나 앱의 기본인 온디바이스
  전사는 화자를 나누지 않고, 재작성 계획도 화자 분리를 뺐다. 다른 사람의 목소리 특징을 저장하는 문제(기준
  2의 △)도 소유자가 정해야 한다. 한다면 "내 목소리인가"만 가리는 작은 판부터 권한다.
- **UF-07.** 폰의 일정을 읽기만 하므로 계정이 필요 없고, 회의 이름으로 노트를 찾게 된다. 소유자가 폰 캘린더에
  일정을 적는지 모르고, 캘린더 연동은 재작성 계획의 제외 항목이다. 적는다면 이식할 만하다.
- **UF-08.** 틀린 전사를 확인할 수 있지만 질의는 Obsidian에서 하고, 하루치 소리의 보관 용량과 기간을 먼저
  정해야 한다.
- **UF-09.** 앱이 죽거나 무선이 끊긴 순간의 소리를 지킨다. 새 펌웨어가 필요하고 중복 제거까지 해야 한다.
  실기기에서 실제로 잃는 양을 잰 뒤에 정한다.
- **UF-10.** 온디바이스 전사의 발열은 아직 재지 않았다. RW-24의 측정에서 문제가 보이면 한다.
- **UF-11.** 새 펌웨어가 필요하고 평소에는 볼 일이 없다. 소리가 빠지는 원인을 좇을 때 다시 본다.

**제외**

- **UF-12.** 앱을 열어 답해야 하는 기능이다. 태스크와 기한 알림이 이미 있고 소유자는 Obsidian에서 본다.
- **UF-13.** 날짜 노트의 묶음(FX-20)과 겹친다. 업스트림도 이 엔진을 11월 말에 지웠다.
- **UF-14.** 값이 있지만 FX-30의 범위다. 따로 만들지 말고 §4를 FX-30의 입력으로 쓴다.
- **UF-15.** 옮겨 올 다른 앱의 기록이 있다는 요구가 없다.
- **UF-16.** 실패하면 기기를 못 쓰게 될 수 있고, 소유자의 기기가 무선 갱신을 받는지도 모른다(C-3).
- **UF-17.** CV1은 조용하면 소리를 보내지 않는다. 업스트림의 감시는 이것을 고장으로 잘못 알고 5분마다 연결을
  끊었고, 결국 이 기기에서는 껐다. 같은 감시를 넣지 않는다.
- **UF-18.** FX-13과 겹치고, 할 일과 대화 제목은 FA-9가 막는다.
- **UF-19.** [`../13-model-selection.md`](../13-model-selection.md)가 한국어와 영어를 함께 다루는 모델을 이미 골랐다.

후보로 올리지 않은 것: iOS 전용(Siri, 잠금 화면 표시), 데스크톱의 화면 기록, 안경과 다른 회사의 웨어러블, 전화
통화, 메신저 봇, 앱 장터, 요금제, 공유 링크, 앱 안의 채팅과 음성 답변. 계정이나 공식 서버에 기대거나, iOS이거나,
확장 계획 §3에서 뺀 것이다. 공식 CLI의 Obsidian용 내보내기 예제는 이 앱의 vault가 이미 하는 일이다.

## 4. FX-30에 넘기는 참고 사항

공식 MCP의 읽기 도구에서 가져올 만한 것이다. 쓰기, 목표, 사람, 채팅, 화면 기록, X 도구는 FD-7에 어긋나거나 이
앱에 자료가 없다.

- 요약 검색과 전사 원문 검색을 도구로 나눈다. 원문 검색은 낱말 그대로 찾고 조각의 위치를 돌려준다.
- 긴 대화는 개요, 구간, 쪽의 순서로 읽는다. 전사는 줄 형식이 기본이고 조각별 시각은 청할 때만 준다.
- 여러 대화를 한 번에 읽는 도구를 두고, 응답 한도를 넘으면 잘렸다는 표시와 다음 위치를 준다.
- 검색 결과에 무엇이 맞았는지 적고, 카드의 제목과 요약은 앱이 쓴 것이지 발언이 아니라고 알린다.
- 알 수 없는 필터나 날짜는 빈 결과가 아니라 오류로 답한다.

## 5. 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| 모든 후보에 여섯 기준의 판정, 크기, 권고, 이유가 있다 | 표와 §3.3을 대조한다 |
| Discord의 원문, 작성자, 갈무리가 없다(FA-12) | 문서를 읽어 확인한다 |
| 프로토콜 상수가 없다 | 문서를 읽어 확인한다 |
| 상대 링크가 깨지지 않는다 | 링크의 파일이 있는지 확인한다 |

## 6. 미결 사항

- FQ-8: §3.2의 "결정" 열.
- 소유자의 기기가 새 펌웨어를 받을 수 있는지(C-3). UF-04, UF-09, UF-11이 여기에 걸린다.
- 소유자가 폰 캘린더에 일정을 적는지(UF-07).
- C-1을 기능 이식과 따로 언제 고칠지. 펌웨어를 올릴 생각이면 먼저 해야 한다.
