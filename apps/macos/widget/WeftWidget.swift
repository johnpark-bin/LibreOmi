import Darwin
import Foundation
import SwiftUI
import WidgetKit

// MARK: - 상수

private enum WeftWidgetConstants {
    static let appGroupID = "group.org.weft.app"
    static let stateFileName = "widget_state.json"
    static let widgetKind = "org.weft.app.widget.status"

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

        static let empty = QueueCounts(active: 0, queued: 0, held: 0)

        var total: Int { active + queued + held }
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
        queue: QueueCounts(active: 1, queued: 2, held: 0)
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

    static var widgetDisplayName: String {
        localized(ko: "Weft 녹음 상태", en: "Weft Recording Status")
    }

    static var widgetDescription: String {
        localized(
            ko: "녹음 상태, 전송 정책, 처리 대기열 건수를 표시합니다. 전사·제목·요약·일정은 노출하지 않습니다.",
            en: "Shows recording state, egress policy, and queue counts without exposing transcripts, titles, summaries, or calendar events."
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
    func placeholder(in context: Context) -> WeftWidgetEntry {
        WeftWidgetEntry(date: .now, state: .idle)
    }

    func getSnapshot(in context: Context, completion: @escaping (WeftWidgetEntry) -> Void) {
        let state = context.isPreview ? WeftWidgetState.previewRecording : WeftWidgetStateLoader.load()
        completion(WeftWidgetEntry(date: .now, state: state))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<WeftWidgetEntry>) -> Void) {
        let now = Date()
        let state = WeftWidgetStateLoader.load()
        let entry = WeftWidgetEntry(date: now, state: state)
        let interval = state.recording
            ? WeftWidgetConstants.recordingRefreshIntervalSeconds
            : WeftWidgetConstants.idleRefreshIntervalSeconds
        let nextRefresh = now.addingTimeInterval(interval)
        completion(Timeline(entries: [entry], policy: .after(nextRefresh)))
    }
}

// MARK: - 위젯 뷰

struct WeftWidgetEntryView: View {
    @Environment(\.widgetFamily) private var family
    @Environment(\.colorScheme) private var colorScheme
    let entry: WeftWidgetEntry

    var body: some View {
        let p = WidgetPalette.forScheme(colorScheme)
        switch family {
        case .systemMedium:
            MediumWidgetView(state: entry.state, p: p)
        default:
            SmallWidgetView(state: entry.state, p: p)
        }
    }
}

private struct SmallWidgetView: View {
    let state: WeftWidgetState
    let p: WidgetPalette

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                Image(systemName: state.statusSymbolName)
                    .font(.title3)
                    .foregroundStyle(state.statusColor(in: p))
                Text(WeftWidgetText.recordingLabel(for: state))
                    .font(.headline)
                    .foregroundStyle(p.text)
                    .lineLimit(1)
            }

            Text(WeftWidgetText.inputSourceLabel(for: state.inputSource, appLanguage: state.appLanguage))
                .font(.caption)
                .foregroundStyle(p.subtext)
                .lineLimit(1)

            if state.recording {
                Text(WeftWidgetText.formattedDuration(state.elapsedSeconds))
                    .font(.system(.callout, design: .monospaced).weight(.semibold))
                    .foregroundStyle(p.text)
                    .lineLimit(1)
            }

            Spacer(minLength: 0)

            EgressBadge(policy: state.egressPolicy, symbolName: state.egressSymbolName, color: state.egressColor(in: p), appLanguage: state.appLanguage)

            Link(destination: WeftWidgetConstants.toggleRecordingURL) {
                HStack(spacing: 4) {
                    Image(systemName: state.recording ? "stop.fill" : "record.circle")
                    Text(WeftWidgetText.toggleActionLabel(for: state))
                }
                .font(.caption.weight(.semibold))
                .frame(maxWidth: .infinity)
                .padding(.vertical, 6)
                .background(state.recording ? p.recording : p.mauve)
                .foregroundStyle(state.recording ? Color.white : p.onMauve)
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(WeftWidgetText.recordingLabel(for: state)), \(WeftWidgetText.inputSourceLabel(for: state.inputSource, appLanguage: state.appLanguage)), \(WeftWidgetText.toggleActionLabel(for: state))")
        }
        .widgetURL(WeftWidgetConstants.toggleRecordingURL)
        .containerBackground(p.base, for: .widget)
    }
}

private struct MediumWidgetView: View {
    let state: WeftWidgetState
    let p: WidgetPalette

    var body: some View {
        VStack(spacing: 8) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 6) {
                        Image(systemName: state.statusSymbolName)
                            .font(.title3)
                            .foregroundStyle(state.statusColor(in: p))
                        VStack(alignment: .leading, spacing: 1) {
                            Text(WeftWidgetText.recordingLabel(for: state))
                                .font(.headline)
                                .foregroundStyle(p.text)
                                .lineLimit(1)
                            Text(WeftWidgetText.inputSourceLabel(for: state.inputSource, appLanguage: state.appLanguage))
                                .font(.caption2)
                                .foregroundStyle(p.subtext)
                                .lineLimit(1)
                        }
                    }

