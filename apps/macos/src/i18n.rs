//! 영어·한국어 문자열 테이블. 한쪽 언어 누락을 단위 테스트로 막는다(DA-16).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Ko,
    En,
}

impl Lang {
    /// OS 언어(`defaults read -g AppleLanguages`, `LC_ALL`, `LANG`)를 감지하고,
    /// 한국어(`ko*`)가 아니면 기본값으로 영어(`Lang::En`)를 사용한다.
    pub fn from_system() -> Self {
        if let Ok(out) = std::process::Command::new("/usr/bin/defaults")
            .args(["read", "-g", "AppleLanguages"])
            .output()
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(first) = text
                .lines()
                .map(|l| {
                    l.trim()
                        .trim_matches(|c| c == '"' || c == ',' || c == '(' || c == ')')
                })
                .find(|l| !l.is_empty())
            {
                return if first.to_ascii_lowercase().starts_with("ko") {
                    Self::Ko
                } else {
                    Self::En
                };
            }
        }
        for var in ["LC_ALL", "LANG"] {
            if let Ok(val) = std::env::var(var)
                && !val.trim().is_empty()
            {
                return if val.trim().to_ascii_lowercase().starts_with("ko") {
                    Self::Ko
                } else {
                    Self::En
                };
            }
        }
        Self::En
    }

    pub fn from_setting(setting: &str) -> Self {
        let lower = setting.trim().to_ascii_lowercase();
        if lower.starts_with("ko") {
            Self::Ko
        } else if lower.starts_with("en") {
            Self::En
        } else {
            Self::from_system()
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    AppName,
    NavLive,
    NavHistory,
    NavMemories,
    NavTasks,
    NavChat,
    NavSettings,
    NavAbout,
    PolicyStandard,
    PolicyPrivateOnly,
    PolicyDeviceOnly,
    LlmDisabled,
    MenuAbout,
    MenuSettings,
    MenuHide,
    MenuHideOthers,
    MenuShowAll,
    MenuQuit,
    MenuFile,
    MenuEdit,
    MenuRecording,
    MenuView,
    MenuWindow,
    MenuHelp,
    MenuToggleRecording,
    MenuPauseResume,
    MenuAddBookmark,
    MenuImportFile,
    MenuExportBackup,
    MenuImportBackup,
    MenuCloseWindow,
    MenuUndo,
    MenuRedo,
    MenuCut,
    MenuCopy,
    MenuPaste,
    MenuSelectAll,
    MenuFind,
    MenuFindInConversation,
    MenuEditConversation,
    MenuCopyTranscript,
    MenuToggleSidebar,
    MenuHideScreenShare,
    MenuZoomIn,
    MenuZoomOut,
    MenuZoomReset,
    MenuToggleFullscreen,
    MenuMinimize,
    MenuZoom,
    MenuBringAllToFront,
    MenuOpenMain,
    MenuShortcuts,
    MenuPrivacy,
    MenuLicenses,
    MenuInputSource,
    MenuEgressPolicy,
    SourceMicOnly,
    SourceSystemOnly,
    SourceMicAndSystem,
    SourceOmiBle,
    StatusIdle,
    StatusRecording,
    StatusPaused,
    ActionStart,
    ActionStop,
    ActionPause,
    ActionResume,
    ActionCopyAll,
    AboutTitle,
    AboutSubtitle,
    AboutVersion,
    AboutBuildCode,
    AboutBuildCommit,
    AboutBuildDate,
    AboutBundleId,
    AboutBuildType,
    AboutOsVersion,
    AboutArch,
    AboutCopyInfo,
    AboutCopied,
    AboutLicenses,
    HistoryList,
    HistoryCalendar,
    SettingsProcessing,
    SettingsAudio,
    SettingsModels,
    SettingsCalendar,
    SettingsReplacements,
    SettingsQueue,
    SettingsVault,
    SettingsMcp,
    SettingsBackup,
    SettingsStats,
    QuitConfirmTitle,
    QuitConfirmBody,
    QuitConfirmSave,
    QuitConfirmCancel,
    EmptyMemories,
    EmptyTasks,
    EmptyHistory,
    PlaceholderChat,
    SearchPlaceholder,
}

#[cfg(test)]
pub const ALL_KEYS: &[Key] = &[
    Key::AppName,
    Key::NavLive,
    Key::NavHistory,
    Key::NavMemories,
    Key::NavTasks,
    Key::NavChat,
    Key::NavSettings,
    Key::NavAbout,
    Key::PolicyStandard,
    Key::PolicyPrivateOnly,
    Key::PolicyDeviceOnly,
    Key::LlmDisabled,
    Key::MenuAbout,
    Key::MenuSettings,
    Key::MenuHide,
    Key::MenuHideOthers,
    Key::MenuShowAll,
    Key::MenuQuit,
    Key::MenuFile,
    Key::MenuEdit,
    Key::MenuRecording,
    Key::MenuView,
    Key::MenuWindow,
    Key::MenuHelp,
    Key::MenuToggleRecording,
    Key::MenuPauseResume,
    Key::MenuAddBookmark,
    Key::MenuImportFile,
    Key::MenuExportBackup,
    Key::MenuImportBackup,
    Key::MenuCloseWindow,
    Key::MenuUndo,
    Key::MenuRedo,
    Key::MenuCut,
    Key::MenuCopy,
    Key::MenuPaste,
    Key::MenuSelectAll,
    Key::MenuFind,
    Key::MenuFindInConversation,
    Key::MenuEditConversation,
    Key::MenuCopyTranscript,
    Key::MenuToggleSidebar,
    Key::MenuHideScreenShare,
    Key::MenuZoomIn,
    Key::MenuZoomOut,
    Key::MenuZoomReset,
    Key::MenuToggleFullscreen,
    Key::MenuMinimize,
    Key::MenuZoom,
    Key::MenuBringAllToFront,
    Key::MenuOpenMain,
    Key::MenuShortcuts,
    Key::MenuPrivacy,
    Key::MenuLicenses,
    Key::MenuInputSource,
    Key::MenuEgressPolicy,
    Key::SourceMicOnly,
    Key::SourceSystemOnly,
    Key::SourceMicAndSystem,
    Key::SourceOmiBle,
    Key::StatusIdle,
    Key::StatusRecording,
    Key::StatusPaused,
    Key::ActionStart,
    Key::ActionStop,
    Key::ActionPause,
    Key::ActionResume,
    Key::ActionCopyAll,
    Key::AboutTitle,
    Key::AboutSubtitle,
    Key::AboutVersion,
    Key::AboutBuildCode,
    Key::AboutBuildCommit,
    Key::AboutBuildDate,
    Key::AboutBundleId,
    Key::AboutBuildType,
    Key::AboutOsVersion,
    Key::AboutArch,
    Key::AboutCopyInfo,
    Key::AboutCopied,
    Key::AboutLicenses,
    Key::HistoryList,
    Key::HistoryCalendar,
    Key::SettingsProcessing,
    Key::SettingsAudio,
    Key::SettingsModels,
    Key::SettingsCalendar,
    Key::SettingsReplacements,
    Key::SettingsQueue,
    Key::SettingsVault,
    Key::SettingsMcp,
    Key::SettingsBackup,
    Key::SettingsStats,
    Key::QuitConfirmTitle,
    Key::QuitConfirmBody,
    Key::QuitConfirmSave,
    Key::QuitConfirmCancel,
    Key::EmptyMemories,
    Key::EmptyTasks,
    Key::EmptyHistory,
    Key::PlaceholderChat,
    Key::SearchPlaceholder,
];

pub fn t(lang: Lang, key: Key) -> &'static str {
    match lang {
        Lang::Ko => match key {
            Key::AppName => "Weft",
            Key::NavLive => "실시간",
            Key::NavHistory => "기록",
            Key::NavMemories => "메모리",
            Key::NavTasks => "태스크",
            Key::NavChat => "질문하기",
            Key::NavSettings => "설정",
            Key::NavAbout => "Weft 정보",
            Key::PolicyStandard => "표준",
            Key::PolicyPrivateOnly => "사설망·로컬 전용",
            Key::PolicyDeviceOnly => "기기 내 완결",
            Key::LlmDisabled => "사용 안 함(전사 전용)",
            Key::MenuAbout => "Weft에 관하여",
            Key::MenuSettings => "설정…",
            Key::MenuHide => "Weft 가리기",
            Key::MenuHideOthers => "기타 가리기",
            Key::MenuShowAll => "모두 보기",
            Key::MenuQuit => "Weft 종료",
            Key::MenuFile => "파일",
            Key::MenuEdit => "편집",
            Key::MenuRecording => "녹음",
            Key::MenuView => "보기",
            Key::MenuWindow => "윈도우",
            Key::MenuHelp => "도움말",
            Key::MenuToggleRecording => "녹음 시작 / 종료",
            Key::MenuPauseResume => "일시 중지 / 재개",
            Key::MenuAddBookmark => "북마크·메모 추가",
            Key::MenuImportFile => "오디오/영상 파일 가져오기…",
            Key::MenuExportBackup => "백업 내보내기…",
            Key::MenuImportBackup => "백업 가져오기…",
            Key::MenuCloseWindow => "창 닫기",
            Key::MenuUndo => "실행 취소",
            Key::MenuRedo => "다시 실행",
            Key::MenuCut => "오려두기",
            Key::MenuCopy => "복사하기",
            Key::MenuPaste => "붙여넣기",
            Key::MenuSelectAll => "전체 선택",
            Key::MenuFind => "찾기…",
            Key::MenuFindInConversation => "대화 내 찾기…",
            Key::MenuEditConversation => "제목·요약 편집",
            Key::MenuCopyTranscript => "전체 대화 복사",
            Key::MenuToggleSidebar => "사이드바 보기/가리기",
            Key::MenuHideScreenShare => "화면 공유에서 창 숨기기",
            Key::MenuZoomIn => "확대",
            Key::MenuZoomOut => "축소",
            Key::MenuZoomReset => "실제 크기",
            Key::MenuToggleFullscreen => "전체 화면 시작",
            Key::MenuMinimize => "최소화",
            Key::MenuZoom => "확대/축소",
            Key::MenuBringAllToFront => "모두 앞으로 가져오기",
            Key::MenuOpenMain => "메인 창 열기",
            Key::MenuShortcuts => "키보드 단축키",
            Key::MenuPrivacy => "개인정보 고지",
            Key::MenuLicenses => "오픈소스 라이선스",
            Key::MenuInputSource => "입력 소스",
            Key::MenuEgressPolicy => "전송 정책",
            Key::SourceMicOnly => "마이크",
            Key::SourceSystemOnly => "시스템 소리",
            Key::SourceMicAndSystem => "마이크 + 시스템",
            Key::SourceOmiBle => "Omi BLE",
            Key::StatusIdle => "대기 중",
            Key::StatusRecording => "녹음 중",
            Key::StatusPaused => "일시 중지됨",
            Key::ActionStart => "녹음 시작",
            Key::ActionStop => "녹음 종료(저장)",
            Key::ActionPause => "일시 중지",
            Key::ActionResume => "재개",
            Key::ActionCopyAll => "전체 대화 복사",
            Key::AboutTitle => "Weft 정보",
            Key::AboutSubtitle => "삶의 이벤트와 기록을 엮는 로컬 우선 개인 맥락 플랫폼",
            Key::AboutVersion => "버전",
            Key::AboutBuildCode => "빌드 코드",
            Key::AboutBuildCommit => "빌드 커밋",
            Key::AboutBuildDate => "빌드 일자",
            Key::AboutBundleId => "번들 ID",
            Key::AboutBuildType => "빌드 유형",
            Key::AboutOsVersion => "macOS 버전",
            Key::AboutArch => "아키텍처",
            Key::AboutCopyInfo => "전체 복사",
            Key::AboutCopied => "복사됨",
            Key::AboutLicenses => "오픈소스 라이선스",
            Key::HistoryList => "목록",
            Key::HistoryCalendar => "캘린더",
            Key::SettingsProcessing => "처리 구성",
            Key::SettingsAudio => "오디오 및 기기",
            Key::SettingsModels => "온디바이스 모델",
            Key::SettingsCalendar => "캘린더",
            Key::SettingsReplacements => "전사 교정 사전 및 용어",
            Key::SettingsQueue => "처리 대기열",
            Key::SettingsVault => "Markdown 노트",
            Key::SettingsMcp => "AI 도구 연결(MCP)",
            Key::SettingsBackup => "백업(JSON v1)",
            Key::SettingsStats => "통계와 단가",
            Key::QuitConfirmTitle => "녹음이 진행 중입니다",
            Key::QuitConfirmBody => "저장하고 Weft를 종료할까요?",
            Key::QuitConfirmSave => "저장 후 종료",
            Key::QuitConfirmCancel => "취소",
            Key::EmptyMemories => "아직 저장된 메모리가 없습니다.",
            Key::EmptyTasks => "아직 할 일이 없습니다.",
            Key::EmptyHistory => "아직 저장된 대화가 없습니다.",
            Key::PlaceholderChat => "기록에 관해 무엇이든 질문해 보세요.",
            Key::SearchPlaceholder => "검색… (⌘F)",
        },
        Lang::En => match key {
            Key::AppName => "Weft",
            Key::NavLive => "Live",
            Key::NavHistory => "History",
            Key::NavMemories => "Memories",
            Key::NavTasks => "Tasks",
            Key::NavChat => "Ask",
            Key::NavSettings => "Settings",
            Key::NavAbout => "About Weft",
            Key::PolicyStandard => "Standard",
            Key::PolicyPrivateOnly => "Private / Local Only",
            Key::PolicyDeviceOnly => "Device Only",
            Key::LlmDisabled => "Off (Transcription Only)",
            Key::MenuAbout => "About Weft",
            Key::MenuSettings => "Settings…",
            Key::MenuHide => "Hide Weft",
            Key::MenuHideOthers => "Hide Others",
            Key::MenuShowAll => "Show All",
            Key::MenuQuit => "Quit Weft",
            Key::MenuFile => "File",
            Key::MenuEdit => "Edit",
            Key::MenuRecording => "Recording",
            Key::MenuView => "View",
            Key::MenuWindow => "Window",
            Key::MenuHelp => "Help",
            Key::MenuToggleRecording => "Start / Stop Recording",
            Key::MenuPauseResume => "Pause / Resume",
            Key::MenuAddBookmark => "Add Bookmark / Note",
            Key::MenuImportFile => "Import Audio / Video File…",
            Key::MenuExportBackup => "Export Backup…",
            Key::MenuImportBackup => "Import Backup…",
            Key::MenuCloseWindow => "Close Window",
            Key::MenuUndo => "Undo",
            Key::MenuRedo => "Redo",
            Key::MenuCut => "Cut",
            Key::MenuCopy => "Copy",
            Key::MenuPaste => "Paste",
            Key::MenuSelectAll => "Select All",
            Key::MenuFind => "Find…",
            Key::MenuFindInConversation => "Find in Conversation…",
            Key::MenuEditConversation => "Edit Title & Summary",
            Key::MenuCopyTranscript => "Copy Full Transcript",
            Key::MenuToggleSidebar => "Toggle Sidebar",
            Key::MenuHideScreenShare => "Hide Window from Screen Share",
            Key::MenuZoomIn => "Zoom In",
            Key::MenuZoomOut => "Zoom Out",
            Key::MenuZoomReset => "Actual Size",
            Key::MenuToggleFullscreen => "Enter Full Screen",
            Key::MenuMinimize => "Minimize",
            Key::MenuZoom => "Zoom",
            Key::MenuBringAllToFront => "Bring All to Front",
            Key::MenuOpenMain => "Open Main Window",
            Key::MenuShortcuts => "Keyboard Shortcuts",
            Key::MenuPrivacy => "Privacy Notice",
            Key::MenuLicenses => "Open Source Licenses",
            Key::MenuInputSource => "Input Source",
            Key::MenuEgressPolicy => "Egress Policy",
            Key::SourceMicOnly => "Microphone",
            Key::SourceSystemOnly => "System Audio",
            Key::SourceMicAndSystem => "Mic + System",
            Key::SourceOmiBle => "Omi BLE",
            Key::StatusIdle => "Idle",
            Key::StatusRecording => "Recording",
            Key::StatusPaused => "Paused",
            Key::ActionStart => "Start Recording",
            Key::ActionStop => "Stop & Save",
            Key::ActionPause => "Pause",
            Key::ActionResume => "Resume",
            Key::ActionCopyAll => "Copy Full Transcript",
            Key::AboutTitle => "About Weft",
            Key::AboutSubtitle => "Local-first personal context platform weaving life's events",
            Key::AboutVersion => "Version",
            Key::AboutBuildCode => "Build Code",
            Key::AboutBuildCommit => "Build Commit",
            Key::AboutBuildDate => "Build Date",
            Key::AboutBundleId => "Bundle ID",
            Key::AboutBuildType => "Build Type",
            Key::AboutOsVersion => "macOS Version",
            Key::AboutArch => "Architecture",
            Key::AboutCopyInfo => "Copy All",
            Key::AboutCopied => "Copied",
            Key::AboutLicenses => "Open Source Licenses",
            Key::HistoryList => "List",
            Key::HistoryCalendar => "Calendar",
            Key::SettingsProcessing => "Processing",
            Key::SettingsAudio => "Audio & Device",
            Key::SettingsModels => "On-Device Models",
            Key::SettingsCalendar => "Calendars",
            Key::SettingsReplacements => "Replacements & Terms",
            Key::SettingsQueue => "Processing Queue",
            Key::SettingsVault => "Markdown Vault",
            Key::SettingsMcp => "AI Tools (MCP)",
            Key::SettingsBackup => "Backup (JSON v1)",
            Key::SettingsStats => "Usage & Pricing",
            Key::QuitConfirmTitle => "Recording in progress",
            Key::QuitConfirmBody => "Save and quit Weft?",
            Key::QuitConfirmSave => "Save & Quit",
            Key::QuitConfirmCancel => "Cancel",
            Key::EmptyMemories => "No memories saved yet.",
            Key::EmptyTasks => "No tasks yet.",
            Key::EmptyHistory => "No conversations yet.",
            Key::PlaceholderChat => "Ask anything about your recordings.",
            Key::SearchPlaceholder => "Search… (⌘F)",
        },
    }
}

