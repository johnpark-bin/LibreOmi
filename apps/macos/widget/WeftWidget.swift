import Darwin
import Foundation
import SwiftUI
import WidgetKit

// MARK: - 상수

private enum WeftWidgetConstants {
    static let appGroupID = "group.org.weft.app"
    static let stateFileName = "widget_state.json"
    static let statusWidgetKind = "org.weft.app.widget.status"
    static let queueWidgetKind = "org.weft.app.widget.queue"
    static let quickRecordWidgetKind = "org.weft.app.widget.quick-record"

    static let toggleRecordingURL = URL(string: "weft://action/toggle-recording")!
    static let openQueueURL = URL(string: "weft://open/queue")!

    /// 앱 갱신이 실패했을 때의 안전망 재조회 주기(녹음 중 1분, 대기 중 15분)
    static let idleRefreshIntervalSeconds: TimeInterval = 15 * 60
    static let recordingRefreshIntervalSeconds: TimeInterval = 60
}

private enum WeftWidgetInputSource: String, CaseIterable, Identifiable {
    case mic
    case system
    case micAndSystem = "mic_and_system"
    case omiBle = "omi_ble"

    var id: String { rawValue }

    var startURL: URL {
        URL(string: "weft://action/start-recording?source=\(rawValue)")!
    }

    func chipLabel(appLanguage: String?) -> String {
        switch self {
        case .mic:
            return WeftWidgetText.localized(ko: "마이크", en: "Mic", appLanguage: appLanguage)
        case .system:
            return WeftWidgetText.localized(ko: "시스템", en: "System", appLanguage: appLanguage)
        case .micAndSystem:
            return WeftWidgetText.localized(ko: "혼합", en: "Mix", appLanguage: appLanguage)
        case .omiBle:
            return WeftWidgetText.localized(ko: "Omi", en: "Omi", appLanguage: appLanguage)
        }
    }
}

// MARK: - Catppuccin Latte (Light) / Mocha (Dark) · Mauve 팔레트 (docs/18-desktop-ui-guide.md)

private struct WidgetPalette {
    let base: Color
    let surface: Color
    let text: Color
    let subtext: Color
    let mauve: Color
    let onMauve: Color
    let recording: Color
    let ok: Color
    let warn: Color
    let error: Color

    static func forScheme(_ scheme: ColorScheme) -> WidgetPalette {
        if scheme == .dark {
            return WidgetPalette(
                base: Color(red: 0x1E / 255, green: 0x1E / 255, blue: 0x2E / 255),
                surface: Color(red: 0x31 / 255, green: 0x32 / 255, blue: 0x44 / 255),
                text: Color(red: 0xCD / 255, green: 0xD6 / 255, blue: 0xF4 / 255),
                subtext: Color(red: 0xBA / 255, green: 0xC2 / 255, blue: 0xDE / 255),
                mauve: Color(red: 0xCB / 255, green: 0xA6 / 255, blue: 0xF7 / 255),
                onMauve: Color(red: 0x11 / 255, green: 0x11 / 255, blue: 0x1B / 255),
                recording: Color(red: 0xD2 / 255, green: 0x0F / 255, blue: 0x39 / 255),
                ok: Color(red: 0xA6 / 255, green: 0xE3 / 255, blue: 0xA1 / 255),
                warn: Color(red: 0xF9 / 255, green: 0xE2 / 255, blue: 0xAF / 255),
                error: Color(red: 0xF3 / 255, green: 0x8B / 255, blue: 0xA8 / 255)
            )
        }
        return WidgetPalette(
            base: Color(red: 0xEF / 255, green: 0xF1 / 255, blue: 0xF5 / 255),
            surface: Color(red: 0xE6 / 255, green: 0xE9 / 255, blue: 0xEF / 255),
            text: Color(red: 0x4C / 255, green: 0x4F / 255, blue: 0x69 / 255),
            subtext: Color(red: 0x5C / 255, green: 0x5F / 255, blue: 0x77 / 255),
            mauve: Color(red: 0x72 / 255, green: 0x27 / 255, blue: 0xD6 / 255),
            onMauve: .white,
            recording: Color(red: 0xD2 / 255, green: 0x0F / 255, blue: 0x39 / 255),
            ok: Color(red: 0x26 / 255, green: 0x6B / 255, blue: 0x1A / 255),
            warn: Color(red: 0x80 / 255, green: 0x50 / 255, blue: 0x00 / 255),
            error: Color(red: 0xB8 / 255, green: 0x0D / 255, blue: 0x32 / 255)
        )
    }
}

// MARK: - 비민감 상태 스냅샷 모델

/// App Group 공유 컨테이너의 `widget_state.json`과 1:1 대응한다.
/// 개인정보 계약상 전사 원문·제목·요약·캘린더 일정 필드는 두지 않는다.
struct WeftWidgetState: Codable, Equatable {
    struct QueueCounts: Codable, Equatable {
        let active: Int
        let queued: Int
        let held: Int
        let progressPct: Int?
        let etaSeconds: Int?

        enum CodingKeys: String, CodingKey {
            case active
            case queued
            case held
            case progressPct = "progress_pct"
            case etaSeconds = "eta_seconds"
        }

        init(
            active: Int,
            queued: Int,
            held: Int,
            progressPct: Int? = nil,
            etaSeconds: Int? = nil
        ) {
            self.active = max(0, active)
            self.queued = max(0, queued)
            self.held = max(0, held)
            self.progressPct = progressPct.map { min(max($0, 0), 100) }
            self.etaSeconds = etaSeconds.flatMap { $0 > 0 ? $0 : nil }
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            active = max(0, try c.decode(Int.self, forKey: .active))
            queued = max(0, try c.decode(Int.self, forKey: .queued))
            held = max(0, try c.decode(Int.self, forKey: .held))
            let rawPct = try c.decodeIfPresent(Int.self, forKey: .progressPct)
            progressPct = rawPct.map { min(max($0, 0), 100) }
            let rawEta = try c.decodeIfPresent(Int.self, forKey: .etaSeconds)
            etaSeconds = rawEta.flatMap { $0 > 0 ? $0 : nil }
        }

