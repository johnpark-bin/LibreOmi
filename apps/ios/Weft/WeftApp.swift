import SwiftUI

/// 코어가 iOS에 링크되고 열리는 것까지만 확인하는 셸. 기능은 Android를 마친 뒤에 넣는다.
@main
struct WeftApp: App {
    private let status = Self.openCore()

    var body: some Scene {
        WindowGroup {
            VStack(spacing: 8) {
                Text(verbatim: "Weft").font(.title)
                Text(verbatim: status).font(.footnote).foregroundStyle(.secondary)
            }
        }
    }

    private static func openCore() -> String {
        do {
            let folder = URL.applicationSupportDirectory.appending(path: "core")
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            let platform = Unavailable()
            let core = try Core.open(
                dir: folder.path, secrets: platform, vault: platform, onDevice: platform,
                listener: platform, log: platform)
            defer { core.shutdown() }
            return "core \(coreVersion()) · \(try core.conversations(query: "", limit: 100, offset: 0).count)"
        } catch {
            return error.localizedDescription
        }
    }
}

/// iOS에서 아직 만들지 않은 플랫폼 기능.
private final class Unavailable: SecretStore, VaultFolder, OnDevice, EventListener, LogSink {
    func get(key: String) throws -> String? { nil }
    func set(key: String, value: String) throws { throw PlatformFailure.Failed(reason: "not implemented") }

    func read(path: String) throws -> Data? { nil }
    func write(path: String, bytes: Data) throws { throw PlatformFailure.AccessLost(reason: "not implemented") }
    func delete(path: String) throws {}

    func openStt(model: String, language: String, sink: SttSinkHandle, diarizeLive: Bool) throws -> SttStream {
        throw InferenceFailure.ModelMissing
    }
    func complete(model: String, request: LocalLlmRequest, cancel: CancelHandle) throws -> LocalLlmReply {
        throw InferenceFailure.ModelMissing
    }
    func maxInputChars(model: String) -> UInt32 { 4_000 }
    func hasLlm(model: String) -> Bool { false }

    func onEvent(event: Event) {}
    func log(level: LogLevel, message: String) {}
}
