# 11 — UI 가이드

현재 화면에서 반복되는 패턴을 정리한 기준이다. 화면을 바꾸기 전에 이 문서와 가장 비슷한 화면을
먼저 확인한다. 새 기준이나 예외가 필요하면 이유와 적용 범위를 여기에 함께 적는다.

§1–§3은 Flutter 앱과 새 Android 앱(`apps/android`)에 함께 적용한다. 위젯과 파일 이름은 Flutter 기준으로
적었고, 새 앱에서 대신 쓰는 것과 화면 목록은 §5에 있다.

## 1. 공통 기준

- **테마**: 다크 테마만 쓴다. 색, 모서리, 버튼 모양은 `lib/main.dart`의 `darkTheme`에서 가져온다.
  화면에 같은 값을 다시 적지 않는다.
- **이동**: 최상위 화면은 하단 탭 다섯 개(실시간, 기록, 메모리, 태스크, 설정)다. 하위 화면은 앱바가
  있는 새 화면으로 연다.
- **문구**: `lib/l10n/*.arb`만 쓴다. `취소`, `닫기`, `추가`처럼 여러 화면에 쓰는 문구는 `common_*`
  키를 재사용하고, 같은 동작은 같은 단어로 부른다.
- **버튼**: 화면의 주 동작은 `ElevatedButton`, 보조 동작은 `OutlinedButton`, 대화상자 동작은
  `TextButton`을 쓴다. 아이콘만 있는 버튼에는 `tooltip`을 넣는다.
- **묶음**: 관련 항목은 `Card`로 묶고 켜고 끄는 설정은 `SwitchListTile`을 쓴다.

## 2. 상태 표시

| 상태 | 방식 |
|------|------|
| 비어 있음 | 가운데에 아이콘, 제목, 다음 행동 안내 (`tasks_page.dart`의 `_buildEmptyState`) |
| 진행 중 | 진행률을 알면 `LinearProgressIndicator`, 모르면 `CircularProgressIndicator`. 같은 동작의 버튼은 비활성화 |
| 일시적인 결과 | `SnackBar`. 이어서 할 일이 있으면 `SnackBarAction` |
| 계속 남는 오류 | 해당 카드 안에 이유와 `다시 시도` |
| 되돌릴 수 없는 삭제 | `AlertDialog`로 확인. 왼쪽 `취소`, 오른쪽 빨간색 삭제 동작 |

색만으로 상태를 구분하지 말고 문구나 아이콘을 함께 쓴다.

## 3. 바꾼 화면 확인

1. 비슷한 기존 화면과 나란히 놓고 배치, 용어, 상태 표시를 비교한다.
2. 비어 있음, 진행 중, 성공, 실패 상태의 주요 흐름을 직접 조작한다.
3. 영어와 한국어, 큰 글꼴, 작은 화면에서 잘림을 확인한다.
4. 주 입력은 터치다. 입력란이 키보드에 가리지 않는지, 뒤로 가기가 대화상자와 화면을 차례로 닫는지
   본다. 외장 키보드와 마우스는 Flutter 기본 동작을 유지한다. 제스처를 직접 처리하는 위젯을
   추가했다면 Tab 이동, 포커스 표시, 클릭도 확인한다.
5. 화면 테스트를 `test/pages/`에 추가하거나 고친다.

## 4. 기준과 다른 Flutter 화면

다음에 해당 화면을 고칠 때 맞춘다. 새 Android 앱은 모두 기준대로 만들었다.

- `models_page.dart`의 삭제 확인 버튼은 빨간색이 아니다.
- 목록을 밀어서 지우는 동작(`conversations`, `memories`, `tasks`)은 확인이나 실행 취소가 없다.
- `SnackBar`의 성공·실패 배경색은 `sdcard_sync_page.dart`에서만 쓴다.
- 여러 화면이 테마 색을 상수로 다시 적고 있다.

## 5. 새 Android 앱

코드는 `apps/android/app/src/main/kotlin/org/libreomi/app/ui/`에 있다. 화면은 `Services`(데이터, 기기, 녹음,
모델, 노트 폴더)만 쓰고 코어나 BLE를 직접 부르지 않는다.

