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

    /// 앱 갱신이 실패했을 때의 안전망 재조회 주기(30분)
    static let refreshIntervalSeconds: TimeInterval = 30 * 60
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
    let queue: QueueCounts

    enum CodingKeys: String, CodingKey {
        case recording
        case paused
        case elapsedSeconds = "elapsed_seconds"
        case egressPolicy = "egress_policy"
        case inputSource = "input_source"
        case queue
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
    static func load() -> WeftWidgetState {
        guard
            let containerURL = FileManager.default.containerURL(
                forSecurityApplicationGroupIdentifier: WeftWidgetConstants.appGroupID
            )
        else {
            return .idle
        }
        let stateURL = containerURL.appendingPathComponent(WeftWidgetConstants.stateFileName)
        guard let data = try? Data(contentsOf: stateURL) else {
            return .idle
        }
        let decoder = JSONDecoder()
        return (try? decoder.decode(WeftWidgetState.self, from: data)) ?? .idle
    }
}

// MARK: - 표시 문자열 매핑

private enum WeftWidgetText {
    private static var isKorean: Bool {
        Locale.current.language.languageCode?.identifier == "ko"
    }

    static func localized(ko: String, en: String) -> String {
        isKorean ? ko : en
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
            return localized(ko: "일시 중지", en: "Paused")
        }
        if state.recording {
            return localized(ko: "녹음 중", en: "Recording")
        }
        return localized(ko: "대기 중", en: "Idle")
    }

    static func toggleActionLabel(for state: WeftWidgetState) -> String {
        state.recording
            ? localized(ko: "녹음 종료", en: "Stop")
            : localized(ko: "녹음 시작", en: "Record")
    }

    static func egressLabel(for rawValue: String) -> String {
        switch rawValue {
        case "standard":
            return localized(ko: "표준", en: "Standard")
        case "private_only":
            return localized(ko: "사설망·로컬 전용", en: "Private/Local")
        case "device_only":
            return localized(ko: "기기 내 완결", en: "Device Only")
        default:
            // 알 수 없는 정책 값을 표준(외부 허용)으로 오인 표시하지 않는다.
            return localized(ko: "정책 확인 필요", en: "Policy Unknown")
        }
    }

    static func inputSourceLabel(for rawValue: String) -> String {
        switch rawValue {
        case "mic":
            return localized(ko: "마이크", en: "Mic")
        case "system":
            return localized(ko: "시스템 소리", en: "System")
        case "mic_and_system":
            return localized(ko: "마이크+시스템", en: "Mic + System")
        case "omi_ble":
            return localized(ko: "Omi", en: "Omi")
        default:
            return localized(ko: "입력 확인", en: "Input")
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

    static var queueTitle: String {
        localized(ko: "대기열", en: "Queue")
    }

    static func queueSummary(_ queue: WeftWidgetState.QueueCounts) -> String {
        localized(
            ko: "진행 \(queue.active) · 대기 \(queue.queued) · 보류 \(queue.held)",
            en: "Active \(queue.active) · Queued \(queue.queued) · Held \(queue.held)"
        )
    }
}

// MARK: - 시맨틱 스타일

private extension WeftWidgetState {
    var statusColor: Color {
        if recording && paused {
            return .orange
        }
        if recording {
            return .red
        }
        return .secondary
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

    var egressColor: Color {
        switch egressPolicy {
        case "device_only":
            return .green
        case "private_only":
            return .blue
        case "standard":
            return .secondary
        default:
            return .orange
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
        let entry = WeftWidgetEntry(date: now, state: WeftWidgetStateLoader.load())
        let nextRefresh = now.addingTimeInterval(WeftWidgetConstants.refreshIntervalSeconds)
        completion(Timeline(entries: [entry], policy: .after(nextRefresh)))
    }
}

// MARK: - 위젯 뷰

struct WeftWidgetEntryView: View {
    @Environment(\.widgetFamily) private var family
    let entry: WeftWidgetEntry

    var body: some View {
        switch family {
        case .systemMedium:
            MediumWidgetView(state: entry.state)
        default:
            SmallWidgetView(state: entry.state)
        }
    }
}

private struct SmallWidgetView: View {
    let state: WeftWidgetState

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: state.statusSymbolName)
                    .font(.title3)
                    .foregroundStyle(state.statusColor)
                Text(WeftWidgetText.recordingLabel(for: state))
                    .font(.headline)
                    .lineLimit(1)
            }

            if state.recording {
                Text(WeftWidgetText.formattedDuration(state.elapsedSeconds))
                    .font(.system(.title3, design: .monospaced).weight(.semibold))
                    .foregroundStyle(.primary)
            } else {
                Text(WeftWidgetText.inputSourceLabel(for: state.inputSource))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }

            Spacer(minLength: 0)

            EgressBadge(policy: state.egressPolicy, symbolName: state.egressSymbolName, color: state.egressColor)

            Link(destination: WeftWidgetConstants.toggleRecordingURL) {
                HStack(spacing: 4) {
                    Image(systemName: state.recording ? "stop.fill" : "record.circle")
                    Text(WeftWidgetText.toggleActionLabel(for: state))
                }
                .font(.caption.weight(.semibold))
                .frame(maxWidth: .infinity)
                .padding(.vertical, 6)
                .background(state.recording ? Color.red.opacity(0.16) : Color.accentColor.opacity(0.16))
                .foregroundStyle(state.recording ? Color.red : Color.accentColor)
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(WeftWidgetText.recordingLabel(for: state)), \(WeftWidgetText.toggleActionLabel(for: state))")
        }
        .widgetURL(WeftWidgetConstants.toggleRecordingURL)
        .containerBackground(.fill.tertiary, for: .widget)
    }
}