        static let empty = QueueCounts(active: 0, queued: 0, held: 0)

        var total: Int { active + queued + held }
        var hasPendingWork: Bool { active > 0 || queued > 0 }
    }

    let recording: Bool
    let paused: Bool
    let elapsedSeconds: Int
    let egressPolicy: String
    let inputSource: String
    let appLanguage: String?
    let queue: QueueCounts

    enum CodingKeys: String, CodingKey {
        case recording
        case paused
        case elapsedSeconds = "elapsed_seconds"
        case egressPolicy = "egress_policy"
        case inputSource = "input_source"
        case appLanguage = "app_language"
        case queue
    }

    init(
        recording: Bool,
        paused: Bool,
        elapsedSeconds: Int,
        egressPolicy: String,
        inputSource: String,
        appLanguage: String? = nil,
        queue: QueueCounts
    ) {
        self.recording = recording
        self.paused = paused
        self.elapsedSeconds = elapsedSeconds
        self.egressPolicy = egressPolicy
        self.inputSource = inputSource
        self.appLanguage = appLanguage
        self.queue = queue
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        recording = try c.decode(Bool.self, forKey: .recording)
        paused = try c.decode(Bool.self, forKey: .paused)
        elapsedSeconds = try c.decode(Int.self, forKey: .elapsedSeconds)
        egressPolicy = try c.decode(String.self, forKey: .egressPolicy)
        inputSource = try c.decode(String.self, forKey: .inputSource)
        appLanguage = try c.decodeIfPresent(String.self, forKey: .appLanguage)
        queue = try c.decode(QueueCounts.self, forKey: .queue)
    }

    static let idle = WeftWidgetState(
        recording: false,
        paused: false,
        elapsedSeconds: 0,
        egressPolicy: "standard",
        inputSource: "mic",
        queue: .empty
    )

    static let previewRecording = WeftWidgetState(
        recording: true,
        paused: false,
        elapsedSeconds: 125,
        egressPolicy: "device_only",
        inputSource: "mic_and_system",
        queue: QueueCounts(active: 1, queued: 2, held: 0, progressPct: 42, etaSeconds: 185)
    )

    static let previewQueue = WeftWidgetState(
        recording: false,
        paused: false,
        elapsedSeconds: 0,
        egressPolicy: "private_only",
        inputSource: "mic",
        queue: QueueCounts(active: 1, queued: 3, held: 1, progressPct: 58, etaSeconds: 240)
    )
}

enum WeftWidgetStateLoader {
    private static func realUserHomeURL() -> URL? {
        if let pw = getpwuid(getuid()), let dir = pw.pointee.pw_dir {
            return URL(fileURLWithPath: String(cString: dir), isDirectory: true)
        }
        return nil
    }

    static func load() -> WeftWidgetState {
        let decoder = JSONDecoder()
        // 1) App Group 공유 컨테이너 (유료 서명 팀·프로비저닝 환경)
        if let containerURL = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: WeftWidgetConstants.appGroupID
        ) {
            let groupURL = containerURL.appendingPathComponent(WeftWidgetConstants.stateFileName)
            if let data = try? Data(contentsOf: groupURL),
               let state = try? decoder.decode(WeftWidgetState.self, from: data) {
                return state
            }
        }
        // 2) 로컬 개발 서명 폴백: ~/Library/Application Support/Weft/widget_state.json (단일 파일 읽기 전용)
        if let home = realUserHomeURL() {
            let fallbackURL = home
                .appendingPathComponent("Library/Application Support/Weft")
                .appendingPathComponent(WeftWidgetConstants.stateFileName)
            if let data = try? Data(contentsOf: fallbackURL),
               let state = try? decoder.decode(WeftWidgetState.self, from: data) {
                return state
            }
        }
        return .idle
    }
}

// MARK: - 표시 문자열 매핑

private enum WeftWidgetText {
    private static func isKorean(for appLanguage: String? = nil) -> Bool {
        if let code = appLanguage?.lowercased(), !code.isEmpty {
            if code.hasPrefix("ko") { return true }
            if code.hasPrefix("en") { return false }
        }
        return Locale.current.language.languageCode?.identifier == "ko"
    }

    static func localized(ko: String, en: String, appLanguage: String? = nil) -> String {
        isKorean(for: appLanguage) ? ko : en
    }

    static var statusDisplayName: String {
        localized(ko: "Weft 녹음 상태", en: "Weft Recording Status")
    }

    static var statusDescription: String {
        localized(
            ko: "녹음 상태, 입력 소스, 전송 정책, 대기열 요약을 표시합니다. 전사·제목·요약·일정은 노출하지 않습니다.",
            en: "Shows recording state, input source, egress policy, and queue summary without exposing transcripts, titles, summaries, or calendar events."
        )
    }

    static var queueDisplayName: String {
        localized(ko: "Weft 처리 대기열", en: "Weft Processing Queue")
    }

    static var queueDescription: String {
        localized(
            ko: "진행·대기·보류 건수, 진행률, 예상 남은 시간을 표시합니다. 전사·제목·요약·일정은 노출하지 않습니다.",
            en: "Shows active, queued, and held counts with progress and ETA without exposing transcripts, titles, summaries, or calendar events."
        )
    }

    static var quickRecordDisplayName: String {
        localized(ko: "Weft 빠른 녹음", en: "Weft Quick Record")
    }

    static var quickRecordDescription: String {
        localized(
            ko: "한 번 탭해 현재 선택 소스로 녹음을 시작하거나 중지합니다. 전사·제목·요약·일정은 노출하지 않습니다.",
            en: "One-tap start or stop recording with the selected source without exposing transcripts, titles, summaries, or calendar events."
        )
    }

    static func recordingLabel(for state: WeftWidgetState) -> String {
        if state.recording && state.paused {
            return localized(ko: "일시 중지", en: "Paused", appLanguage: state.appLanguage)
        }
        if state.recording {
            return localized(ko: "녹음 중", en: "Recording", appLanguage: state.appLanguage)
        }
        return localized(ko: "대기 중", en: "Idle", appLanguage: state.appLanguage)
    }

