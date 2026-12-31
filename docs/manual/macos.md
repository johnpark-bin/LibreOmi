# 매뉴얼: Weft macOS 데스크톱 앱

Rust·GPUI 기반 macOS 앱(`apps/macos`, `Weft.app`)의 빌드, 실행, 보안 모드, 단축키 안내다.
최소 지원 환경은 macOS 14.4+ (Apple Silicon 우선)다.

## 빌드와 실행

```bash
./build.sh test --target app --platform macos    # rustfmt, clippy(-D warnings), 단위 테스트
./build.sh build --platform macos                # target/macos/Weft.app 번들 조립 및 Ad-hoc 서명
./build.sh run --platform macos                  # 빌드 후 Weft.app 실행
```

## 데이터 위치 및 보안

- 앱 데이터: `~/Library/Application Support/Weft/` (`weft.db`, 구 `libreomi.db` 자동 이행)
- API 키·서버 토큰: macOS Keychain (`org.weft.app`)
- 전송 정책(회사 보안 모드):
  - `표준`: 온디바이스·자체 서버·클라우드 모두 허용
  - `사설망·로컬 전용`: 클라우드 차단, 자체 서버는 `X-Weft-Local-Only: 1` 확인 시에만 허용(Fail-Closed)
  - `기기 내 완결`: 모든 원격 전송 차단(로컬 전용)
- 요약 끄기(`사용 안 함(전사 전용)`): LLM 없이 전사·타임라인·Markdown 노트만 저장

## 주요 단축키

| 단축키 | 동작 |
|--------|------|
| `Cmd+,` | 설정 열기 |
| `Cmd+1` ~ `Cmd+5` | 실시간 / 기록 / 메모리 / 태스크 / 질문하기 |
| `Shift+Cmd+2` | 캘린더 뷰 |
| `Opt+Cmd+S` | 사이드바 보기/가리기 |
| `Shift+Cmd+R` | 녹음 시작 / 종료 |
| `Shift+Cmd+P` | 일시 중지 / 재개 |
| `Shift+Cmd+M` | 북마크·메모 추가 (`Cmd+M`은 창 최소화) |
| `Shift+Cmd+C` | 전체 대화 복사 |
| `Cmd+C/V/X/A/Z`, `Shift+Cmd+Z` | 표준 편집 동작 |
| `Cmd+W`, `Cmd+M`, `Cmd+H`, `Cmd+Q`, `Ctrl+Cmd+F` | 창 닫기, 최소화, 가리기, 종료(녹음 중 확인), 전체 화면 |

## Weft 정보(About) 페이지

상단 메뉴 `Weft → Weft에 관하여`, `도움말 → Weft 정보`, 또는 `설정 → Weft 정보`에서 버전,
빌드 코드, 빌드 커밋, 빌드 일자, 번들 ID, macOS 버전, 아키텍처를 확인하고 `전체 복사`할 수 있다.

## 문제 해결

- **시스템 오디오·마이크 권한**: 시스템 설정 → 개인정보 보호 및 보안에서 `Weft` 권한을 확인한다.
- **기존 `LibreOmi` 데이터 이행**: `weft.db`가 없는 폴더에 `libreomi.db`가 있으면 첫 실행 시 자동 이행한다.