private struct MediumWidgetView: View {
    let state: WeftWidgetState

    var body: some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 6) {
                    Image(systemName: state.statusSymbolName)
                        .font(.title2)
                        .foregroundStyle(state.statusColor)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(WeftWidgetText.recordingLabel(for: state))
                            .font(.headline)
                            .lineLimit(1)
                        Text(WeftWidgetText.inputSourceLabel(for: state.inputSource))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                }

                Text(WeftWidgetText.formattedDuration(state.elapsedSeconds))
                    .font(.system(.title2, design: .monospaced).weight(.semibold))
                    .foregroundStyle(state.recording ? .primary : .secondary)

                Spacer(minLength: 0)

                Link(destination: WeftWidgetConstants.toggleRecordingURL) {
                    Label(
                        WeftWidgetText.toggleActionLabel(for: state),
                        systemImage: state.recording ? "stop.fill" : "record.circle"
                    )
                    .font(.caption.weight(.semibold))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 6)
                    .background(state.recording ? Color.red.opacity(0.16) : Color.accentColor.opacity(0.16))
                    .foregroundStyle(state.recording ? Color.red : Color.accentColor)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(WeftWidgetText.recordingLabel(for: state)), \(WeftWidgetText.toggleActionLabel(for: state))")
            }

            Divider()

            VStack(alignment: .leading, spacing: 8) {
                EgressBadge(policy: state.egressPolicy, symbolName: state.egressSymbolName, color: state.egressColor)

                Link(destination: WeftWidgetConstants.openQueueURL) {
                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Label(WeftWidgetText.queueTitle, systemImage: "tray.full")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.primary)
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(.caption2)
                                .foregroundStyle(.tertiary)
                        }
                        HStack(spacing: 8) {
                            QueuePill(label: WeftWidgetText.localized(ko: "진행", en: "Act"), count: state.queue.active, tint: .blue)
                            QueuePill(label: WeftWidgetText.localized(ko: "대기", en: "Q"), count: state.queue.queued, tint: .secondary)
                            QueuePill(label: WeftWidgetText.localized(ko: "보류", en: "Hold"), count: state.queue.held, tint: state.queue.held > 0 ? .orange : .secondary)
                        }
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel(WeftWidgetText.queueSummary(state.queue))
                    }
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.primary.opacity(0.05))
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)

                Spacer(minLength: 0)
            }
        }
        .containerBackground(.fill.tertiary, for: .widget)
    }
}

private struct EgressBadge: View {
    let policy: String
    let symbolName: String
    let color: Color

    var body: some View {
        Label(WeftWidgetText.egressLabel(for: policy), systemImage: symbolName)
            .font(.caption2.weight(.medium))
            .lineLimit(1)
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(color.opacity(0.14))
            .foregroundStyle(color)
            .clipShape(Capsule())
    }
}

private struct QueuePill: View {
    let label: String
    let count: Int
    let tint: Color

    var body: some View {
        VStack(spacing: 1) {
            Text("\(count)")
                .font(.caption.monospacedDigit().weight(.semibold))
                .foregroundStyle(tint)
            Text(label)
                .font(.system(size: 9))
                .foregroundStyle(.secondary)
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