    static func toggleActionLabel(for state: WeftWidgetState) -> String {
        state.recording
            ? localized(ko: "녹음 종료", en: "Stop", appLanguage: state.appLanguage)
            : localized(ko: "녹음 시작", en: "Record", appLanguage: state.appLanguage)
    }

    static func egressLabel(for rawValue: String, appLanguage: String? = nil) -> String {
        switch rawValue {
        case "standard":
            return localized(ko: "표준", en: "Standard", appLanguage: appLanguage)
        case "private_only":
            return localized(ko: "사설망·로컬 전용", en: "Private/Local", appLanguage: appLanguage)
        case "device_only":
            return localized(ko: "기기 내 완결", en: "Device Only", appLanguage: appLanguage)
        default:
            // 알 수 없는 정책 값을 표준(외부 허용)으로 오인 표시하지 않는다.
            return localized(ko: "정책 확인 필요", en: "Policy Unknown", appLanguage: appLanguage)
        }
    }

    static func inputSourceLabel(for rawValue: String, appLanguage: String? = nil) -> String {
        switch rawValue {
        case "mic":
            return localized(ko: "마이크", en: "Mic", appLanguage: appLanguage)
        case "system":
            return localized(ko: "시스템 소리", en: "System", appLanguage: appLanguage)
        case "mic_and_system":
            return localized(ko: "마이크+시스템", en: "Mic + System", appLanguage: appLanguage)
        case "omi_ble":
            return localized(ko: "Omi", en: "Omi", appLanguage: appLanguage)
        default:
            return localized(ko: "입력 확인", en: "Input", appLanguage: appLanguage)
        }
    }

    static func formattedDuration(_ totalSeconds: Int) -> String {
        let clamped = max(0, totalSeconds)
        let hours = clamped / 3600
        let minutes = (clamped % 3600) / 60
        let seconds = clamped % 60
        if hours > 0 {
            return String(format: "%d:%02d:%02d", hours, minutes, seconds)
        }
        return String(format: "%02d:%02d", minutes, seconds)
    }

    static func queueTitle(appLanguage: String? = nil) -> String {
        localized(ko: "대기열", en: "Queue", appLanguage: appLanguage)
    }

    static func queueSummary(_ queue: WeftWidgetState.QueueCounts, appLanguage: String? = nil) -> String {
        localized(
            ko: "진행 \(queue.active) · 대기 \(queue.queued) · 보류 \(queue.held)",
            en: "Active \(queue.active) · Queued \(queue.queued) · Held \(queue.held)",
            appLanguage: appLanguage
        )
    }

    static func progressEtaLine(_ queue: WeftWidgetState.QueueCounts, appLanguage: String? = nil) -> String? {
        var parts: [String] = []
        if let pct = queue.progressPct {
            parts.append("\(pct)%")
        }
        if let eta = queue.etaSeconds, eta > 0 {
            parts.append(etaSummary(queue, appLanguage: appLanguage))
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    static func etaSummary(_ queue: WeftWidgetState.QueueCounts, appLanguage: String? = nil) -> String {
        if let seconds = queue.etaSeconds, seconds > 0 {
            if seconds < 60 {
                return localized(ko: "약 1분 미만", en: "< 1 min", appLanguage: appLanguage)
            }
            let totalMinutes = max(1, (seconds + 30) / 60)
            let hours = totalMinutes / 60
            let minutes = totalMinutes % 60
            if hours > 0 && minutes > 0 {
                return localized(
                    ko: "약 \(hours)시간 \(minutes)분",
                    en: "~\(hours)h \(minutes)m",
                    appLanguage: appLanguage
                )
            }
            if hours > 0 {
                return localized(ko: "약 \(hours)시간", en: "~\(hours)h", appLanguage: appLanguage)
            }
            return localized(ko: "약 \(totalMinutes)분", en: "~\(totalMinutes) min", appLanguage: appLanguage)
        }
        if queue.hasPendingWork {
            return localized(ko: "남은 시간 계산 중", en: "Calculating ETA", appLanguage: appLanguage)
        }
        if queue.held > 0 {
            return localized(
                ko: "보류 \(queue.held)건 확인 필요",
                en: "\(queue.held) held · Needs review",
                appLanguage: appLanguage
            )
        }
        return localized(ko: "처리할 작업 없음", en: "Queue is empty", appLanguage: appLanguage)
    }

    static func heldAlertLabel(_ held: Int, appLanguage: String? = nil) -> String {
        localized(
            ko: "보류 \(held)건 · 확인 필요",
            en: "\(held) held · Review",
            appLanguage: appLanguage
        )
    }

    static func openQueueLabel(appLanguage: String? = nil) -> String {
        localized(ko: "대기열 열기", en: "Open Queue", appLanguage: appLanguage)
    }

    static func startWithSourceHint(appLanguage: String? = nil) -> String {
        localized(ko: "이 소스로 녹음 시작", en: "Start recording", appLanguage: appLanguage)
    }
}

// MARK: - 시맨틱 스타일

private extension WeftWidgetState {
    func statusColor(in p: WidgetPalette) -> Color {
        if recording && paused {
            return p.warn
        }
        if recording {
            return p.recording
        }
        return p.subtext
    }

    var statusSymbolName: String {
        if recording && paused {
            return "pause.circle.fill"
        }
        if recording {
            return "record.circle.fill"
        }
        return "mic.circle"
    }

    func egressColor(in p: WidgetPalette) -> Color {
        switch egressPolicy {
        case "device_only":
            return p.ok
        case "private_only":
            return p.mauve
        case "standard":
            return p.subtext
        default:
            return p.warn
        }
    }

    var egressSymbolName: String {
        switch egressPolicy {
        case "device_only":
            return "lock.shield.fill"
        case "private_only":
            return "network.badge.shield.half.filled"
        case "standard":
            return "globe"
        default:
            return "exclamationmark.shield.fill"
        }
    }
}

// MARK: - 타임라인 공급자

struct WeftWidgetEntry: TimelineEntry {
    let date: Date
    let state: WeftWidgetState
}

struct WeftWidgetTimelineProvider: TimelineProvider {
    let previewState: WeftWidgetState

    init(previewState: WeftWidgetState = .previewRecording) {
        self.previewState = previewState
    }

    func placeholder(in context: Context) -> WeftWidgetEntry {
        WeftWidgetEntry(date: .now, state: .idle)
    }

    func getSnapshot(in context: Context, completion: @escaping (WeftWidgetEntry) -> Void) {
        let state = context.isPreview ? previewState : WeftWidgetStateLoader.load()
        completion(WeftWidgetEntry(date: .now, state: state))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<WeftWidgetEntry>) -> Void) {
        let now = Date()
        let state = WeftWidgetStateLoader.load()
        let entry = WeftWidgetEntry(date: now, state: state)
        let interval = (state.recording || state.queue.hasPendingWork)
            ? WeftWidgetConstants.recordingRefreshIntervalSeconds
            : WeftWidgetConstants.idleRefreshIntervalSeconds
        let nextRefresh = now.addingTimeInterval(interval)
        completion(Timeline(entries: [entry], policy: .after(nextRefresh)))
    }
}

// MARK: - 렌더링 모드 적응형 스타일 (fullColor / vibrant / accented)

private struct WidgetAppearance {
    let palette: WidgetPalette
    let renderingMode: WidgetRenderingMode