### 공통 부품

| 기준 | 새 앱 |
|------|------|
| 테마 | `Theme.kt`. 화면에 색을 다시 적지 않는다 |
| 문구 | `res/values/strings.xml`과 `res/values-ko/strings.xml`에 함께. 여러 화면에 쓰는 것은 `common_*` |
| 실패 문구 | `Texts.kt`의 `problem()`과 `text()`. 새 실패 종류는 여기에 문구를 붙인다 |
| 주 동작, 보조 동작, 대화상자 동작 | `MainButton`, `SideButton`, `TextAction`. 아이콘만 있으면 `IconAction`(설명이 TalkBack과 툴팁에 쓰인다) |
| 묶음, 켜고 끄기, 고르기 | `Section`, `SwitchLine`, `ChoiceLine` |
| 비어 있음, 계속 남는 문제 | `Placeholder`, `NoticeCard` |
| 삭제 확인 | `ConfirmDialog`. 밀어서 지울 때도 묻는다(`SwipeToDelete`) |
| 읽기와 실패 | `rememberLoad`와 `LoadContent`. 자료가 바뀌면 저절로 다시 읽으므로 당겨서 새로고침은 없다 |
| 사용자가 시킨 일 | `ui.act.run`. 화면을 떠나도 끝까지 하고 실패를 스낵바로 알린다 |

- 화면 아래에 붙는 주 동작은 `Screen`의 `bottom`에 넣는다. 그래야 스낵바가 가리지 않는다.
- 글 설정과 키는 저장 버튼을 눌러야 반영한다. 키와 토큰은 저장한 뒤 다시 보여 주지 않고, 입력 중인 값도
  화면 상태 저장(`rememberSaveable`)에 넣지 않는다.
- 하단 탭 이름은 글자 크기를 1.3배까지만 키운다. 다섯 개가 한 줄에 들어가야 하기 때문이다.

### 화면

| 여는 곳 | 화면 |
|------|------|
| 첫 실행 | 개인정보와 권한. 설정과 실시간 탭에서 다시 열 수 있다 |
| 하단 탭 | 실시간, 기록, 메모리, 태스크, 설정 |
| 기록 | 대화 상세(제목·요약 수정, 다시 요약, 삭제, 조각을 메모리로 추가) |
| 실시간과 기록의 앱바 | 질문하기 |
| 실시간, 설정 | 기기 설정 → SD 카드 동기화, 오디오 시험 |
| 설정 | 처리 구성, 온디바이스 모델, 처리 대기열, Markdown 노트, 백업, 통계와 단가, 배터리 안내 |

### 확인

`src/debug`의 `DemoActivity`는 기기, 녹음, 모델을 대역으로 바꾼 앱이다. 데이터와 설정은 진짜 코어를 쓰며
release에는 들어가지 않는다. `seed`는 **앱의 기록을 모두 지우고** 지어낸 자료를 넣으므로 에뮬레이터에서만 쓴다.

```bash
adb shell am start -n org.libreomi.app.next/org.libreomi.app.demo.DemoActivity --ez seed true
adb shell am start -n org.libreomi.app.next/org.libreomi.app.demo.DemoActivity --ez fail true   # 대역이 실패한다
adb shell settings put system font_scale 2.0                                                    # 끝나면 1.0
```

화면 로직은 `src/test`의 `ScreenLogicTest`, 주요 흐름은 `src/androidTest`의 `ScreensTest`에 더한다.
`ScreensTest`도 앱의 기록을 바꾸고 끝나면 앱을 지우므로 `ANDROID_SERIAL`로 에뮬레이터를 정해 돌린다.

```bash
ANDROID_HOME="$HOME/Library/Android/sdk" ANDROID_SERIAL=emulator-5554 mise exec -- \
  apps/android/gradlew -p apps/android connectedDebugAndroidTest \
  -Pandroid.testInstrumentationRunnerArguments.class=org.libreomi.app.ui.ScreensTest
```