/// 반복 없는 UI 문구용 인라인 한/영 선택 헬퍼.
/// 정적 테스트가 모든 호출의 비어 있지 않음과 영어 측 한글 혼입 0건을 검증한다.
#[inline]
pub const fn tr(lang: Lang, ko: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Ko => ko,
        Lang::En => en,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains_hangul(s: &str) -> bool {
        s.chars().any(|c| {
            ('\u{ac00}'..='\u{d7a3}').contains(&c) || ('\u{3130}'..='\u{318f}').contains(&c)
        })
    }

    #[test]
    fn korean_and_english_strings_have_full_parity_and_no_blanks() {
        for &key in ALL_KEYS {
            let ko = t(Lang::Ko, key);
            let en = t(Lang::En, key);
            assert!(!ko.trim().is_empty(), "empty ko string for {key:?}");
            assert!(!en.trim().is_empty(), "empty en string for {key:?}");
            assert!(
                !contains_hangul(en),
                "unexpected hangul in English key {key:?}: {en:?}"
            );
        }
    }

    #[derive(Debug)]
    struct StringLit {
        line: usize,
        start: usize,
        end: usize,
        value: String,
    }

    #[derive(Debug, Clone)]
    struct ArmSpan {
        start: usize,
        end: usize,
        is_ko: bool,
    }

    /// Rust 소스의 주석·`#[cfg(test)]` 모듈을 제외한 코드에서 문자열 리터럴과
    /// `Lang::Ko =>` / `Lang::En =>` match 분기 범위를 수집한다.
    fn scan_source(src: &str) -> (Vec<StringLit>, Vec<ArmSpan>, Vec<usize>) {
        let bytes = src.as_bytes();
        let n = bytes.len();
        let mut lits = Vec::new();
        let mut arms = Vec::new();
        let mut tr_calls = Vec::new();
        let mut i = 0usize;
        let mut line = 1usize;

        while i < n {
            let b = bytes[i];
            if b == b'\n' {
                line += 1;
                i += 1;
                continue;
            }
            // #[cfg(test)] 블록 전체 건너뛰기
            if b == b'#'
                && src[i..].starts_with("#[cfg(test)]")
                && let Some(brace_rel) = src[i..].find('{')
            {
                let brace_pos = i + brace_rel;
                let end = skip_balanced(src, brace_pos, b'{', b'}');
                line += src[i..end].bytes().filter(|&x| x == b'\n').count();
                i = end;
                continue;
            }
            // 줄 주석
            if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
                while i < n && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            // 중첩 블록 주석
            if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                let mut depth = 1usize;
                i += 2;
                while i < n && depth > 0 {
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    if bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            // raw string literal r#"..."#
            if b == b'r' && i + 1 < n && (bytes[i + 1] == b'"' || bytes[i + 1] == b'#') {
                let prev_is_ident =
                    i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
                if !prev_is_ident {
                    let mut j = i + 1;
                    let mut hashes = 0usize;
                    while j < n && bytes[j] == b'#' {
                        hashes += 1;
                        j += 1;
                    }
                    if j < n && bytes[j] == b'"' {
                        let start = i;
                        let start_line = line;
                        j += 1;
                        let content_start = j;
                        let closing = format!("\"{}", "#".repeat(hashes));
                        while j < n && !src[j..].starts_with(&closing) {
                            if bytes[j] == b'\n' {
                                line += 1;
                            }
                            j += 1;
                        }
                        let value = src[content_start..j].to_owned();
                        let end = (j + closing.len()).min(n);
                        lits.push(StringLit {
                            line: start_line,
                            start,
                            end,
                            value,
                        });
                        i = end;
                        continue;
                    }
                }
            }
            // 일반 문자열 리터럴
            if b == b'"' {
                let start = i;
                let start_line = line;
                i += 1;
                let mut val = String::new();
                while i < n && bytes[i] != b'"' {
                    if bytes[i] == b'\\' && i + 1 < n {
                        let next_ch = src[i + 1..].chars().next().unwrap_or('\\');
                        if next_ch == '\n' {
                            line += 1;
                        }
                        val.push('\\');
                        val.push(next_ch);
                        i += 1 + next_ch.len_utf8();
                        continue;
                    }
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    let ch = src[i..].chars().next().unwrap();
                    val.push(ch);
                    i += ch.len_utf8();
                }
                let end = (i + 1).min(n);
                lits.push(StringLit {
                    line: start_line,
                    start,
                    end,
                    value: val,
                });
                i = end;
                continue;
            }
            // 문자 리터럴 (라이프타임 'a 제외)
            if b == b'\'' {
                let mut j = i + 1;
                if j < n && bytes[j] == b'\\' {
                    j += 1;
                    while j < n && bytes[j] != b'\'' && bytes[j] != b'\n' {
                        j += 1;
                    }
                    if j < n && bytes[j] == b'\'' {
                        i = j + 1;
                        continue;
                    }
                } else if j < n {
                    let ch = src[j..].chars().next().unwrap();
                    let after = j + ch.len_utf8();
                    if after < n && bytes[after] == b'\'' {
                        i = after + 1;
                        continue;
                    }
                }
            }
            // Lang::Ko => / Lang::En => 분기 탐지
            if b == b'L' && (src[i..].starts_with("Lang::Ko") || src[i..].starts_with("Lang::En")) {
                let is_ko = src[i..].starts_with("Lang::Ko");
                let after_kw = i + "Lang::Ko".len();
                let ws_end = src[after_kw..]
                    .find(|c: char| !c.is_whitespace())
                    .map_or(n, |rel| after_kw + rel);
                if src[ws_end..].starts_with("=>") {
                    let body_start = ws_end + 2;
                    let arm_end = find_match_arm_end(src, body_start);
                    arms.push(ArmSpan {
                        start: body_start,
                        end: arm_end,
                        is_ko,
                    });
                }
            }
            // i18n::tr( 또는 tr( 3-인자 호출 탐지
            if src[i..].starts_with("i18n::tr(") {
                let prev_ok =
                    i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
                if prev_ok {
                    tr_calls.push(i + "i18n::tr(".len());
                }
            } else if src[i..].starts_with("tr(") {
                let prev_ok = i == 0
                    || !(bytes[i - 1].is_ascii_alphanumeric()
                        || bytes[i - 1] == b'_'
                        || bytes[i - 1] == b':');
                if prev_ok {
                    let args_end = skip_balanced(src, i + 2, b'(', b')');
                    let inner = &src[i + 3..args_end.saturating_sub(1)];
                    if count_top_level_commas(inner) >= 2 {
                        tr_calls.push(i + 3);
                    }
                }
            }

            let ch = src[i..].chars().next().unwrap();
            i += ch.len_utf8();
        }

        (lits, arms, tr_calls)
    }

    fn skip_balanced(src: &str, open_pos: usize, open: u8, close: u8) -> usize {
        let bytes = src.as_bytes();
        let n = bytes.len();
        let mut depth = 0usize;
        let mut i = open_pos;
        while i < n {
            let b = bytes[i];
            if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
                while i < n && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                let mut cdepth = 1usize;
                i += 2;
                while i < n && cdepth > 0 {
                    if bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                        cdepth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                        cdepth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            if b == b'"' {
                i += 1;
                while i < n && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(n);
                continue;
            }
            if b == open {
                depth += 1;
            } else if b == close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            i += 1;
        }
        n
    }

    fn find_match_arm_end(src: &str, start: usize) -> usize {
        let bytes = src.as_bytes();
        let n = bytes.len();
        let mut i = src[start..]
            .find(|c: char| !c.is_whitespace())
            .map_or(n, |rel| start + rel);
        if i < n && bytes[i] == b'{' {
            return skip_balanced(src, i, b'{', b'}');
        }
        let mut paren = 0usize;
        let mut brace = 0usize;
        let mut bracket = 0usize;
        while i < n {
            let b = bytes[i];
            if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
                while i < n && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if b == b'"' {
                i += 1;
                while i < n && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(n);
                continue;
            }
            match b {
                b'(' => paren += 1,
                b')' => {
                    if paren == 0 {
                        return i;
                    }
                    paren -= 1;
                }
                b'{' => brace += 1,
                b'}' => {
                    if brace == 0 {
                        return i;
                    }
                    brace -= 1;
                }
                b'[' => bracket += 1,
                b']' => {
                    if bracket == 0 {
                        return i;
                    }
                    bracket -= 1;
                }
                b',' if paren == 0 && brace == 0 && bracket == 0 => return i,
                _ => {}
            }
            i += 1;
        }
        n
    }

    fn count_top_level_commas(inner: &str) -> usize {
        let bytes = inner.as_bytes();
        let n = bytes.len();
        let mut i = 0usize;
        let mut paren = 0usize;
        let mut brace = 0usize;
        let mut bracket = 0usize;
        let mut commas = 0usize;
        while i < n {
            let b = bytes[i];
            if b == b'"' {
                i += 1;
                while i < n && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(n);
                continue;
            }
            match b {
                b'(' => paren += 1,
                b')' => paren = paren.saturating_sub(1),
                b'{' => brace += 1,
                b'}' => brace = brace.saturating_sub(1),
                b'[' => bracket += 1,
                b']' => bracket = bracket.saturating_sub(1),
                b',' if paren == 0 && brace == 0 && bracket == 0 => commas += 1,
                _ => {}
            }
            i += 1;
        }
        commas
    }

    fn split_tr_args(src: &str, args_start: usize) -> Vec<(usize, usize)> {
        let args_end = skip_balanced(src, args_start - 1, b'(', b')');
        let content_end = args_end.saturating_sub(1);
        let bytes = src.as_bytes();
        let mut parts = Vec::new();
        let mut part_start = args_start;
        let mut i = args_start;
        let mut paren = 0usize;
        let mut brace = 0usize;
        let mut bracket = 0usize;
        while i < content_end {
            let b = bytes[i];
            if b == b'/' && i + 1 < content_end && bytes[i + 1] == b'/' {
                while i < content_end && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if b == b'"' {
                i += 1;
                while i < content_end && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(content_end);
                continue;
            }
            match b {
                b'(' => paren += 1,
                b')' => paren = paren.saturating_sub(1),
                b'{' => brace += 1,
                b'}' => brace = brace.saturating_sub(1),
                b'[' => bracket += 1,
                b']' => bracket = bracket.saturating_sub(1),
                b',' if paren == 0 && brace == 0 && bracket == 0 => {
                    parts.push((part_start, i));
                    part_start = i + 1;
                }
                _ => {}
            }
            i += 1;
        }
        if part_start < content_end && !src[part_start..content_end].trim().is_empty() {
            parts.push((part_start, content_end));
        }
        parts
    }

    fn verify_file_i18n(rel_path: &str, src: &str) {
        let (lits, arms, tr_calls) = scan_source(src);
        let mut errors = Vec::new();
        let mut allowed_ko_ranges: Vec<(usize, usize)> = Vec::new();

        // 1) 모든 tr(lang, ko, en) 호출 검증: ko/en 비어 있지 않고, en에 한글 없음.
        for args_start in tr_calls {
            let args = split_tr_args(src, args_start);
            if args.len() != 3 {
                let line = src[..args_start].bytes().filter(|&b| b == b'\n').count() + 1;
                errors.push(format!("{rel_path}:{line}: expected 3 args in tr()"));
                continue;
            }
            let (ko_s, ko_e) = args[1];
            let (en_s, en_e) = args[2];
            let ko_lits: Vec<&StringLit> = lits
                .iter()
                .filter(|l| l.start >= ko_s && l.end <= ko_e)
                .collect();
            let en_lits: Vec<&StringLit> = lits
                .iter()
                .filter(|l| l.start >= en_s && l.end <= en_e)
                .collect();
            if ko_lits.len() != 1 || en_lits.len() != 1 {
                let line = src[..args_start].bytes().filter(|&b| b == b'\n').count() + 1;
                errors.push(format!(
                    "{rel_path}:{line}: tr() ko/en must each be a single string literal"
                ));
                continue;
            }
            let ko = &ko_lits[0];
            let en = &en_lits[0];
            if ko.value.trim().is_empty() {
                errors.push(format!("{rel_path}:{}: empty ko string in tr()", ko.line));
            }
            if en.value.trim().is_empty() {
                errors.push(format!("{rel_path}:{}: empty en string in tr()", en.line));
            }
            if contains_hangul(&en.value) {
                errors.push(format!(
                    "{rel_path}:{}: hangul in en string of tr(): {:?}",
                    en.line, en.value
                ));
            }
            allowed_ko_ranges.push((ko.start, ko.end));
        }

        // 2) Lang::Ko => 분기는 한글 허용, Lang::En => 분기는 한글 금지.
        for arm in &arms {
            if arm.is_ko {
                allowed_ko_ranges.push((arm.start, arm.end));
            } else {
                for lit in &lits {
                    if lit.start >= arm.start && lit.end <= arm.end && contains_hangul(&lit.value) {
                        errors.push(format!(
                            "{rel_path}:{}: hangul in Lang::En arm: {:?}",
                            lit.line, lit.value
                        ));
                    }
                }
            }
        }

        // 3) 허용 범위(tr() ko 인자 및 Lang::Ko => 분기) 밖의 한글 리터럴 금지.
        for lit in &lits {
            if !contains_hangul(&lit.value) {
                continue;
            }
            let allowed = allowed_ko_ranges
                .iter()
                .any(|&(s, e)| lit.start >= s && lit.end <= e);
            if !allowed {
                errors.push(format!(
                    "{rel_path}:{}: untranslated hangul literal: {:?}",
                    lit.line, lit.value
                ));
            }
        }

        assert!(
            errors.is_empty(),
            "i18n verification failed for {rel_path} ({} issue(s)):\n{}",
            errors.len(),
            errors.join("\n")
        );
    }

    #[test]
    fn no_untranslated_korean_literals_in_macos_ui_sources() {
        let files = [
            ("src/main.rs", include_str!("main.rs")),
            ("src/menus.rs", include_str!("menus.rs")),
            ("src/state.rs", include_str!("state.rs")),
            (
                "src/platform/menubar.rs",
                include_str!("platform/menubar.rs"),
            ),
            (
                "src/platform/permissions.rs",
                include_str!("platform/permissions.rs"),
            ),
            ("src/platform/window.rs", include_str!("platform/window.rs")),
            ("src/ui/about.rs", include_str!("ui/about.rs")),
            ("src/ui/components.rs", include_str!("ui/components.rs")),
            ("src/ui/text_input.rs", include_str!("ui/text_input.rs")),
            ("src/search_nav.rs", include_str!("search_nav.rs")),
        ];
        for (rel, src) in files {
            verify_file_i18n(rel, src);
        }
    }
}
