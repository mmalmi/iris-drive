import Foundation

enum DrivePage: String, Codable {
    case drive, devices, shares, backups, settings

    var symbol: String {
        switch self {
        case .drive: "folder.fill"
        case .devices: "desktopcomputer"
        case .shares: "person.2.fill"
        case .backups: "externaldrive.fill"
        case .settings: "gearshape.fill"
        }
    }
}

struct DriveDestination: Codable, Equatable, Identifiable {
    let id: DrivePage
    let title: String
    let summary: String
    let badge: Int

    #if DEBUG
    static func preview(drive: String, online: String, approvals: Int, shares: String) -> [Self] {
        [
            .init(id: .drive, title: "My Drive", summary: drive, badge: 0),
            .init(id: .devices, title: "Devices", summary: online, badge: approvals),
            .init(id: .shares, title: "Shares", summary: shares, badge: 0),
            .init(id: .backups, title: "Backups", summary: "2 active destinations", badge: 0),
            .init(id: .settings, title: "Settings", summary: "", badge: 0)
        ]
    }
    #endif
}

struct DriveShareRow: Codable, Equatable {
    let summary: String
    let notice: String
    let open: String?
    let add: String?
    let remove: String?
    let repair: String?
    let exit: String
}

#if os(macOS)
// The desktop shell receives Foundation JSON objects from the native bridge.
extension Decodable {
    static func fromDriveJSON(_ value: Any?) -> Self? {
        guard let value, let data = try? JSONSerialization.data(withJSONObject: value) else { return nil }
        return try? JSONDecoder().decode(Self.self, from: data)
    }
}
#endif
