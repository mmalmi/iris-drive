import BackgroundTasks
import SwiftUI

@main
struct IrisDriveIOSApp: App {
    @StateObject private var model = IrisDriveMobileModel()
    @StateObject private var transfers = IrisDriveFileTransfers()
    @Environment(\.scenePhase) private var scenePhase

    init() {
        BGTaskScheduler.shared.register(forTaskWithIdentifier: IrisDriveShareUpload.taskIdentifier, using: nil) { task in
            let upload = IrisDriveShareUpload()
            task.expirationHandler = { upload.cancel() }
            DispatchQueue.global(qos: .utility).async {
                let directory = IrisDriveSharedContainer.baseDirectory.path
                if upload.publish(in: directory, allowNetwork: false) == .pending {
                    // Schedule the next opportunity before working. iOS may suspend this one.
                    do { try IrisDriveShareUpload.schedule() }
                    catch { NSLog("Iris Drive could not reschedule its shared upload: %@", error.localizedDescription) }
                }
                let result = upload.publish(in: directory)
                task.setTaskCompleted(success: result == .complete || result == .paused)
            }
        }
    }

    private var publication: IrisDriveFileTransfers.Publication {
        .init(active: scenePhase == .active && model.isSetupComplete, profile: model.localProfileId,
              enabled: model.syncRunning, cellular: model.syncOverCellular,
              connection: transfers.connection, revision: transfers.revision)
    }

    var body: some Scene {
        WindowGroup {
            IrisDriveRootView(model: model)
                .onAppear {
                    model.ensureFileProviderDomainIfProfileExists()
                    model.handleDebugLaunchEnvironment()
                    model.refreshAfterStartup()
                    model.updateGatewayScenePhase(scenePhase)
                    model.reconcileForegroundWork(isActive: scenePhase == .active)
                    model.scheduleBackgroundSyncIfNeeded()
                }
                .onChange(of: scenePhase) { _, phase in
                    model.updateGatewayScenePhase(phase)
                    model.reconcileForegroundWork(isActive: phase == .active)
                }
                .environmentObject(transfers)
                .onChange(of: publication.active, initial: true) { _, active in
                    transfers.monitorConnection(active)
                }
                .onChange(of: model.localProfileId) { _, _ in transfers.profileChanged() }
                .task(id: publication) {
                    await transfers.publish(publication, in: model.sharedContainerPath)
                }
                .onOpenURL { url in
                    model.handle(url: url)
                }
                .onContinueUserActivity(NSUserActivityTypeBrowsingWeb) { activity in
                    if let url = activity.webpageURL {
                        model.handle(url: url)
                    }
                }
        }
        .backgroundTask(.appRefresh(IrisDriveBackgroundSyncTask.identifier)) {
            await model.performBackgroundSyncTask()
        }
    }
}