    /// `.fullColor`가 아닌 바탕화면 비활성(`.vibrant`)·색조(`.accented`) 모드 여부.
    /// 이 모드에서는 불투명 채움 배경이 단색 밝은 판으로 납작해져 글자를 가리므로 투명 바탕+윤곽선만 쓴다.
    var isFullColor: Bool { renderingMode == .fullColor }
    var containerBackground: Color { isFullColor ? palette.base : .clear }
    var text: Color { isFullColor ? palette.text : .primary }
    var subtext: Color { isFullColor ? palette.subtext : .secondary }
    var dividerColor: Color { isFullColor ? palette.text.opacity(0.14) : Color.primary.opacity(0.22) }
    var primaryFillTint: Color { isFullColor ? palette.mauve : .primary }
    var recordingFillTint: Color { isFullColor ? palette.recording : .primary }
    var warnText: Color { isFullColor ? palette.warn : .primary }
    var queueActiveText: Color { isFullColor ? palette.mauve : .primary }

    func buttonForeground(isRecording: Bool) -> Color {
        guard isFullColor else { return .primary }
        return isRecording ? .white : palette.onMauve
    }

    func chipForeground(isSelected: Bool) -> Color {
        guard isFullColor else { return isSelected ? .primary : .secondary }
        return isSelected ? palette.onMauve : palette.subtext
    }

    func statusColor(for state: WeftWidgetState) -> Color {
        guard isFullColor else {
            return state.recording ? .primary : .secondary
        }
        return state.statusColor(in: palette)
    }

    func egressColor(for state: WeftWidgetState) -> Color {
        guard isFullColor else {
            return state.egressPolicy == "standard" ? .secondary : .primary
        }
        return state.egressColor(in: palette)
    }

    func queueCountColor(count: Int, fullColorTint: Color) -> Color {
        guard isFullColor else {
            return count > 0 ? .primary : .secondary
        }
        return fullColorTint
    }
}

/// 카드·박스 배경. 모노크롬 모드에서는 채움 없이 헤어라인 윤곽선만 그려 텍스트 대비를 유지한다.
private struct WidgetCardSurface: View {
    let cornerRadius: CGFloat
    let isFullColor: Bool
    let fillColor: Color

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        if isFullColor {
            shape.fill(fillColor)
        } else {
            shape
                .fill(Color.clear)
                .overlay(shape.strokeBorder(Color.primary.opacity(0.28), lineWidth: 0.8))
        }
    }
}

/// 주 동작 버튼 배경. 모노크롬 모드에서는 채움 없이 굵은 윤곽선만 그리며 전경 텍스트는 분리해 선명히 유지한다.
private struct WidgetActionButtonSurface: View {
    let cornerRadius: CGFloat
    let isFullColor: Bool
    let fillColor: Color
    let isRecording: Bool

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        if isFullColor {
            shape.fill(fillColor)
        } else {
            shape
                .fill(Color.clear)
                .overlay(
                    shape
                        .strokeBorder(
                            Color.primary.opacity(isRecording ? 0.95 : 0.78),
                            lineWidth: isRecording ? 1.6 : 1.25
                        )
                        .widgetAccentable()
                )
        }
    }
}

/// 입력 소스 칩 배경. 모노크롬 모드에서는 선택 상태를 테두리 두께+글자 굵기+앞 점 표시로 구분한다.
private struct WidgetSourceChipSurface: View {
    let cornerRadius: CGFloat
    let isFullColor: Bool
    let isSelected: Bool
    let palette: WidgetPalette

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        if isFullColor {
            shape.fill(isSelected ? palette.mauve : palette.surface)
        } else {
            shape
                .fill(Color.clear)
                .overlay(
                    shape
                        .strokeBorder(
                            Color.primary.opacity(isSelected ? 0.90 : 0.26),
                            lineWidth: isSelected ? 1.4 : 0.75
                        )
                        .widgetAccentable(isSelected)
                )
        }
    }
}

/// `ProgressView`의 모노크롬 트랙 소실을 막기 위한 캡슐 진행률 막대.
private struct WidgetProgressBar: View {
    let value: Double
    let isFullColor: Bool
    let trackColor: Color
    let fillColor: Color

    var body: some View {
        let clamped = min(max(value, 0.0), 1.0)
        GeometryReader { proxy in
            let width = proxy.size.width
            let height = proxy.size.height
            let fillWidth = clamped > 0 ? max(height, width * clamped) : 0
            ZStack(alignment: .leading) {
                Capsule()
                    .fill(isFullColor ? trackColor : Color.primary.opacity(0.22))
                if fillWidth > 0 {
                    Capsule()
                        .fill(isFullColor ? fillColor : Color.primary)
                        .frame(width: fillWidth)
                        .widgetAccentable()
                }
            }
        }
        .frame(height: 5)
    }
}

private struct WidgetVerticalDivider: View {
    let color: Color

