import Network
import SwiftUI

@MainActor
final class IrisDriveFileTransfers: ObservableObject {
    enum Connection { case unknown, offline, cellular, online }
    struct Publication: Equatable {
        var active: Bool
        var profile: String
        var enabled: Bool
        var cellular: Bool
        var connection: Connection
        var revision: Int
    }

    @Published private(set) var connection = Connection.unknown
    @Published private(set) var revision = 0
    @Published private(set) var saving: String?
    @Published private(set) var syncing = false
    @Published private(set) var status = ""
    @Published var saveError: String?
    private var saveID: UUID?
    private var monitor: NWPathMonitor?

    func monitorConnection(_ active: Bool) {
        monitor?.cancel()
        monitor = nil
        connection = .unknown
        guard active else { return }
        let monitor = NWPathMonitor()
        self.monitor = monitor
        monitor.pathUpdateHandler = { [weak self, weak monitor] path in
            let connection: Connection = path.status != .satisfied ? .offline
                : path.usesInterfaceType(.cellular) ? .cellular : .online
            Task { @MainActor in
                guard let self, let monitor, monitor === self.monitor else { return }
                self.connection = connection
            }
        }
        monitor.start(queue: DispatchQueue(label: "drive.browser.connection"))
    }

    func profileChanged() {
        saveID = nil
        saving = nil
        saveError = nil
        status = ""
        syncing = false
    }

    func add(to folder: DriveBrowserFolder, name: String, source: URL?, model: IrisDriveMobileModel) {
        guard saving == nil else { return }
        let id = UUID()
        saveID = id
        saving = source == nil ? "Creating folder…" : "Saving \(name)…"
        saveError = nil
        Task {
            defer { if saveID == id { saving = nil } }
            do {
                _ = try await Task.detached(priority: .userInitiated) {
                    try folder.add(name: name, source: source)
                }.value
                do { try IrisDriveShareUpload.schedule() }
                catch { NSLog("Could not schedule Drive upload: %@", error.localizedDescription) }
                guard saveID == id, model.localProfileId == folder.profile else { return }
                status = "Saved on this device"
                revision += 1
            } catch {
                if saveID == id, model.localProfileId == folder.profile { saveError = error.localizedDescription }
            }
        }
    }

    /// The foreground app and the background task share the durable Rust queue. Ask
    /// the queue again when the connection, profile, sync policy or local root changes.
    func publish(_ request: Publication, in directory: String) async {
        syncing = false
        status = ""
        guard request.active, !request.profile.isEmpty else { return }
        let upload = IrisDriveShareUpload()
        let current = await Task.detached(priority: .utility) {
            upload.publish(in: directory, allowNetwork: false)
        }.value
        guard !Task.isCancelled, current != .complete else { return }
        guard request.enabled, current != .paused else {
            status = "Saved on this device · Sync paused"
            return
        }
        guard request.connection != .offline && request.connection != .unknown else {
            status = "Saved on this device · Waiting for a connection"
            return
        }
        guard request.cellular || request.connection != .cellular else {
            status = "Saved on this device · Waiting for Wi-Fi"
            return
        }
        syncing = true
        let result = await withTaskCancellationHandler {
            await Task.detached(priority: .utility) { upload.publish(in: directory) }.value
        } onCancel: { upload.cancel() }
        guard !Task.isCancelled else { return }
        syncing = false
        switch result {
        case .complete: status = ""
        case .pending: status = "Saved on this device · Waiting to sync"
        case .paused: status = "Saved on this device · Sync paused"
        case .waitingForWiFi: status = "Saved on this device · Waiting for Wi-Fi"
        }
    }
}
