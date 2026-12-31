# Weft 앱 아이콘 자산

삶의 이벤트와 기록을 엮어 개인의 맥락을 만드는 **Weft**의 새 브랜드 아이콘 마스터 자산이다.
Apple의 최신 iOS/macOS **Liquid Glass** 디자인 언어(반투명 유리 레이어, 상단 스페큘러 하이라이트,
교차 굴절 깊이, 통일된 스쿼클 비율, Default/Dark/Clear/Tinted 멀티 어피어런스 대응)를 기준으로 제작했다.

## 디자인 콘셉트

- **형태**: 수직으로 선 3개의 반투명 프로스트 유리 날실 기둥(시간축·하루의 흐름) 사이로 따뜻한 호박색–코랄
  유리 씨실 파형 리본(음성·삶의 이벤트)이 **앞 → 뒤(유리 굴절) → 앞**으로 교차하며 엮이는 기하학적 마크.
- **색 토큰**:
  - Default 배경: 딥 인디고 → 트와일라잇 코발트 (`#162044` → `#293F7A`)
  - Dark 배경: 딥 옵시디언 → 슬레이트 (`#0E111A` → `#1C2233`)
  - 날실(Warp): 프로스트 화이트-아이스 (`#FFFFFF` / `#DCE7FF`)
  - 씨실(Weft): 웜 앰버 → 코랄 (`#F7BA5B` → `#FF9966`)
- **텍스트 없음 · 안전 영역 준수**: 29px Spotlight·메뉴 막대에서도 실루엣이 즉시 읽히도록 중앙 68% 안전 영역
  안에 배치했다.

## 파일 목록 및 플랫폼별 적용 방법

| 파일 | 용도 | 적용 작업 |
|------|------|-----------|
| `weft-icon-default-1024.png` | 1024×1024 풀블리드 마스터(Default). iOS `AppIcon`, Xcode `Icon Composer` `.icon` 배경+글리프 기준 | `DT-04`, `DT-20` |
| `weft-icon-dark-1024.png` | 1024×1024 풀블리드 마스터(Dark). iOS/macOS 다크 어피어런스 대응 | `DT-04`, `DT-20` |
| `weft-icon-macos-1024.png` | macOS HIG 스쿼클(824×824) + 미세 그림자·유리 림 마스크 적용 1024×1024 PNG | `DT-20` |
| `Weft.icns` | macOS `Weft.app/Contents/Resources/Weft.icns`에 바로 넣는 멀티 해상도 아이콘 번들(16–1024px) | `DT-20` |
| `weft-glyph-foreground.svg` | 108×108 벡터 전경 레이어(지름 66dp 안전 원 내부). Android `ic_launcher_foreground.xml` 및 Apple `Icon Composer` 레이어 원본 | `DT-04`, `DT-20` |
| `weft-glyph-monochrome.svg` | 108×108 단색 벡터(앞·뒤 교차 컷아웃). Android `ic_launcher_monochrome.xml` 및 Apple Tinted/Clear Mono 원본 | `DT-04`, `DT-20` |
| `weft-menubar-template.svg` | 22×22 macOS 메뉴 막대(`NSStatusItem` `isTemplate = true`) 전용 단색 템플릿 아이콘 | `DT-61` |