    var body: some View {
        Rectangle()
            .fill(color)
            .frame(width: 1)
            .padding(.vertical, 2)
    }
}

// MARK: - 1) 녹음·상태 위젯 뷰 (WeftStatusWidget)

struct WeftStatusWidgetEntryView: View {
    @Environment(\.widgetFamily) private var family
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.widgetRenderingMode) private var renderingMode
    let entry: WeftWidgetEntry

    var body: some View {
        let appearance = WidgetAppearance(
            palette: WidgetPalette.forScheme(colorScheme),
            renderingMode: renderingMode
        )
        switch family {
        case .systemMedium:
            MediumStatusWidgetView(state: entry.state, appearance: appearance)
        default:
            SmallStatusWidgetView(state: entry.state, appearance: appearance)
        }
    }
}

private struct SmallStatusWidgetView: View {
    let state: WeftWidgetState
    let appearance: WidgetAppearance

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 5) {
                Image(systemName: state.statusSymbolName)
                    .font(.headline)
                    .foregroundStyle(appearance.statusColor(for: state))
                    .widgetAccentable(state.recording)
                Text(WeftWidgetText.recordingLabel(for: state))
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(appearance.text)
                    .lineLimit(1)
                Spacer(minLength: 0)
            }

            HStack(spacing: 4) {
                Text(WeftWidgetText.inputSourceLabel(for: state.inputSource, appLanguage: state.appLanguage))
                    .font(.caption2)
                    .foregroundStyle(appearance.subtext)
                    .lineLimit(1)
                if state.recording {
                    Spacer(minLength: 4)
                    Text(WeftWidgetText.formattedDuration(state.elapsedSeconds))
                        .font(.system(.caption, design: .monospaced).weight(.semibold))
                        .foregroundStyle(appearance.text)
                        .lineLimit(1)
                }
            }

            Link(destination: WeftWidgetConstants.openQueueURL) {
                Text(WeftWidgetText.queueSummary(state.queue, appLanguage: state.appLanguage))
                    .font(.system(size: 10).monospacedDigit())
                    .foregroundStyle(state.queue.held > 0 ? appearance.warnText : appearance.subtext)
                    .lineLimit(1)
                    .minimumScaleFactor(0.75)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(WeftWidgetText.queueTitle(appLanguage: state.appLanguage)), \(WeftWidgetText.queueSummary(state.queue, appLanguage: state.appLanguage))")

            Spacer(minLength: 0)

            EgressBadge(
                policy: state.egressPolicy,
                symbolName: state.egressSymbolName,
                color: appearance.egressColor(for: state),
                isFullColor: appearance.isFullColor,
                appLanguage: state.appLanguage
            )

            Link(destination: WeftWidgetConstants.toggleRecordingURL) {
                HStack(spacing: 4) {
                    Image(systemName: state.recording ? "stop.fill" : "record.circle")
                        .widgetAccentable()
                    Text(WeftWidgetText.toggleActionLabel(for: state))
                }
                .font(.caption.weight(.semibold))
                .frame(maxWidth: .infinity)
                .padding(.vertical, 6)
                .foregroundStyle(appearance.buttonForeground(isRecording: state.recording))
                .background(
                    WidgetActionButtonSurface(
                        cornerRadius: 8,
                        isFullColor: appearance.isFullColor,
                        fillColor: state.recording ? appearance.palette.recording : appearance.palette.mauve,
                        isRecording: state.recording
                    )
                )
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(WeftWidgetText.recordingLabel(for: state)), \(WeftWidgetText.inputSourceLabel(for: state.inputSource, appLanguage: state.appLanguage)), \(WeftWidgetText.toggleActionLabel(for: state))")
        }
        .widgetURL(WeftWidgetConstants.toggleRecordingURL)
        .containerBackground(appearance.containerBackground, for: .widget)
    }
}

private struct MediumStatusWidgetView: View {
    let state: WeftWidgetState
    let appearance: WidgetAppearance

