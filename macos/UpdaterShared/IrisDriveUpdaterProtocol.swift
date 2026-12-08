import Foundation

let irisDriveUpdaterXPCServiceName = "to.iris.drive.macos.Updater"

let irisDriveUpdaterResultOK: Int32 = 0
let irisDriveUpdaterResultDamaged: Int32 = 1
let irisDriveUpdaterResultNoPermission: Int32 = 2
let irisDriveUpdaterResultFailed: Int32 = 3

@objc(IrisDriveUpdaterXPCProtocol)
protocol IrisDriveUpdaterXPCProtocol {
    func installUpdate(
        archiveHandle: FileHandle,
        configDir: String,
        previousTeam: String,
        skipOpen: Bool,
        reply: @escaping (Int32, String) -> Void
    )
}
