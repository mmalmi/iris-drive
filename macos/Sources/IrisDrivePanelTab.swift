import Foundation

extension DrivePage {
    static var initialScreenshotSelection: DrivePage {
        guard IrisDriveScreenshotFixtures.enabled else {
            return .drive
        }
        switch IrisDriveScreenshotFixtures.tabArgument {
        case "device", "devices", "peers":
            return .devices
        case "share", "shares", "share-link", "share-people", "share-new", "share-join":
            return .shares
        case "backup", "backups", "file-server", "file-servers", "server", "servers":
            return .backups
        case "setting", "settings":
            return .settings
        default:
            return .drive
        }
    }
}