    var body: some View {
        let p = appearance.palette
        VStack(spacing: 8) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 6) {
                        Image(systemName: state.statusSymbolName)
                            .font(.title3)
                            .foregroundStyle(appearance.statusColor(for: state))
                            .widgetAccentable(state.recording)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(WeftWidgetText.recordingLabel(for: state))
                                .font(.headline)
                                .foregroundStyle(appearance.text)
                                .lineLimit(1)
                            Text(WeftWidgetText.inputSourceLabel(for: state.inputSource, appLanguage: state.appLanguage))
                                .font(.caption2)
                                .foregroundStyle(appearance.subtext)
                                .lineLimit(1)
                        }
                    }

                    Text(WeftWidgetText.formattedDuration(state.elapsedSeconds))
                        .font(.system(.title3, design: .monospaced).weight(.semibold))
                        .foregroundStyle(state.recording ? appearance.text : appearance.subtext)
                        .lineLimit(1)

                    Spacer(minLength: 0)

                    Link(destination: WeftWidgetConstants.toggleRecordingURL) {
                        HStack(spacing: 5) {
                            Image(systemName: state.recording ? "stop.fill" : "record.circle")
                                .widgetAccentable()
                            Text(WeftWidgetText.toggleActionLabel(for: state))
                        }
                        .font(.caption.weight(.semibold))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 5)
                        .foregroundStyle(appearance.buttonForeground(isRecording: state.recording))
                        .background(
                            WidgetActionButtonSurface(
                                cornerRadius: 8,
                                isFullColor: appearance.isFullColor,
                                fillColor: state.recording ? p.recording : p.mauve,
                                isRecording: state.recording
                            )
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(WeftWidgetText.recordingLabel(for: state)), \(WeftWidgetText.toggleActionLabel(for: state))")
                }

                WidgetVerticalDivider(color: appearance.dividerColor)

                VStack(alignment: .leading, spacing: 6) {
                    EgressBadge(
                        policy: state.egressPolicy,
                        symbolName: state.egressSymbolName,
                        color: appearance.egressColor(for: state),
                        isFullColor: appearance.isFullColor,
                        appLanguage: state.appLanguage
                    )

                    Link(destination: WeftWidgetConstants.openQueueURL) {
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Label(WeftWidgetText.queueTitle(appLanguage: state.appLanguage), systemImage: "tray.full")
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(appearance.text)
                                Spacer()
                                Image(systemName: "chevron.right")
                                    .font(.caption2)
                                    .foregroundStyle(appearance.subtext)
                            }
                            HStack(spacing: 6) {
                                QueuePill(
                                    label: WeftWidgetText.localized(ko: "진행", en: "Act", appLanguage: state.appLanguage),
                                    count: state.queue.active,
                                    tint: appearance.queueCountColor(count: state.queue.active, fullColorTint: p.mauve),
                                    sub: appearance.subtext,
                                    accentCount: state.queue.active > 0
                                )
                                QueuePill(
                                    label: WeftWidgetText.localized(ko: "대기", en: "Q", appLanguage: state.appLanguage),
                                    count: state.queue.queued,
                                    tint: appearance.queueCountColor(count: state.queue.queued, fullColorTint: p.subtext),
                                    sub: appearance.subtext,
                                    accentCount: false
                                )
                                QueuePill(
                                    label: WeftWidgetText.localized(ko: "보류", en: "Hold", appLanguage: state.appLanguage),
                                    count: state.queue.held,
                                    tint: appearance.queueCountColor(count: state.queue.held, fullColorTint: state.queue.held > 0 ? p.warn : p.subtext),
                                    sub: appearance.subtext,
                                    accentCount: state.queue.held > 0
                                )
                            }
                            .accessibilityElement(children: .ignore)
                            .accessibilityLabel(WeftWidgetText.queueSummary(state.queue, appLanguage: state.appLanguage))
                            if let progressEta = WeftWidgetText.progressEtaLine(state.queue, appLanguage: state.appLanguage) {
                                Text(progressEta)
                                    .font(.system(size: 10).monospacedDigit())
                                    .foregroundStyle(state.queue.held > 0 ? appearance.warnText : appearance.subtext)
                                    .lineLimit(1)
                                    .minimumScaleFactor(0.8)
                            }
                        }
                        .padding(7)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(
                            WidgetCardSurface(
                                cornerRadius: 10,
                                isFullColor: appearance.isFullColor,
                                fillColor: p.surface
                            )
                        )
                    }
                    .buttonStyle(.plain)

                    Spacer(minLength: 0)
                }
            }

            HStack(spacing: 6) {
                ForEach(WeftWidgetInputSource.allCases) { option in
                    let isSelected = option.rawValue == state.inputSource
                    Link(destination: option.startURL) {
                        HStack(spacing: 3) {
                            if isSelected && !appearance.isFullColor {
                                Circle()
                                    .fill(Color.primary)
                                    .frame(width: 4, height: 4)
                                    .widgetAccentable()
                            }
                            Text(option.chipLabel(appLanguage: state.appLanguage))
                        }
                        .font(.caption2.weight(isSelected ? .bold : .medium))
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 5)
                        .foregroundStyle(appearance.chipForeground(isSelected: isSelected))
                        .background(
                            WidgetSourceChipSurface(
                                cornerRadius: 7,
                                isFullColor: appearance.isFullColor,
                                isSelected: isSelected,
                                palette: p
                            )
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(option.chipLabel(appLanguage: state.appLanguage)), \(WeftWidgetText.startWithSourceHint(appLanguage: state.appLanguage))")
                }
            }
        }
        .containerBackground(appearance.containerBackground, for: .widget)
    }
}

// MARK: - 2) 처리 대기열 전용 위젯 뷰 (WeftQueueWidget)

struct WeftQueueWidgetEntryView: View {
    @Environment(\.widgetFamily) private var family
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.widgetRenderingMode) private var renderingMode
    let entry: WeftWidgetEntry

    var body: some View {
        let appearance = WidgetAppearance(
            palette: WidgetPalette.forScheme(colorScheme),
            renderingMode: renderingMode
        )
        switch family {
        case .systemMedium:
            MediumQueueWidgetView(state: entry.state, appearance: appearance)
        default:
            SmallQueueWidgetView(state: entry.state, appearance: appearance)
        }
    }
}

private struct SmallQueueWidgetView: View {
    let state: WeftWidgetState
    let appearance: WidgetAppearance

    var body: some View {
        let p = appearance.palette
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 5) {
                Image(systemName: "tray.full.fill")
                    .font(.subheadline)
                    .foregroundStyle(appearance.isFullColor ? (state.queue.held > 0 ? p.warn : p.mauve) : .primary)
                    .widgetAccentable(state.queue.hasPendingWork || state.queue.held > 0)
                Text(WeftWidgetText.queueTitle(appLanguage: state.appLanguage))
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(appearance.text)
                    .lineLimit(1)
                Spacer(minLength: 0)
                if let pct = state.queue.progressPct {
                    Text("\(pct)%")
                        .font(.caption.monospacedDigit().weight(.semibold))
                        .foregroundStyle(appearance.text)
                }
            }

            HStack(spacing: 4) {
                QueuePill(
                    label: WeftWidgetText.localized(ko: "진행", en: "Act", appLanguage: state.appLanguage),
                    count: state.queue.active,
                    tint: appearance.queueCountColor(count: state.queue.active, fullColorTint: p.mauve),
                    sub: appearance.subtext,
                    accentCount: state.queue.active > 0
                )
                QueuePill(
                    label: WeftWidgetText.localized(ko: "대기", en: "Q", appLanguage: state.appLanguage),
                    count: state.queue.queued,
                    tint: appearance.queueCountColor(count: state.queue.queued, fullColorTint: p.text),
                    sub: appearance.subtext,
                    accentCount: false
                )
                QueuePill(
                    label: WeftWidgetText.localized(ko: "보류", en: "Hold", appLanguage: state.appLanguage),
                    count: state.queue.held,
                    tint: appearance.queueCountColor(count: state.queue.held, fullColorTint: state.queue.held > 0 ? p.warn : p.subtext),
                    sub: appearance.subtext,
                    accentCount: state.queue.held > 0
                )
            }
            .padding(.vertical, 5)
            .padding(.horizontal, 4)
            .background(
                WidgetCardSurface(
                    cornerRadius: 8,
                    isFullColor: appearance.isFullColor,
                    fillColor: p.surface
                )
            )
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(WeftWidgetText.queueSummary(state.queue, appLanguage: state.appLanguage))