                    Text(WeftWidgetText.formattedDuration(state.elapsedSeconds))
                        .font(.system(.title3, design: .monospaced).weight(.semibold))
                        .foregroundStyle(state.recording ? p.text : p.subtext)
                        .lineLimit(1)

                    Spacer(minLength: 0)

                    Link(destination: WeftWidgetConstants.toggleRecordingURL) {
                        Label(
                            WeftWidgetText.toggleActionLabel(for: state),
                            systemImage: state.recording ? "stop.fill" : "record.circle"
                        )
                        .font(.caption.weight(.semibold))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 5)
                        .background(state.recording ? p.recording : p.mauve)
                        .foregroundStyle(state.recording ? Color.white : p.onMauve)
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(WeftWidgetText.recordingLabel(for: state)), \(WeftWidgetText.toggleActionLabel(for: state))")
                }

                Divider()

                VStack(alignment: .leading, spacing: 6) {
                    EgressBadge(policy: state.egressPolicy, symbolName: state.egressSymbolName, color: state.egressColor(in: p), appLanguage: state.appLanguage)

                    Link(destination: WeftWidgetConstants.openQueueURL) {
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Label(WeftWidgetText.queueTitle(appLanguage: state.appLanguage), systemImage: "tray.full")
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(p.text)
                                Spacer()
                                Image(systemName: "chevron.right")
                                    .font(.caption2)
                                    .foregroundStyle(p.subtext)
                            }
                            HStack(spacing: 6) {
                                QueuePill(label: WeftWidgetText.localized(ko: "진행", en: "Act", appLanguage: state.appLanguage), count: state.queue.active, tint: p.mauve, sub: p.subtext)
                                QueuePill(label: WeftWidgetText.localized(ko: "대기", en: "Q", appLanguage: state.appLanguage), count: state.queue.queued, tint: p.subtext, sub: p.subtext)
                                QueuePill(label: WeftWidgetText.localized(ko: "보류", en: "Hold", appLanguage: state.appLanguage), count: state.queue.held, tint: state.queue.held > 0 ? p.warn : p.subtext, sub: p.subtext)
                            }
                            .accessibilityElement(children: .ignore)
                            .accessibilityLabel(WeftWidgetText.queueSummary(state.queue, appLanguage: state.appLanguage))
                        }
                        .padding(7)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(p.surface)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)

                    Spacer(minLength: 0)
                }
            }

            HStack(spacing: 6) {
                ForEach(WeftWidgetInputSource.allCases) { option in
                    let isSelected = option.rawValue == state.inputSource
                    Link(destination: option.startURL) {
                        Text(option.chipLabel(appLanguage: state.appLanguage))
                            .font(.caption2.weight(.semibold))
                            .lineLimit(1)
                            .minimumScaleFactor(0.8)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 5)
                            .background(isSelected ? p.mauve : p.surface)
                            .foregroundStyle(isSelected ? p.onMauve : p.subtext)
                            .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(option.chipLabel(appLanguage: state.appLanguage)), \(WeftWidgetText.startWithSourceHint(appLanguage: state.appLanguage))")
                }
            }
        }
        .containerBackground(p.base, for: .widget)
    }
}

private struct EgressBadge: View {
    let policy: String
    let symbolName: String
    let color: Color
    let appLanguage: String?

    var body: some View {
        Label(WeftWidgetText.egressLabel(for: policy, appLanguage: appLanguage), systemImage: symbolName)
            .font(.caption2.weight(.medium))
            .lineLimit(1)
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(color.opacity(0.16))
            .foregroundStyle(color)
            .clipShape(Capsule())
    }
}

private struct QueuePill: View {
    let label: String
    let count: Int
    let tint: Color
    let sub: Color

    var body: some View {
        VStack(spacing: 1) {
            Text("\(count)")
                .font(.caption.monospacedDigit().weight(.semibold))
                .foregroundStyle(tint)
            Text(label)
                .font(.system(size: 9))
                .foregroundStyle(sub)
        }
        .frame(maxWidth: .infinity)
    }
}

// MARK: - Widget & Bundle

struct WeftWidget: Widget {
    let kind: String = WeftWidgetConstants.widgetKind

    var body: some WidgetConfiguration {
        StaticConfiguration(kind: kind, provider: WeftWidgetTimelineProvider()) { entry in
            WeftWidgetEntryView(entry: entry)
        }
        .configurationDisplayName(WeftWidgetText.widgetDisplayName)
        .description(WeftWidgetText.widgetDescription)
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

@main
struct WeftWidgetBundle: WidgetBundle {
    var body: some Widget {
        WeftWidget()
    }
}
