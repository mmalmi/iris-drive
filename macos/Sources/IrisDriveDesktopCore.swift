import Foundation

@_silgen_name("iris_drive_adopt_previous_app_data_json")
private func irisDriveAdoptPreviousAppDataJson(_ from: UnsafePointer<CChar>, _ to: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_mirror_json")
private func irisDriveMirrorJson(_ dir: UnsafePointer<CChar>, _ request: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_install_rustls_crypto_provider")
private func irisDriveInstallRustlsCryptoProvider()

@_silgen_name("iris_drive_app_new")
private func irisDriveAppNew(
    _ dataDir: UnsafePointer<CChar>,
    _ appVersion: UnsafePointer<CChar>
) -> UnsafeMutableRawPointer?

@_silgen_name("iris_drive_app_free")
private func irisDriveAppFree(_ handle: UnsafeMutableRawPointer?)

@_silgen_name("iris_drive_app_state_json")
private func irisDriveAppStateJson(_ handle: UnsafeMutableRawPointer?) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_app_refresh_json")
private func irisDriveAppRefreshJson(_ handle: UnsafeMutableRawPointer?) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_app_dispatch_json")
private func irisDriveAppDispatchJson(
    _ handle: UnsafeMutableRawPointer?,
    _ actionJson: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_validate_link_input_json")
private func irisDriveValidateLinkInputJson(_ text: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_validate_device_invite_input_json")
private func irisDriveValidateDeviceInviteInputJson(_ text: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_validate_device_approval_input_json")
private func irisDriveValidateDeviceApprovalInputJson(_ text: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_classify_link_input_json")
private func irisDriveClassifyLinkInputJson(_ text: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_export_recovery_secret_json")
private func irisDriveExportRecoverySecretJson(_ dataDir: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_generate_recovery_key_json")
private func irisDriveGenerateRecoveryKeyJson() -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_recovery_pubkey_for_phrase_json")
private func irisDriveRecoveryPubkeyForPhraseJson(_ recoveryPhrase: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_link_for_cid_json")
private func irisDriveLinkForCidJson(_ rootCid: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_update_check_json")
private func irisDriveUpdateCheckJson(
    _ dataDir: UnsafePointer<CChar>,
    _ currentVersion: UnsafePointer<CChar>,
    _ mode: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

typealias IrisDriveMacosUpdateInstallerFn = @convention(c) (
    UnsafePointer<CChar>?,
    UnsafePointer<CChar>?,
    UnsafePointer<CChar>?,
    Bool,
    UnsafeMutablePointer<CChar>?,
    Int
) -> Int32

@_silgen_name("iris_drive_desktop_update_json")
private func irisDriveDesktopUpdateJson(
    _ action: UnsafePointer<CChar>?,
    _ requestJson: UnsafePointer<CChar>?
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_macos_register_update_installer")
private func irisDriveMacosRegisterUpdateInstaller(
    _ installer: IrisDriveMacosUpdateInstallerFn?
)

@_silgen_name("iris_drive_provider_list_json")
private func irisDriveProviderListJson(_ dataDir: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_mkdir_json")
private func irisDriveProviderMkdirJson(
    _ dataDir: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_search_share_people_json")
private func irisDriveSearchSharePeopleJson(
    _ dataDir: UnsafePointer<CChar>,
    _ query: UnsafePointer<CChar>,
    _ limit: UInt32
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_string_free")
private func irisDriveStringFree(_ value: UnsafeMutablePointer<CChar>?)

struct IrisDriveShareSearchContact: Decodable, Identifiable, Equatable {
    let pubkey: String
    let npub: String
    let displayName: String
    let nip05: String?
    let followDistance: UInt32?
    let followedByFriends: Int

    var id: String { pubkey }

    var subtitle: String {
        if followDistance == 1 {
            return "You follow them"
        }
        if followedByFriends > 0 {
            return followedByFriends == 1
                ? "Followed by 1 friend"
                : "Followed by \(followedByFriends) friends"
        }
        if let nip05, !nip05.isEmpty {
            return nip05
        }
        guard npub.count > 18 else { return npub }
        return "\(npub.prefix(12))…\(npub.suffix(6))"
    }

    enum CodingKeys: String, CodingKey {
        case pubkey, npub, nip05
        case displayName = "display_name"
        case followDistance = "follow_distance"
        case followedByFriends = "followed_by_friends"
    }
}

final class IrisDriveDesktopCore {
    private var handle: UnsafeMutableRawPointer?

    static func installRustlsCryptoProvider() {
        irisDriveInstallRustlsCryptoProvider()
    }

    static func registerMacosUpdateInstaller(_ installer: IrisDriveMacosUpdateInstallerFn?) {
        irisDriveMacosRegisterUpdateInstaller(installer)
    }

    init(dataDir: String, appVersion: String) {
        handle = dataDir.withCString { dataDirPointer in
            appVersion.withCString { versionPointer in
                irisDriveAppNew(dataDirPointer, versionPointer)
            }
        }
    }

    deinit {
        irisDriveAppFree(handle)
    }

    func stateJson() -> String {
        takeString(irisDriveAppStateJson(handle))
    }

    func refreshJson() -> String {
        takeString(irisDriveAppRefreshJson(handle))
    }

    func dispatchJson(_ actionJson: String) -> String {
        actionJson.withCString { pointer in
            takeString(irisDriveAppDispatchJson(handle, pointer))
        }
    }

    static func validateLinkInput(_ text: String) -> Bool {
        isCompleteValidation(text) { pointer in
            irisDriveValidateLinkInputJson(pointer)
        }
    }

    static func validateDeviceInviteInput(_ text: String) -> Bool {
        isCompleteValidation(text) { pointer in
            irisDriveValidateDeviceInviteInputJson(pointer)
        }
    }

    static func validateDeviceApprovalInput(_ text: String) -> Bool {
        isCompleteValidation(text) { pointer in
            irisDriveValidateDeviceApprovalInputJson(pointer)
        }
    }

    static func classifyLinkInput(_ text: String) -> [String: Any] {
        let json = text.withCString { pointer in
            takeString(irisDriveClassifyLinkInputJson(pointer))
        }
        guard let data = json.data(using: .utf8),
              let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return ["error": "native link classifier returned invalid JSON"]
        }
        return payload
    }

    private static func isCompleteValidation(
        _ text: String,
        call: (UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?
    ) -> Bool {
        let json = text.withCString { pointer in
            takeString(call(pointer))
        }
        guard let data = json.data(using: .utf8),
              let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return false
        }
        return payload["is_complete"] as? Bool ?? false
    }

    static func exportRecoverySecret(dataDir: String) -> [String: Any] {
        let json = dataDir.withCString { pointer in
            takeString(irisDriveExportRecoverySecretJson(pointer))
        }
        guard let data = json.data(using: .utf8),
              let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return ["error": "native recovery export returned invalid JSON"]
        }
        return payload
    }

    static func generateRecoveryKey() -> [String: Any] {
        let json = takeString(irisDriveGenerateRecoveryKeyJson())
        guard let data = json.data(using: .utf8),
              let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return ["error": "native recovery generator returned invalid JSON"]
        }
        return payload
    }

    static func recoveryPubkeyForPhrase(_ recoveryPhrase: String) -> [String: Any] {
        let json = recoveryPhrase.withCString { pointer in
            takeString(irisDriveRecoveryPubkeyForPhraseJson(pointer))
        }
        guard let data = json.data(using: .utf8),
              let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return ["error": "native recovery importer returned invalid JSON"]
        }
        return payload
    }

    static func driveLinkForCid(_ rootCid: String) -> [String: Any] {
        let json = rootCid.withCString { pointer in
            takeString(irisDriveLinkForCidJson(pointer))
        }
        guard let data = json.data(using: .utf8),
              let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return ["error": "native drive link encoder returned invalid JSON"]
        }
        return payload
    }

    static func updateCheck(dataDir: String, currentVersion: String, mode: String = "app") -> [String: Any] {
        let json = dataDir.withCString { dataDirPointer in
            currentVersion.withCString { versionPointer in
                mode.withCString { modePointer in
                    takeString(irisDriveUpdateCheckJson(dataDirPointer, versionPointer, modePointer))
                }
            }
        }
        guard let data = json.data(using: .utf8),
              let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return ["error": "native updater returned invalid JSON"]
        }
        return payload
    }

    /// Run an update action in the core (`view`, `resume`, `install`, `retry` or
    /// a fallback such as `show_file`) and return what to show.
    static func desktopUpdate(
        _ action: String,
        dataDir: String,
        currentVersion: String
    ) -> DesktopUpdateView {
        let request = (try? JSONSerialization.data(withJSONObject: [
            "currentVersion": currentVersion,
            "dataDir": dataDir,
        ])).flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
        let json = action.withCString { actionPointer in
            request.withCString { requestPointer in
                takeString(irisDriveDesktopUpdateJson(actionPointer, requestPointer))
            }
        }
        guard let data = json.data(using: .utf8),
              let view = try? JSONDecoder().decode(DesktopUpdateView.self, from: data)
        else {
            return DesktopUpdateView.idle
        }
        return view
    }

    static func providerList(dataDir: String) -> [String: Any] {
        let json = dataDir.withCString { pointer in
            takeString(irisDriveProviderListJson(pointer))
        }
        guard let data = json.data(using: .utf8),
              let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return ["error": "native provider list returned invalid JSON"]
        }
        return payload
    }

    static func providerMkdir(dataDir: String, path: String) -> [String: Any] {
        let json = dataDir.withCString { dataDirPointer in
            path.withCString { pathPointer in
                takeString(irisDriveProviderMkdirJson(dataDirPointer, pathPointer))
            }
        }
        guard let data = json.data(using: .utf8),
              let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return ["error": "native provider mkdir returned invalid JSON"]
        }
        return payload
    }

    static func searchSharePeople(
        dataDir: String,
        query: String,
        limit: UInt32 = 8
    ) -> [IrisDriveShareSearchContact] {
        struct Envelope: Decodable {
            let contacts: [IrisDriveShareSearchContact]
        }
        let json = dataDir.withCString { dirPtr in
            query.withCString { queryPtr in
                takeString(irisDriveSearchSharePeopleJson(dirPtr, queryPtr, limit))
            }
        }
        guard let data = json.data(using: .utf8),
              let envelope = try? JSONDecoder().decode(Envelope.self, from: data)
        else {
            return []
        }
        return envelope.contacts
    }

    private func takeString(_ pointer: UnsafeMutablePointer<CChar>?) -> String {
        Self.takeString(pointer)
    }

    static func adoptPreviousAppData(from: URL, to: URL) throws {
        let response = from.path.withCString { source in
            to.path.withCString { target in takeString(irisDriveAdoptPreviousAppDataJson(source, target)) }
        }
        let result = try JSONSerialization.jsonObject(with: Data(response.utf8)) as? [String: Any]
        if let message = result?["error"] as? String {
            throw NSError(domain: "IrisDriveMigration", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
        }
        guard result?["success"] as? Bool == true else { throw CocoaError(.coderInvalidValue) }
    }

    static func mirror(_ request: [String: Any], in directory: String) throws -> [String: Any] {
        let encoded = try JSONSerialization.data(withJSONObject: request)
        let response = directory.withCString { dir in
            String(decoding: encoded, as: UTF8.self).withCString { takeString(irisDriveMirrorJson(dir, $0)) }
        }
        guard let value = try JSONSerialization.jsonObject(with: Data(response.utf8)) as? [String: Any] else {
            throw CocoaError(.coderInvalidValue)
        }
        if let error = value["error"] as? String {
            throw NSError(domain: "IrisDriveMirror", code: 1, userInfo: [NSLocalizedDescriptionKey: error])
        }
        return value
    }

    private static func takeString(_ pointer: UnsafeMutablePointer<CChar>?) -> String {
        guard let pointer else { return #"{"error":"native app-core returned null"}"# }
        defer { irisDriveStringFree(pointer) }
        return String(cString: pointer)
    }
}

extension IrisDriveDesktopCore: @unchecked Sendable {}