            if let pct = state.queue.progressPct {
                WidgetProgressBar(
                    value: Double(pct) / 100.0,
                    isFullColor: appearance.isFullColor,
                    trackColor: p.surface,
                    fillColor: state.queue.held > 0 ? p.warn : p.mauve
                )
            }

            Text(WeftWidgetText.etaSummary(state.queue, appLanguage: state.appLanguage))
                .font(.caption2.weight(.medium))
                .foregroundStyle(state.queue.hasPendingWork ? appearance.text : appearance.subtext)
                .lineLimit(1)
                .minimumScaleFactor(0.8)

            Spacer(minLength: 0)

            if state.queue.held > 0 {
                Label(WeftWidgetText.heldAlertLabel(state.queue.held, appLanguage: state.appLanguage), systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(appearance.warnText)
                    .lineLimit(1)
                    .minimumScaleFactor(0.75)
            } else {
                EgressBadge(
                    policy: state.egressPolicy,
                    symbolName: state.egressSymbolName,
                    color: appearance.egressColor(for: state),
                    isFullColor: appearance.isFullColor,
                    appLanguage: state.appLanguage
                )
            }
        }
        .widgetURL(WeftWidgetConstants.openQueueURL)
        .containerBackground(appearance.containerBackground, for: .widget)
    }
}

private struct MediumQueueWidgetView: View {
    let state: WeftWidgetState
    let appearance: WidgetAppearance

    var body: some View {
        let p = appearance.palette
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Image(systemName: "tray.full.fill")
                        .font(.title3)
                        .foregroundStyle(appearance.isFullColor ? (state.queue.held > 0 ? p.warn : p.mauve) : .primary)
                        .widgetAccentable(state.queue.hasPendingWork || state.queue.held > 0)
                    Text(WeftWidgetText.localized(ko: "처리 대기열", en: "Processing Queue", appLanguage: state.appLanguage))
                        .font(.headline)
                        .foregroundStyle(appearance.text)
                        .lineLimit(1)
                }

                EgressBadge(
                    policy: state.egressPolicy,
                    symbolName: state.egressSymbolName,
                    color: appearance.egressColor(for: state),
                    isFullColor: appearance.isFullColor,
                    appLanguage: state.appLanguage
                )

                if let pct = state.queue.progressPct {
                    VStack(alignment: .leading, spacing: 3) {
                        HStack {
                            Text(WeftWidgetText.localized(ko: "진행률", en: "Progress", appLanguage: state.appLanguage))
                                .font(.caption2)
                                .foregroundStyle(appearance.subtext)
                            Spacer()
                            Text("\(pct)%")
                                .font(.caption.monospacedDigit().weight(.semibold))
                                .foregroundStyle(appearance.text)
                        }
                        WidgetProgressBar(
                            value: Double(pct) / 100.0,
                            isFullColor: appearance.isFullColor,
                            trackColor: p.surface,
                            fillColor: state.queue.held > 0 ? p.warn : p.mauve
                        )
                    }
                } else {
                    WidgetProgressBar(
                        value: 0,
                        isFullColor: appearance.isFullColor,
                        trackColor: p.surface,
                        fillColor: p.subtext.opacity(0.4)
                    )
                    .accessibilityHidden(true)
                }

                Text(WeftWidgetText.etaSummary(state.queue, appLanguage: state.appLanguage))
                    .font(.caption.weight(.medium))
                    .foregroundStyle(state.queue.hasPendingWork ? appearance.text : appearance.subtext)
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)

                Spacer(minLength: 0)

                if state.queue.held > 0 {
                    Label(WeftWidgetText.heldAlertLabel(state.queue.held, appLanguage: state.appLanguage), systemImage: "exclamationmark.triangle.fill")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(appearance.warnText)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            WidgetVerticalDivider(color: appearance.dividerColor)

            VStack(spacing: 8) {
                HStack(spacing: 6) {
                    QueuePill(
                        label: WeftWidgetText.localized(ko: "진행", en: "Active", appLanguage: state.appLanguage),
                        count: state.queue.active,
                        tint: appearance.queueCountColor(count: state.queue.active, fullColorTint: p.mauve),
                        sub: appearance.subtext,
                        accentCount: state.queue.active > 0
                    )
                    QueuePill(
                        label: WeftWidgetText.localized(ko: "대기", en: "Queued", appLanguage: state.appLanguage),
                        count: state.queue.queued,
                        tint: appearance.queueCountColor(count: state.queue.queued, fullColorTint: p.text),
                        sub: appearance.subtext,
                        accentCount: false
                    )
                    QueuePill(
                        label: WeftWidgetText.localized(ko: "보류", en: "Held", appLanguage: state.appLanguage),
                        count: state.queue.held,
                        tint: appearance.queueCountColor(count: state.queue.held, fullColorTint: state.queue.held > 0 ? p.warn : p.subtext),
                        sub: appearance.subtext,
                        accentCount: state.queue.held > 0
                    )
                }
                .padding(.vertical, 10)
                .padding(.horizontal, 6)
                .background(
                    WidgetCardSurface(
                        cornerRadius: 10,
                        isFullColor: appearance.isFullColor,
                        fillColor: p.surface
                    )
                )
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(WeftWidgetText.queueSummary(state.queue, appLanguage: state.appLanguage))

                Spacer(minLength: 0)

                Link(destination: WeftWidgetConstants.openQueueURL) {
                    HStack(spacing: 4) {
                        Text(WeftWidgetText.openQueueLabel(appLanguage: state.appLanguage))
                        Image(systemName: "arrow.right")
                            .font(.caption2)
                            .widgetAccentable()
                    }
                    .font(.caption.weight(.semibold))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 7)
                    .foregroundStyle(appearance.buttonForeground(isRecording: false))
                    .background(
                        WidgetActionButtonSurface(
                            cornerRadius: 8,
                            isFullColor: appearance.isFullColor,
                            fillColor: p.mauve,
                            isRecording: false
                        )
                    )
                }
                .buttonStyle(.plain)
            }
            .frame(width: 126)
        }
        .widgetURL(WeftWidgetConstants.openQueueURL)
        .containerBackground(appearance.containerBackground, for: .widget)
    }
}

