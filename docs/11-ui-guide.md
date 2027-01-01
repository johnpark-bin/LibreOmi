# 11 — UI 가이드

Android 앱(`apps/android`, Kotlin과 Compose)의 화면 기준이다. 화면을 바꾸기 전에 읽고, 새 기준이나
예외가 필요하면 이유와 범위를 여기에 함께 적는다. 서버의
TUI와 웹 관리 화면은 [`14-server-ui-guide.md`](14-server-ui-guide.md)를 따른다.

기준은 Material 3 Expressive다. 유행하는 모양과 읽기 쉬움이 부딪치면 읽기 쉬움과 접근성을 따른다.

### 근거

2026-12-24에 확인했다.

| 확인한 것 | 출처 |
|------|------|
| `material3` 1.5.0 안정판은 2026-11-18에 나왔고, 이 앱이 쓰는 Compose BOM 2026.12.00이 그 버전을 가리킨다 | [릴리스 노트](https://developer.android.com/jetpack/androidx/releases/compose-material3), [BOM](https://developer.android.com/jetpack/compose/bom/bom-mapping) |
| Expressive는 Material 3을 넓힌 것이고 Compose가 지원한다. 색 역할은 짝(`primary`와 `onPrimary`)으로 쓴다 | [Material 3 in Compose](https://developer.android.com/develop/ui/compose/designsystems/material3) |
| `MaterialExpressiveTheme`의 움직임 기본값은 Expressive다 | [Motion theming](https://m3.material.io/blog/m3-expressive-motion-theming) |
| 누르는 영역은 48dp 이상 | [접근성 기본값](https://developer.android.com/develop/ui/compose/accessibility/api-defaults) |
| 너비 600dp부터 medium, 840dp부터 expanded | [Window size class](https://developer.android.com/develop/ui/compose/layouts/adaptive/use-window-size-classes) |

`LoadingIndicator`와 `MaterialShapes`는 1.5.0에서도 실험 API라 쓰지 않는다. 옵트인은 툴팁, 상단 막대의
스크롤, 날짜·시각 고르기처럼 대신할 안정 API가 없는 곳에만 두고, 되도록 `Common.kt`의 공통 부품 안에 가둔다.

## 1. 먼저 지킬 것

1. **실시간 화면이 중심이다.** 녹음 중인지와 무엇이 듣고 있는지(Omi, 휴대폰 마이크)가 전사문을 아무리
   내려도 화면 위에 남는다. 빨간 마이크 표시는 소리를 받고 있을 때만 나온다. 전사가 끊겨도 녹음이
   이어지면 빨간 표시를 남기고 카드만 경고 색으로 바꾼다.
2. 한 화면의 주 동작은 하나다. 나머지는 보조 버튼이나 글 버튼으로 둔다.
3. 색만으로 상태를 나누지 않는다. 문구나 아이콘을 함께 쓴다.
4. 화면에 색, 모서리, 간격, 크기 값을 적지 않는다. `Theme.kt`의 이름을 쓴다.

## 2. 색

- 라이트와 다크를 모두 지원하고 시스템 설정을 따른다. 밝은 곳에서는 어두운 화면의 전사문이 읽기 어렵다.
  앱 안에 따로 고르는 설정은 두지 않는다.
- 배경화면에서 색을 뽑는 동적 색은 쓰지 않는다. 녹음, 정상, 경고, 화자를 색과 함께 구분하는데, 바탕이
  기기마다 바뀌면 대비를 미리 확인할 수 없고 녹음 표시가 묻힐 수 있다.
- 바탕과 글자는 짝을 맞춘다. `primaryContainer` 위에는 `onPrimaryContainer`만 쓴다.
- Material에 없는 상태 색은 `colorScheme.ok`, `warn`, `recording`이다. `recording`은 녹음 표시와 듣기 중지
  버튼에만, `error`는 실패와 삭제에만 쓴다.
- 글자는 4.5:1, 뜻이 있는 도형은 3:1 이상이다. 색을 더하거나 바꾸면 `ThemeTest`에 짝을 넣는다.
- `res/values*/colors.xml`의 `background`는 `surface`와 같게 둔다. 앱을 열 때 색이 번쩍이지 않는다.

## 3. 글자

| 쓰는 곳 | 스타일 |
|------|------|
| 탭 화면의 제목, 대화의 제목 | `headlineSmall` |
| 하위 화면의 제목, 실시간 상태, 빈 화면의 제목 | `titleLarge` |
| 카드의 제목 | `titleMedium` |
| 묶음의 제목 | `titleSmall`(`Heading`) |
| 본문과 전사문 | `bodyLarge`(기본) |
| 설명과 날짜 | `bodyMedium`(`Hint`) |
| 버튼 | `labelLarge` |

- 크기를 `sp`로 직접 적지 않는다. 글자 크기 200%에서 내용이 잘리지 않고 아래로 늘어나야 한다.
- 한 줄을 지켜야 하는 상단 제목과 탭 이름만 `CappedText`로 1.3배까지 키운다.
- 한국어는 낱말 단위로 줄을 바꾼다(`Theme.kt`의 `words`). 글자 스타일을 새로 쓰면 여기에도 넣는다.
- 사용자가 만든 글을 줄이는 곳은 기록 목록의 요약(두 줄)뿐이다. 전체는 상세에서 보인다.

## 4. 모양과 간격

- 간격은 `Space`의 `hair` 2, `xs` 4, `s` 8, `m` 12, `l` 16, `xl` 32dp만 쓴다. 화면 가장자리와 카드 안은 `l`,
  카드 사이는 `m`이다.
- 카드와 묶음의 바깥은 `shapes.large`(24dp), 묶음 안에서 나뉜 줄은 `InnerCorner`(4dp), 버튼은 알약 모양이다.
- 묶음(`Section`)은 바로 아래의 것마다 바탕을 나눈다. 구분선이나 카드 안의 카드를 넣지 않는다.
- 카드에 테두리와 그림자를 넣지 않는다. 바탕색의 차이로 나눈다.

## 5. 움직임

- 부품의 기본 움직임을 쓴다. 직접 만들 때는 `MaterialTheme.motionScheme`의 값을 쓴다.
- 화면 전환은 짧게 겹쳐 사라지게만 한다.
- 되풀이되는 움직임은 진행 표시와 녹음 표시에만 둔다.
- 시스템의 `애니메이션 삭제`를 켜면 Compose가 움직임을 건너뛴다. 멈춘 모습만으로도 뜻이 통해야 한다.
  `Handler`나 `delay`로 움직임을 만들지 않는다.

## 6. 화면 구조

- **이동**: 최상위는 탭 다섯 개(실시간, 기록, 메모리, 태스크, 설정)다. 나머지는 뒤로 가기가 있는 새 화면이다.
- **edge-to-edge**: `Screen`이 시스템 막대와 카메라 구멍을 피한다. 화면에서 인셋을 따로 더하지 않는다. 입력란이
  있는 화면은 `CardScreen`을 쓰거나 `imePadding`을 넣는다.
- **폼팩터·방향·폴더블 연속성 (휴대폰 / Galaxy Fold / 태블릿 · 세로 / 가로)**:
  - 창 너비 3단계(`Compact < 600dp`, `Medium 600–839dp`, `Expanded ≥ 840dp`), 높이 3단계(`Compact < 480dp`, `Medium 480–899dp`, `Expanded ≥ 900dp`), 가로/세로 방향 및 Jetpack WindowManager `FoldingFeature`(힌지 경계·책/테이블탑 자세)로 레이아웃을 적응한다.
  - **내비게이션**: `Compact`는 하단 탭(`ShortNavigationBar`), `Medium`은 축소 옆 레일(`WideNavigationRail`), `Expanded`는 확장 옆 레일을 쓴다.
  - **2패인 및 적응형 2열 (`Medium` 펼친 Fold / `Expanded` 태블릿·가로)**:
    - **`History` 목록–상세 2패인**: 좌측 목록(또는 캘린더)·우측 선택 대화 상세를 나란히 배치한다. 좁은 2패인 좌측 폭(`Medium` 등)에서는 `검색`을 직접 노출하고 나머지 액션(가져오기·다중 선택·채팅)은 `더보기` 메뉴로 접어 `기록` 제목이 `...`로 사라지지 않게 하며, 목록 메타 줄은 낱말 중간 개행을 피한다. 우측 빈 패인은 중복 `대화` 상단 제목을 생략하고, 상세 임베드 패인도 중복 제목을 숨겨 본문 제목과 겹치지 않게 한다. 힌지(`FoldingFeature`)가 세로로 있으면 좌/우 패인을 힌지 양측으로 정렬해 접힘선에 콘텐츠가 걸리지 않게 한다. `Compact`로 접으면 선택 중이던 대화가 상세 화면으로 자연스럽게 이어진다.
    - **`Settings` 마스터–디테일 2패인**: 좌측 4그룹 설정 목록·우측 선택 하위 설정 화면을 나란히 배치한다(macOS `System Settings` 구조와 동등). 낮은 가로 화면(`Height < 480dp`)에서는 상단 바 여백과 그룹 설명 줄을 축소해 핵심 메뉴·설정이 한 화면에 보이게 한다.
    - **`Live` 단일 시선 캔버스(Single Focus Canvas)**: 실시간 녹음은 Galaxy Fold 정사각형 펼침 화면(~673–720dp)에서 억지 2열로 구겨지지 않게 설계한다. **대기(Idle) 상태**에서는 전 폼팩터에서 중앙 집중 단일 캔버스(최대 폭 `680dp`, `Sizes.liveContent`)에 상태·입력 소스(글자 배율 ≥1.3× 또는 좁은 폭에서는 낱말 중간 개행 없이 세로 스택)·유일한 주 시작 버튼(`One Focal Action`)과 준비 카드를 위→아래로 배치한다(Omi 기기 연결 시 `기기 설정` 진입 카드가 스크롤 없이 보이도록 `GapsCard`보다 위에 둔다). **녹음 중(Listening) 상태**에서는 `Compact`·`Medium` 세로(Fold 펼침 포함)에서 상단 컴팩트 고정 제어 바(`CompactListeningBar`: 상태·시작 시각·`전체 복사`·`저장`/`중지`) + 하단 전체 폭 실시간 전사문 스트림을 쓰고, **`useLiveTwoColumn(isListening)`이 참인 `Expanded`(≥840dp 대형 태블릿) 또는 `Height < 480dp`(눕힌 가로, 폭 ≥560dp)**에서만 좌측 고정 제어 레일(`300–320dp`, `Sizes.liveRailCompact` / `Sizes.liveRail`) + 우측 전체 가변 실시간 전사문 캔버스(`1f`) 2열을 쓴다.
    - **`ChoiceLine` 시각 위계**: 현재 선택 값과 1줄 설명을 함께 보여 줄 때는 선택 값(`onSurface`, `labelLarge`/`bodyLarge`)과 설명(`onSurfaceVariant`, `bodyMedium`)을 별도 줄·간격(`Space.hair`)으로 분리해 한 덩어리로 뭉치지 않게 한다.
    - **눕힌 폰(`Height < 480dp`)**: 상단 듣는 중 상태 카드만 고정하고 보조 카드(밀린 녹음 등)는 목록과 함께 스크롤한다. 단일 컬럼 설정·폼 화면의 최대 폭은 640dp(2패인·`Live` 680dp 제외)로 제한해 읽기 길이를 유지한다.
  - **펼침/접힘 연속성(App Continuity)**: `MainActivity`는 `android:resizeableActivity="true"`와 `android:configChanges="orientation|screenSize|screenLayout|smallestScreenSize|keyboard|keyboardHidden|navigation"`을 선언하고 `onConfigurationChanged` + `WindowMetricsCalculator.computeCurrentWindowMetrics` + `ON_RESUME` 강제 재동기화로 Galaxy Fold 펼침↔접힘(잠금 해제·복귀 포함) 시 즉시 1패인/2패인으로 재정리되며 현재 탭·선택 대화·검색어·녹음 세션·입력 상태를 유지한다(`locale`/`layoutDirection`/`uiMode`는 제외). 접힘 시 자동 잠금·백그라운드 전환은 삼성 One UI OS 설정(`디스플레이 → 커버 화면에서 앱 계속 사용`) 제약이므로 `권한 관리` 화면과 플랫폼 문서에서 안내한다.
- **누르는 영역**: 48dp 이상이다. 줄은 전체가 눌린다. 밀기나 길게 누르기로만 할 수 있는 일은 없게 한다.
- **아래에 붙는 주 동작**은 `Screen`의 `bottom`에 넣는다. 그래야 스낵바가 가리지 않는다.

### TalkBack

- 아이콘만 있는 버튼은 `IconAction`을 쓴다. 이름을 TalkBack이 읽고, 길게 누르면 보인다. 옆에 같은 뜻의 글이
  있는 아이콘은 설명을 `null`로 둔다.
- 화면과 묶음의 제목은 `heading()`이다.
- 저절로 바뀌는 상태(녹음, 연결, 답변 대기)는 `liveRegion = Polite`다. 전사문은 조각마다 읽으면 방해가 되므로
  넣지 않는다.

## 7. 아이콘

1. [Lucide](https://lucide.dev/icons)에서 먼저 찾는다. 없으면 Material Symbols, 그것도 없으면 24×24, 선 굵기 2,
   둥근 끝으로 직접 그린다. Lucide가 아닌 것은 파일 첫머리에 출처와 이유를 적는다.
2. 라이브러리를 넣지 않고 쓰는 것만 `res/drawable/ic_<이름>.xml`로 둔다. 다음 명령이 고정한 버전에서 받아 바꾼다.
   왼쪽과 오른쪽의 뜻이 있으면(뒤로, 다음, 보내기) `--mirror`를 붙여 RTL에서 뒤집는다.

   ```bash
   python3 scripts/lucide_icon.py trash
   python3 scripts/lucide_icon.py --mirror arrow-left
   ```

3. 화면에서는 `AppIcon(R.drawable.ic_trash, …)`으로 쓴다. 기본은 24dp이고 다른 크기는 `Sizes`에 있다. 선 굵기는
   `res/values/dimens.xml`의 `icon_stroke` 하나로 정한다. 받은 파일을 손으로 고치지 않는다.
4. 같은 뜻에는 같은 아이콘을 쓴다. 쓰지 않게 된 파일은 지운다.
5. 버전을 올릴 때는 스크립트의 `VERSION`과 `COMMIT`을 바꾸고 모두 다시 받는다. 이름이 바뀌는 일이 있다(1.96.0의
   `rotate-ccw-clock`은 예전 `history`다). `assets/licenses/lucide.txt`도 그 버전의 `LICENSE`로 바꾼다.

상태 표시줄의 알림은 `ic_mic`를 쓴다. 런처 아이콘은 이 규칙을 따르지 않는다.

런처 아이콘은 [`assets/app-icon/`](../assets/app-icon/README.md)의 Weft Liquid Glass 아이콘(딥 인디고 →
트와일라잇 코발트 배경 `#162044` → `#293F7A`, 반투명 프로스트 유리 날실 3기둥 사이로 앰버-코랄 씨실 파형이
교차)을 쓴다. `ic_launcher_foreground.xml`을 고치면 테마 아이콘용 `ic_launcher_monochrome.xml`도 함께
고치고, 그림은 가운데 지름 66dp 원 안에 둔다.

## 8. 부품, 상태, 문구

코드는 `apps/android/app/src/main/kotlin/org/libreomi/app/ui/`에 있다. 화면은 `Services`(데이터, 기기, 녹음,
모델, 노트 폴더)만 쓰고 코어나 BLE를 직접 부르지 않는다.

| 쓰임 | 부품 |
|------|------|
| 화면의 틀 | `Screen`, 카드가 쌓이면 `CardScreen` |
| 주 동작, 보조 동작, 대화상자와 카드 안의 동작 | `MainButton`, `SideButton`, `TextAction` |
| 묶음, 한 줄, 켜고 끄기, 고르기 | `Section`, `Line`, `SwitchLine`, `ChoiceLine` |
| 읽기와 실패 | `rememberLoad`와 `LoadContent`. 자료가 바뀌면 저절로 다시 읽으므로 당겨서 새로고침은 없다 |
| 사용자가 시킨 일 | `ui.act.run`. 화면을 떠나도 끝까지 하고 실패를 스낵바로 알린다 |

| 상태 | 방식 |
|------|------|
| 비어 있음 | `Placeholder`: 아이콘, 제목, 다음 행동 |
| 진행 중 | 진행률을 알면 막대와 숫자, 모르면 원이나 흐르는 막대. 같은 동작의 버튼은 끈다 |
| 일시적인 결과 | 스낵바. 이어서 할 일이 있으면 동작을 붙인다 |
| 계속 남는 문제 | `NoticeCard`: 이유와 다음 행동 |
| 되돌릴 수 없는 삭제 | `ConfirmDialog`: 왼쪽 `취소`, 오른쪽 빨간 동작. 밀어서 지울 때도 묻는다(`SwipeToDelete`) |

- 문구는 `res/values/strings.xml`과 `res/values-ko/strings.xml`에 함께 넣는다. 여러 화면에 쓰는 것은 `common_*`이고,
  같은 동작은 같은 단어로 부른다. 새 실패 종류는 `Texts.kt`의 `problem()`에 문구를 붙인다.
- **교차 플랫폼 TO-BE 정렬(2027-01-01)**:
  - **색상 기준선 — Catppuccin Latte(라이트) / Mocha(다크) · Mauve 보라 강조**:
    - 라이트(**Latte**): `base` `#EFF1F5`, `mantle` `#E6E9EF`, `crust` `#DCE0E8`, `surface0` `#CCD0DA`, `text` `#4C4F69`, `subtext1` `#5C5F77`, 강조(Mauve AA) **`#7227D6`** / `onPrimary` `#FFFFFF`, 컨테이너 `#E8DCF9` / `#5C1CB8`, `ok` `#266B1A`, `warn` `#805000`, `error` `#B80D32`, `recording` **`#D20F39`** / `#FFFFFF`.
    - 다크(**Mocha**): `base` `#1E1E2E`, `mantle` `#181825`, `crust` `#11111B`, `surface0` `#313244`, `surface1` `#45475A`, `text` `#CDD6F4`, `subtext1` `#BAC2DE`, 강조(Mauve) **`#CBA6F7`** / `onPrimary` `#11111B`, 컨테이너 `#3D2C59` / `#EFE2FE`, `ok` `#A6E3A1`, `warn` `#F9E2AF`, `error` `#F38BA8`, `recording` **`#D20F39`** / `#FFFFFF`.
    - Latte의 작은 텍스트·상태색(`primary`/`ok`/`warn`/`error`)은 `Mantle`/`Crust` 위에서도 WCAG AA(4.5:1)를 지키기 위해 공식 Catppuccin 색상의 한 단계 깊은 음영을 쓴다(`ThemeTest` 자동 검증). `recording`은 듣기 중지·녹음 표시에만, `error`는 실패·삭제에만 쓴다.
    - 같은 Catppuccin 토큰을 Android(`Theme.kt`·`colors.xml`), macOS([`18-desktop-ui-guide.md`](18-desktop-ui-guide.md) `theme.rs`), Server([`14-server-ui-guide.md`](14-server-ui-guide.md) `admin.html` `light-dark(...)`, TUI `Color::Magenta` ↔ Mauve)에 공통 적용한다.
  - **설정 정렬 (동일 계층 분리)**: macOS와 같은 4개 그룹(`처리 · AI`, `오디오 · 기기`, `편집 · 자동화`, `데이터 · 앱` + 하단 접힘 `개발자`)과 1줄 평어 설명을 유지한다. `처리 · AI` 아래는 역할을 분리해 같은 계층으로 둔다:
    - **`처리 구성`**: 전체 처리 시나리오(외부 전송 정책, 프리셋, STT/LLM 1순위, 자동 요약, 단계별 Fallback, 전사 언어, 오디오 보관)만 담당한다.
    - **`온디바이스 모델`**, **`클라우드 모델`**(제공자별 API 키 저장 상태/삭제, 제공자별 모델 보존, 전 제공자 `/models` 조회·선택, **`Custom` 선택 시에만** 엔드포인트·추가 HTTP 헤더/`{{session_id}}`·`OpenCode Go` 프리셋 노출, **선택 제공자 직접 연결 테스트(`test_cloud_llm`, `DeviceOnly` 비활성)**), **`자체 서버`**(다중 서버 추가·편집·토큰·활성·우선순위·연결 테스트)를 독립 메뉴/화면으로 분리한다. 임의 커스텀 HTTP 헤더 값은 비밀 토큰을 담을 수 있으므로 저장 후 평문 재노출하지 않는다(공개 `weft-{{session_id}}` 템플릿 외 `설정됨`·교체 입력만 허용).
    - `화자 이름 사전`은 `처리 · AI`에, `로컬 캘린더`(권한·선택·요약 맥락 토글)와 모바일 전용 `Omi 기기`는 `오디오 · 기기`에 둔다.
  - **온디바이스 모델 화면(`ModelsScreen`) — 유형별 그룹핑 & 모델 종속 하위 설정 (`UM-05`)**: 상단에 **`전체 | 전사 | 추론 | 화자 구분`**(영문 411dp 폭 잘림 방지: `All | Speech | Inference | Speakers`) 필터를 두고 유형별로 그룹핑한다: ① **전사 모델(STT)**(`TinyASR`, `SenseVoice Small`, `Cohere Transcribe 2.0 Nano`, `Qwen3-ASR 0.6B`, `Whisper small/large-v3-turbo`, `Nemotron`), ② **추론 · 번역 모델(LLM)**(`Gemma`, `Qwen`, `Hy-MT`), ③ **공용 화자 구분 모델**(`pyannote-segmentation-3.0` + `CAM++` 기본 / `NeMo TitaNet` 대안 — 화자 구분 미지원 전사 모델에 자동 배선). 미설치 카드에서는 `내려받기`를 단일 주 동작으로 두고 사전 선택은 보조 텍스트 버튼으로 낮춘다. 특정 모델에 종속적인 설정(TinyASR 38개 언어팩·스레드·언어 고정, Cohere 언어·구두점/ITN, SenseVoice ITN, Whisper/Qwen 청크·스레드, LLM 스레드·사고 모드·GPU/CPU, pyannote 임베딩·민감도·최대 화자 수)은 전역 상단이 아니라 **해당 모델 카드 하위 설정 영역**에 배치한다.
  - **실시간·기록 타임스탬프·수동 제목 편집 및 입력 소스 구분**: 실시간 녹음과 기록 목록·상세는 OS 로컬 타임존 기준 **시작 날짜·시각(`YYYY-MM-DD HH:mm:ss`)**과 발언별 **절대 시각(`HH:mm:ss`) + 상대 시각(`+MM:SS`, 1시간 이상 `+H:MM:SS`)**을 함께 표시한다(목록 항목은 `YYYY-MM-DD HH:mm · MM:SS`, 상세 헤더는 자정을 넘기면 종료 날짜도 포함). 자동 요약이 꺼져 있거나 제목이 비어 있는 대화에서도 상단 편집 버튼과 제목 영역 빠른 `제목 입력` CTA로 언제든 제목·요약을 직접 입력할 수 있으며, 요약이 빈 목록 카드는 첫 전사 문장 발췌(최대 2줄)를 보조 표시한다. 기기 내 마이크/시스템 오디오 영역과 외부 웨어러블(`Omi BLE`) 영역은 `Spacer`/구분선으로 시각 분리한다. Android `LiveScreen`은 코어 `SessionSnapshot`에 `started_at`이 없어 `rememberSaveable` 및 첫 세그먼트 역산을 사용한다(후속 코어 필드 노출 시 정밀도 보강).
  - **외부 오디오 파일 가져오기 (전 플랫폼 동등)**: macOS와 동일하게 Android에서도 `Live`/`History`에서 SAF(`OpenDocument`)로 외부 오디오(`wav`/`m4a`/`mp3`/`aac`/`flac`/`ogg`/`opus`)를 가져와 `MediaExtractor`+`MediaCodec`으로 16 kHz 모노 PCM16 WAV로 디코딩한 뒤 코어 파일 전사(`Engine::import_audio_wav`)·보관 파이프라인에 투입할 수 있다.
  - **긴 본문 줄바꿈 규칙**: 모든 플랫폼의 우측/본문 영역에서 긴 텍스트는 `weight(1f)` / `min_w_0()`으로 경계 안에서 자연 줄바꿈하고, 우측 버튼·배지는 줄어들거나 잘리지 않게 고정한다.
  - **월간 캘린더 고정 6주 격자 및 인접 월 구분**: `HistoryCalendar` 월간 보기는 모든 달을 **고정 6주 × 7열(42칸)**으로 채워 모양이 일관되게 유지되도록 한다. 빈 공백 대신 이전 달·다음 달 날짜를 함께 보여 주며, 라이트·다크 모두 현재 달이 전경(`calendarInMonth`: 라이트 `#FFFFFF`/다크 `#252636`)·인접 월이 후경(`calendarOutOfMonth`: 라이트 `#EFF1F5`/다크 `#1E1E2E`, 격자 외곽은 `surfaceContainerLow`)으로 놓이도록 **불투명 AA 토큰**만 사용한다(일괄 투명도 `alpha`로 대비가 떨어지는 처리 금지). 인접 월 1일은 `M/1`로 표기하고, 숫자·배지는 모두 `4.5:1` 이상을 지킨다. 모든 날짜 셀은 상단 기준 정렬 + 고정 배지 슬롯 높이로 7열 숫자 기준선을 맞춘다. `오늘(Today)`은 `선택(Selected)`과 독립된 `warn` 링(`2dp`)으로 표시한다. `이전 달`/`다음 달` 이동 시 선택 일(day)은 대상 월 말일로 클램핑해 유지하며, 격자 전체 범위의 녹음·로컬 일정 건수를 함께 배지로 표시한다. 주말 색에 실패 전용 `error` 색을 오용하지 않는다. 아젠다 길이는 `MM:SS`/`H:MM:SS`로 통일한다.
  - **Omi 버튼 설정 문법 통일 및 입력 소스 분리**: `ButtonSettingsScreen`도 다른 설정 화면과 동일하게 `CardScreen` + 3개 `Section`(① 제스처 매핑: `ChoiceLine` 내부 1줄 설명·길게 누르기 안내, ② 녹음 시작/중단 입력 소스 `button_toggle_source`: `RadioLine` `Omi` 기본 / `휴대폰 마이크` 선택 — 위젯 기본 소스와 독립, 백그라운드 마이크 OS 제약 경고 및 `recording_alerts` 고우선순위 1탭 알림 폴백 안내, ③ `Actions` 기본값 복원 — `button_toggle_source` 포함) 문법을 따른다.
  - **통합 권한 관리 · 캘린더 계정 그룹핑 · 대화 내 검색**: `설정 > 데이터 · 앱`에 모든 필수/권장/선택 권한(알림·블루투스/API≤30 위치·마이크·캘린더·배터리 최적화 제외·정확한 알람) 상태 확인(`ON_RESUME` 자동 갱신)과 직접 인가 요청·시스템 설정 열기 및 Fold 기기 감지 시 삼성 One UI `커버 화면에서 앱 계속 사용` 안내 카드를 제공하는 **`권한 관리`(`PermissionsScreen`)** 화면을 둔다. 로컬 캘린더 목록은 **계정별 섹션 헤더와 `TriStateCheckbox` 전체 선택/해제(`N/M`)**로 그룹핑하며, 캘린더 뷰에서 대화를 열었다 돌아와도 1패인 복귀 캐시(`CalendarViewSnapshot`, `CalendarConversationsCache`, `CalendarEventsCache`, `calendarListState`)로 월/일·구간·스크롤을 보존한다. 기록 검색 시 코어 `weft_core::search` 기반 목록 스니펫 강조(`SearchHighlight.kt`)와 함께 대화 상세 상단 돋보기(`ic_search`) 검색 바에서 **검색어 하이라이트·건수(`N / M`)·`이전(↑)`/`다음(↓)` 순환 점프·첫 매칭 자동 스크롤**을 제공한다.
  - **계정 없음**: Weft는 계정이 없으므로 어떤 플랫폼 사이드바에도 사용자 아바타/계정 전환 UI를 두지 않는다.
  - **모델 저장소 차이(불가피)**: macOS/Linux(`Weft.app`·`weft-server`)는 공용 경로(`WEFT_MODELS_DIR` → `$XDG_DATA_HOME/weft/models` → `~/.local/share/weft/models`)를 쓰고, Android는 OS 샌드박스(Scoped Storage) 때문에 앱 전용 `filesDir/models`를 유지한다.
  - **원본 오디오 보관·기록 내 구간 재생**: 기본 보관 정책은 재전사·구간 재생 여유를 위해 **`7일 보관(Keep7Days)`**으로 통일하고, `즉시 삭제` / `1일` / `7일` / `30일` / `직접 삭제` 5단계와 대화 `Pin` 삭제 예외를 유지한다. Android `ProcessingScreen`에서도 `AudioRetentionSection`을 최상위에 노출하고, 포그라운드 유휴 시 만료 자동 정리(`sweep`)를 수행하며 스필된 `.rec`는 코어에서 재생 가능한 `.wav`로 변환해 저장한다(미변환 `.rec`는 `MediaPlayer`에 전달하지 않음). 기록 상세 화면(macOS `History`, Android `ConversationScreen`)은 원음 유무에 따라 재생/중지·실제 파일 길이·원음 삭제·구간 `▶ MM:SS` 앵커 점프 재생 바(`MediaPlayer` `AudioAttributes`·`AudioFocus`·오류 리스너 적용)를 두거나, 원음이 없을 때 사유 안내(`NoticeCard`)와 `보관 설정` 바로가기 버튼을 표시한다.
  - `DeviceOnly` 모드에서도 공개 모델 파일(SHA-256 검증) 내려받기는 허용한다.
- 버튼은 할 일을 동사로 적는다(`듣기 시작`). 문제는 무슨 일인지, 자료는 안전한지, 무엇을 하면 되는지 순서로 적는다.
- 글 설정과 키는 저장 버튼을 눌러야 반영한다. 키와 토큰은 저장한 뒤 다시 보여 주지 않고, 입력 중인 값도
  화면 상태 저장(`rememberSaveable`)에 넣지 않는다.

### 기기 상태

배터리는 실시간 탭의 상단 막대, 밀린 녹음은 상태 카드 바로 아래의 한 줄, 용량은 기기 설정에 둔다. 알릴
것이 없으면 줄을 만들지 않는다. 문턱값과 문구의 조건은 [`specs/device-status.md`](specs/device-status.md)에
있다. 높이가 480dp보다 낮은 화면(눕힌 폰)에서는 듣는 중 카드만 고정하고 나머지는 목록과 함께 민다.

### 홈 화면 위젯

Android·macOS 동등하게 **3종 위젯**을 제공한다: ① **녹음·상태 위젯**(`StatusWidget` / `WeftStatusWidget`: 녹음 상태·입력 소스 전환 배지·녹음 버튼·대기열 요약 1줄 `진행 N · 대기 M · 보류 K`), ② **처리 대기열 위젯**(`QueueWidget` / `WeftQueueWidget`: 진행률·ETA·진행/대기/보류 건수 및 대기열 화면 직행), ③ **빠른 녹음 위젯**(`QuickRecordWidget` / `WeftQuickRecordWidget`: 컴팩트 원탭 녹음 시작/중지). 녹음·시작·종료·대기 중에는 배지 전환을 잠그고, 위젯 기본 입력 소스는 앱 `설정` → `오디오 · 기기`에서도 지정할 수 있다(Omi 물리 버튼 토글 소스와 독립). Android 12+에서 백그라운드 `휴대폰 마이크` 포그라운드 서비스 시작이 제한되므로, `휴대폰 마이크` 녹음 시작 버튼은 앱을 포그라운드로 열어 즉시 시작하게 한다(무음 실패 방지). 문구는 앱 화면보다 짧게 적고 설명은 앱에 맡긴다.
색은 `res/values*/colors.xml`에 있으며 `Theme.kt`의 같은 역할과 맞춘다. 옆 사람이 볼 수 있으므로 대화 내용을
넣지 않는다. 동작은 [`specs/widget.md`](specs/widget.md)에 있다.

### 화면

| 여는 곳 | 화면 |
|------|------|
| 첫 실행 | 개인정보와 권한. 설정과 실시간 탭에서 다시 열 수 있다 |
| 탭 | 실시간, 기록(목록·상세 시분초 타임라인), 메모리, 태스크, 설정 |
| 기록 | 대화 상세(헤더·전사 조각 시분초, 제목·요약 수정·빈 제목 빠른 입력, 대화 내 검색 돋보기·`N / M`·`↑`/`↓` 점프·하이라이트, 다시 요약, 중간 분할, 화자 병합·**화자 다시 구분**(보관된 16 kHz 모노 PCM16 WAV), 삭제, 조각 수정·원문·교정 제안·메모리 추가, 원음 앵커 재생) |
| 실시간과 기록의 상단 막대 | 질문하기, 외부 오디오 파일 가져오기 |
| 실시간, 설정 | 기기 설정 → SD 카드 동기화, 오디오 시험, Omi 버튼 설정. 끊겨 있으면 마지막으로 읽은 값과 때 |
| 실시간의 밀린 녹음 줄, 기기 설정의 저장소 줄 | SD 카드 동기화 |
| 설정 | 처리 구성(전송 정책·경로·Fallback·오디오 보관), 온디바이스 모델(TinyASR·Cohere Nano·SenseVoice·Nemotron·Gemma LLM), 클라우드 모델(제공자별 API 키·모델 조회·Custom 헤더/OpenCode Go·연결 테스트), 자체 서버(다중 서버 편집·우선순위·토큰·연결 테스트), 화자 이름 사전, 로컬 캘린더(권한·계정별 `TriStateCheckbox` 그룹 선택·요약 맥락), 위젯 기본 입력 소스, Omi 버튼(미연결 시에도 변경 가능, `button_toggle_source` 분리), 처리 대기열(전체 진행률·ETA·단계별 요약), Markdown 노트, AI 도구 연결, 권한 관리(전체 권한 상태·직접 요청·Fold One UI 안내), 백업, 통계와 단가, 배터리 안내, Weft 정보(버전, 빌드 커밋과 날짜, 앱 ID, 휴대폰, 라이선스 및 모델 고지) |

### 언어

지원하는 언어는 영어(`values/`)와 한국어(`values-ko/`)다. 앱 설정의 `언어`와 Android 13부터 있는 시스템 설정의
앱별 언어는 한 값이고, 나중에 바꾼 쪽을 따른다(`platform/AppLanguage.kt`). 화면, 알림, 위젯이 그 값을 쓴다. 노트의
절 제목은 앱 언어가 아니라 대화의 언어를 따른다.

언어를 더할 때 고칠 곳:

1. `res/values-<언어>/strings.xml`과 그 안의 `locale_tag`. 빠진 문자열은 린트가 막는다. 시스템 설정의 목록은 빌드가
   폴더를 보고 만든다.
2. `SettingsScreen.kt`의 언어 목록과 `language_*` 문자열.
3. 노트의 절 제목: 코어의 `NoteLanguage`, `vault::language_of`, `vault.rs`와 `vault/daily.rs`의 문구.
4. `AppLanguageTest`의 언어 목록. 그다음 §9를 새 언어로 한 번 돈다.

말하는 언어(`speech_language`)는 전사 모델이 정하므로 따로다. 문장 안에 수와 명사를 함께 쓰면 언어마다 복수형이
달라진다. `Notes not written: 2`처럼 떼어 쓰거나 `plurals`를 쓴다.

## 9. 확인

1. 비어 있음, 진행 중, 성공, 실패를 직접 눌러 보고, 비슷한 기존 화면과 용어·공통 컴포넌트·배치·상태 표시를 비교한다.
2. 영어와 한국어, 글자 크기 100%와 200%, 라이트와 다크, 세로와 가로에서 잘림, 겹침, 낮은 대비를 본다.
3. 입력 방식에 맞춰 점검한다: 터치 영역(폰·폴더블·태블릿), 키보드 이동·초점(입력란이 키보드에 가리지 않음, 뒤로 가기가 대화상자와 화면을 차례로 닫음), 마우스/포인터 조작(지원 시).
4. 애니메이션을 끄고 녹음 표시가 남는지, 방향이 있는 아이콘이 RTL에서 뒤집히는지 본다.
5. 화면 로직은 `src/test`의 `ScreenLogicTest`, 색은 `ThemeTest`, 주요 흐름은 `src/androidTest`의 `ScreensTest`에 더한다.

`src/debug`의 `DemoActivity`는 기기, 녹음, 모델을 대역으로 바꾼 앱이다. 데이터와 설정은 진짜 코어를 쓰며
release에는 들어가지 않는다. `seed`는 **앱의 기록을 모두 지우고** 지어낸 자료를 넣으므로 에뮬레이터에서만 쓴다.

```bash
adb shell am start -n org.weft.app.next/org.libreomi.app.demo.DemoActivity --ez seed true
adb shell am start -n org.weft.app.next/org.libreomi.app.demo.DemoActivity --ez fail true   # 대역이 실패한다
adb shell settings put system font_scale 2.0                # 끝나면 1.0
adb shell cmd uimode night yes                              # 끝나면 no
adb shell settings put global animator_duration_scale 0     # 끝나면 1
adb shell settings put global debug.force_rtl 1             # 앱을 다시 연다. 끝나면 0
```

`ScreensTest`도 앱의 기록을 바꾸고 끝나면 앱을 지우므로 `ANDROID_SERIAL`로 에뮬레이터를 정해 돌린다.
에뮬레이터는 `-no-audio`로 켠다. macOS에서 이 옵션이 없으면 마이크 테스트 중에 멈출 수 있다.

```bash
ANDROID_HOME="$HOME/Library/Android/sdk" ANDROID_SERIAL=emulator-5554 mise exec -- \
  apps/android/gradlew -p apps/android connectedDebugAndroidTest \
  -Pandroid.testInstrumentationRunnerArguments.class=org.libreomi.app.ui.ScreensTest
```