// MARK: - 3) 빠른 녹음 컴팩트 위젯 뷰 (WeftQuickRecordWidget)

struct WeftQuickRecordWidgetEntryView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.widgetRenderingMode) private var renderingMode
    let entry: WeftWidgetEntry

    var body: some View {
        let appearance = WidgetAppearance(
            palette: WidgetPalette.forScheme(colorScheme),
            renderingMode: renderingMode
        )
        let p = appearance.palette
        let state = entry.state

        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 4) {
                Image(systemName: state.statusSymbolName)
                    .font(.caption)
                    .foregroundStyle(appearance.statusColor(for: state))
                    .widgetAccentable(state.recording)
                Text(WeftWidgetText.inputSourceLabel(for: state.inputSource, appLanguage: state.appLanguage))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(appearance.text)
                    .lineLimit(1)
                Spacer(minLength: 0)
            }

            EgressBadge(
                policy: state.egressPolicy,
                symbolName: state.egressSymbolName,
                color: appearance.egressColor(for: state),
                isFullColor: appearance.isFullColor,
                appLanguage: state.appLanguage
            )

            Spacer(minLength: 0)

            Link(destination: WeftWidgetConstants.toggleRecordingURL) {
                VStack(spacing: 4) {
                    Image(systemName: state.recording ? "stop.fill" : "record.circle.fill")
                        .font(.title2)
                        .widgetAccentable()
                    Text(WeftWidgetText.toggleActionLabel(for: state))
                        .font(.caption.weight(.bold))
                        .lineLimit(1)
                    if state.recording {
                        Text(WeftWidgetText.formattedDuration(state.elapsedSeconds))
                            .font(.system(.caption2, design: .monospaced).weight(.semibold))
                            .lineLimit(1)
                    }
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, state.recording ? 8 : 12)
                .foregroundStyle(appearance.buttonForeground(isRecording: state.recording))
                .background(
                    WidgetActionButtonSurface(
                        cornerRadius: 12,
                        isFullColor: appearance.isFullColor,
                        fillColor: state.recording ? p.recording : p.mauve,
                        isRecording: state.recording
                    )
                )
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(WeftWidgetText.recordingLabel(for: state)), \(WeftWidgetText.inputSourceLabel(for: state.inputSource, appLanguage: state.appLanguage)), \(WeftWidgetText.egressLabel(for: state.egressPolicy, appLanguage: state.appLanguage)), \(WeftWidgetText.toggleActionLabel(for: state))")
        }
        .widgetURL(WeftWidgetConstants.toggleRecordingURL)
        .containerBackground(appearance.containerBackground, for: .widget)
    }
}

private struct EgressBadge: View {
    let policy: String
    let symbolName: String
    let color: Color
    let isFullColor: Bool
    let appLanguage: String?

    var body: some View {
        let shape = Capsule()
        HStack(spacing: 4) {
            Image(systemName: symbolName)
                .widgetAccentable(policy != "standard")
            Text(WeftWidgetText.egressLabel(for: policy, appLanguage: appLanguage))
        }
        .font(.caption2.weight(.medium))
        .lineLimit(1)
        .padding(.horizontal, 7)
        .padding(.vertical, 3)
        .foregroundStyle(color)
        .background(
            Group {
                if isFullColor {
                    shape.fill(color.opacity(0.16))
                } else {
                    shape
                        .fill(Color.clear)
                        .overlay(
                            shape.strokeBorder(
                                Color.primary.opacity(policy == "standard" ? 0.30 : 0.55),
                                lineWidth: 0.75
                            )
                        )
                }
            }
        )
    }
}

private struct QueuePill: View {
    let label: String
    let count: Int
    let tint: Color
    let sub: Color
    let accentCount: Bool

    var body: some View {
        VStack(spacing: 1) {
            Text("\(count)")
                .font(.caption.monospacedDigit().weight(.semibold))
                .foregroundStyle(tint)
                .widgetAccentable(accentCount)
            Text(label)
                .font(.system(size: 9))
                .foregroundStyle(sub)
        }
        .frame(maxWidth: .infinity)
    }
}

// MARK: - Widget & Bundle

struct WeftStatusWidget: Widget {
    let kind: String = WeftWidgetConstants.statusWidgetKind

    var body: some WidgetConfiguration {
        StaticConfiguration(
            kind: kind,
            provider: WeftWidgetTimelineProvider(previewState: .previewRecording)
        ) { entry in
            WeftStatusWidgetEntryView(entry: entry)
        }
        .configurationDisplayName(WeftWidgetText.statusDisplayName)
        .description(WeftWidgetText.statusDescription)
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

struct WeftQueueWidget: Widget {
    let kind: String = WeftWidgetConstants.queueWidgetKind

    var body: some WidgetConfiguration {
        StaticConfiguration(
            kind: kind,
            provider: WeftWidgetTimelineProvider(previewState: .previewQueue)
        ) { entry in
            WeftQueueWidgetEntryView(entry: entry)
        }
        .configurationDisplayName(WeftWidgetText.queueDisplayName)
        .description(WeftWidgetText.queueDescription)
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

struct WeftQuickRecordWidget: Widget {
    let kind: String = WeftWidgetConstants.quickRecordWidgetKind

    var body: some WidgetConfiguration {
        StaticConfiguration(
            kind: kind,
            provider: WeftWidgetTimelineProvider(previewState: .previewRecording)
        ) { entry in
            WeftQuickRecordWidgetEntryView(entry: entry)
        }
        .configurationDisplayName(WeftWidgetText.quickRecordDisplayName)
        .description(WeftWidgetText.quickRecordDescription)
        .supportedFamilies([.systemSmall])
    }
}

@main
struct WeftWidgetBundle: WidgetBundle {
    var body: some Widget {
        WeftStatusWidget()
        WeftQueueWidget()
        WeftQuickRecordWidget()
    }
}
