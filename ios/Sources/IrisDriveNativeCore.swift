import Foundation

@_silgen_name("iris_drive_app_new")
private func irisDriveAppNew(
    _ dataDir: UnsafePointer<CChar>,
    _ appVersion: UnsafePointer<CChar>
) -> UnsafeMutableRawPointer?

@_silgen_name("iris_drive_app_free")
private func irisDriveAppFree(_ handle: UnsafeMutableRawPointer?)

@_silgen_name("iris_drive_app_set_gateway_foreground")
private func irisDriveSetGatewayForeground(_ handle: UnsafeMutableRawPointer?, _ foreground: UInt8)

@_silgen_name("iris_drive_app_state_json")
private func irisDriveAppStateJson(_ handle: UnsafeMutableRawPointer?) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_app_refresh_json")
private func irisDriveAppRefreshJson(_ handle: UnsafeMutableRawPointer?) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_app_dispatch_json")
private func irisDriveAppDispatchJson(
    _ handle: UnsafeMutableRawPointer?,
    _ actionJson: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_qr_matrix_json")
private func irisDriveQrMatrixJson(_ text: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_classify_link_input_json")
private func irisDriveClassifyLinkInputJson(_ text: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_validate_link_input_json")
private func irisDriveValidateLinkInputJson(_ text: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_validate_device_invite_input_json")
private func irisDriveValidateDeviceInviteInputJson(_ text: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_validate_device_approval_input_json")
private func irisDriveValidateDeviceApprovalInputJson(_ text: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_export_recovery_secret_json")
private func irisDriveExportRecoverySecretJson(_ dataDir: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_calendar_export_json")
private func irisDriveCalendarExportJson(_ dataDir: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_generate_recovery_key_json")
private func irisDriveGenerateRecoveryKeyJson() -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_recovery_pubkey_for_phrase_json")
private func irisDriveRecoveryPubkeyForPhraseJson(
    _ recoveryPhrase: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_list_json")
private func irisDriveProviderListJson(_ dataDir: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_read_json")
private func irisDriveProviderReadJson(
    _ dataDir: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>,
    _ outputPath: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_write_json")
private func irisDriveProviderWriteJson(
    _ dataDir: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>,
    _ sourcePath: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_reimport_json")
private func irisDriveProviderReimportJson(
    _ dataDir: UnsafePointer<CChar>, _ path: UnsafePointer<CChar>,
    _ source: UnsafePointer<CChar>, _ directory: Bool
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_mkdir_json")
private func irisDriveProviderMkdirJson(
    _ dataDir: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_delete_json")
private func irisDriveProviderDeleteJson(
    _ dataDir: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_rename_json")
private func irisDriveProviderRenameJson(
    _ dataDir: UnsafePointer<CChar>,
    _ oldPath: UnsafePointer<CChar>,
    _ newPath: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_share_stage_file_json")
private func irisDriveShareStageFile(
    _ directory: UnsafePointer<CChar>, _ folder: UnsafePointer<CChar>,
    _ name: UnsafePointer<CChar>, _ source: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_resolve_path_json")
private func irisDriveProviderResolvePathJson(
    _ dataDir: UnsafePointer<CChar>,
    _ parentPath: UnsafePointer<CChar>,
    _ displayName: UnsafePointer<CChar>,
    _ excludingPath: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_compose_path_json")
private func irisDriveProviderComposePathJson(
    _ parentPath: UnsafePointer<CChar>,
    _ displayName: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_provider_normalize_path_json")
private func irisDriveProviderNormalizePathJson(
    _ path: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_string_free")
private func irisDriveStringFree(_ value: UnsafeMutablePointer<CChar>?)

final class IrisDriveNativeCore {
    private var handle: UnsafeMutableRawPointer?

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

    func setGatewayForeground(_ foreground: Bool) {
        irisDriveSetGatewayForeground(handle, foreground ? 1 : 0)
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

    func qrMatrix(text: String) -> QrMatrix {
        #if DEBUG
        let debugDelay = ProcessInfo.processInfo.environment["IRIS_DRIVE_DEBUG_QR_DELAY_MS"]?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if let delayMs = UInt64(debugDelay), delayMs > 0 {
            Thread.sleep(forTimeInterval: Double(delayMs) / 1000)
        }
        #endif
        let json = text.withCString { pointer in
            takeString(irisDriveQrMatrixJson(pointer))
        }
        guard let data = json.data(using: .utf8),
              let matrix = try? JSONDecoder().decode(QrMatrix.self, from: data)
        else {
            return QrMatrix()
        }
        return matrix
    }

    static func exportRecoverySecret(dataDir: String) -> NativeRecoverySecretExport {
        let json = dataDir.withCString { pointer in
            takeString(irisDriveExportRecoverySecretJson(pointer))
        }
        guard let data = json.data(using: .utf8),
              let value = try? JSONDecoder().decode(NativeRecoverySecretExport.self, from: data)
        else {
            return NativeRecoverySecretExport(error: "native recovery export returned invalid JSON")
        }
        return value
    }

    static func exportCalendarJson(dataDir: String) -> String {
        dataDir.withCString { pointer in
            takeString(irisDriveCalendarExportJson(pointer))
        }
    }

    static func generateRecoveryKey() -> NativeGeneratedRecoveryKey {
        decodeGeneratedRecoveryKey(
            json: takeString(irisDriveGenerateRecoveryKeyJson()),
            fallbackError: "native recovery key generation returned invalid JSON"
        )
    }

    static func recoveryPubkey(forPhrase phrase: String) -> NativeGeneratedRecoveryKey {
        let json = phrase.withCString { pointer in
            takeString(irisDriveRecoveryPubkeyForPhraseJson(pointer))
        }
        return decodeGeneratedRecoveryKey(
            json: json,
            fallbackError: "native recovery key import returned invalid JSON"
        )
    }

    private static func decodeGeneratedRecoveryKey(
        json: String,
        fallbackError: String
    ) -> NativeGeneratedRecoveryKey {
        guard let data = json.data(using: .utf8),
              let value = try? JSONDecoder().decode(NativeGeneratedRecoveryKey.self, from: data)
        else {
            return NativeGeneratedRecoveryKey(error: fallbackError)
        }
        return value
    }

    private func takeString(_ pointer: UnsafeMutablePointer<CChar>?) -> String {
        guard let pointer else { return #"{"error":"native app returned null"}"# }
        defer { irisDriveStringFree(pointer) }
        return String(cString: pointer)
    }

    private static func takeString(_ pointer: UnsafeMutablePointer<CChar>?) -> String {
        guard let pointer else { return #"{"error":"native app returned null"}"# }
        defer { irisDriveStringFree(pointer) }
        return String(cString: pointer)
    }
}

extension IrisDriveNativeCore: @unchecked Sendable {}

enum IrisDriveNativeLinkInput {
    static func classify(_ text: String) -> NativeLinkInputClassification {
        let json = text.withCString { pointer in
            takeString(irisDriveClassifyLinkInputJson(pointer))
        }
        guard let data = json.data(using: .utf8),
              let value = try? JSONDecoder().decode(NativeLinkInputClassification.self, from: data)
        else {
            return NativeLinkInputClassification(error: "native link classifier returned invalid JSON")
        }
        return value
    }

    static func validate(_ text: String) -> NativeLinkInputClassification {
        validateWith(text, irisDriveValidateLinkInputJson)
    }

    static func validateDeviceInvite(_ text: String) -> NativeLinkInputClassification {
        validateWith(text, irisDriveValidateDeviceInviteInputJson)
    }

    static func validateDeviceApproval(_ text: String) -> NativeLinkInputClassification {
        validateWith(text, irisDriveValidateDeviceApprovalInputJson)
    }

    static func isComplete(_ text: String) -> Bool {
        validate(text).isComplete
    }

    static func isCompleteDeviceApproval(_ text: String) -> Bool {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return validateDeviceApproval(trimmed).isComplete
    }

    private static func validateWith(
        _ text: String,
        _ validator: (UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?
    ) -> NativeLinkInputClassification {
        let json = text.withCString { pointer in
            takeString(validator(pointer))
        }
        guard let data = json.data(using: .utf8),
              let value = try? JSONDecoder().decode(NativeLinkInputClassification.self, from: data)
        else {
            return NativeLinkInputClassification(error: "native link validator returned invalid JSON")
        }
        return value
    }

    private static func takeString(_ pointer: UnsafeMutablePointer<CChar>?) -> String {
        guard let pointer else { return #"{"error":"native link classifier returned null"}"# }
        defer { irisDriveStringFree(pointer) }
        return String(cString: pointer)
    }
}

enum IrisDriveNativeProvider {
    static func list(dataDir: String) -> String {
        dataDir.withCString { dataDirPointer in
            takeString(irisDriveProviderListJson(dataDirPointer))
        }
    }

    static func read(dataDir: String, path: String, outputPath: String) -> String {
        dataDir.withCString { dataDirPointer in
            path.withCString { pathPointer in
                outputPath.withCString { outputPointer in
                    takeString(irisDriveProviderReadJson(dataDirPointer, pathPointer, outputPointer))
                }
            }
        }
    }

    static func write(dataDir: String, path: String, sourcePath: String) -> String {
        dataDir.withCString { dataDirPointer in
            path.withCString { pathPointer in
                sourcePath.withCString { sourcePointer in
                    takeString(irisDriveProviderWriteJson(dataDirPointer, pathPointer, sourcePointer))
                }
            }
        }
    }

    static func reimport(dataDir: String, path: String, contents: URL?, directory: Bool) -> String {
        dataDir.withCString { dataDir in
            path.withCString { path in
                (contents?.path ?? "").withCString { source in
                    takeString(irisDriveProviderReimportJson(dataDir, path, source, directory))
                }
            }
        }
    }

    static func mkdir(dataDir: String, path: String) -> String {
        dataDir.withCString { dataDirPointer in
            path.withCString { pathPointer in
                takeString(irisDriveProviderMkdirJson(dataDirPointer, pathPointer))
            }
        }
    }

    static func delete(dataDir: String, path: String) -> String {
        dataDir.withCString { dataDirPointer in
            path.withCString { pathPointer in
                takeString(irisDriveProviderDeleteJson(dataDirPointer, pathPointer))
            }
        }
    }

    static func rename(dataDir: String, oldPath: String, newPath: String) -> String {
        dataDir.withCString { dataDirPointer in
            oldPath.withCString { oldPointer in
                newPath.withCString { newPointer in
                    takeString(irisDriveProviderRenameJson(dataDirPointer, oldPointer, newPointer))
                }
            }
        }
    }

    static func stageSharedFile(dataDir: String, parent: String, displayName: String, sourcePath: String) -> String {
        takeString(irisDriveShareStageFile(dataDir, parent, displayName, sourcePath))
    }

    static func resolvePath(
        dataDir: String,
        parentPath: String,
        displayName: String,
        excludingPath: String = ""
    ) -> NativeProviderResolvedPath {
        let json = dataDir.withCString { dataDirPointer in
            parentPath.withCString { parentPointer in
                displayName.withCString { namePointer in
                    excludingPath.withCString { excludingPointer in
                        takeString(
                            irisDriveProviderResolvePathJson(
                                dataDirPointer,
                                parentPointer,
                                namePointer,
                                excludingPointer
                            )
                        )
                    }
                }
            }
        }
        guard let data = json.data(using: .utf8),
              let value = try? JSONDecoder().decode(NativeProviderResolvedPath.self, from: data)
        else {
            return NativeProviderResolvedPath(error: "native provider path resolver returned invalid JSON")
        }
        return value
    }

    static func normalizePath(path: String) -> NativeProviderResolvedPath {
        let json = path.withCString { pathPointer in
            takeString(irisDriveProviderNormalizePathJson(pathPointer))
        }
        guard let data = json.data(using: .utf8),
              let value = try? JSONDecoder().decode(NativeProviderResolvedPath.self, from: data)
        else {
            return NativeProviderResolvedPath(error: "native provider path normalizer returned invalid JSON")
        }
        return value
    }

    static func composePath(parentPath: String, displayName: String) -> NativeProviderResolvedPath {
        let json = parentPath.withCString { parentPointer in
            displayName.withCString { namePointer in
                takeString(irisDriveProviderComposePathJson(parentPointer, namePointer))
            }
        }
        guard let data = json.data(using: .utf8),
              let value = try? JSONDecoder().decode(NativeProviderResolvedPath.self, from: data)
        else {
            return NativeProviderResolvedPath(error: "native provider path composer returned invalid JSON")
        }
        return value
    }

    static func takeString(_ pointer: UnsafeMutablePointer<CChar>?) -> String {
        guard let pointer else { return #"{"error":"native provider returned null"}"# }
        defer { irisDriveStringFree(pointer) }
        return String(cString: pointer)
    }
}

struct NativeAppState: Codable {
    var ui: NativeUiState
    var error: String
}

struct NativeUiState: Codable {
    var navigation: [DriveDestination]
    var roots: [NativeSyncRoot]
    var shares: [NativeShare]
    var profile: NativeProfile?
    var devices: [NativeDevice]
    var relays: [String]
    var relayStatuses: [NativeRelayStatus]
    var backups: [NativeBackup]
    var paths: NativePaths
    var sync: NativeSyncStatus
    var fips: NativeFipsStatus
    var setupState: String
    var setupComplete: Bool
    var awaitingApproval: Bool
    var revoked: Bool
    var setupLabel: String
    var primaryStatus: String
    var primaryStatusLabel: String
    var authorizedDeviceCount: UInt64
    var onlineDeviceCount: UInt64
    var fileCount: UInt64
    var visibleFileBytes: UInt64
    var providerChangeKey: String
    var providerDirectoryPaths: [String]
    var snapshotLink: String
    var localNhashResolverEnabled: Bool
    var sitesPortalUrl: String
    var lastShareInvite: String
    var lastShareRecipientEvidence: String
    var pendingShareJoins: [NativePendingShareJoin]
    var shareableFolders: [String]
    /// Missing from older cores; read as no devices.
    var deviceStorage: NativeDeviceStorage?

    enum CodingKeys: String, CodingKey {
        case navigation, roots, shares
        case profile
        case devices = "app_actors"
        case relays
        case relayStatuses = "relay_statuses"
        case backups
        case paths
        case sync
        case fips
        case setupState = "setup_state"
        case setupComplete = "setup_complete"
        case awaitingApproval = "awaiting_approval"
        case revoked
        case setupLabel = "setup_label"
        case primaryStatus = "primary_status"
        case primaryStatusLabel = "primary_status_label"
        case authorizedDeviceCount = "authorized_app_key_count"
        case onlineDeviceCount = "online_app_key_count"
        case fileCount = "file_count"
        case visibleFileBytes = "visible_file_bytes"
        case providerChangeKey = "provider_change_key"
        case providerDirectoryPaths = "provider_directory_paths"
        case snapshotLink = "snapshot_link"
        case localNhashResolverEnabled = "local_nhash_resolver_enabled"
        case sitesPortalUrl = "sites_portal_url"
        case lastShareInvite = "last_share_invite"
        case lastShareRecipientEvidence = "last_share_recipient_evidence"
        case pendingShareJoins = "pending_share_joins"
        case shareableFolders = "shareable_folders"
        case deviceStorage = "device_storage"
    }
}

struct NativeLinkInputClassification: Codable {
    var kind: String = ""
    var guest: Bool?
    var isComplete: Bool = false
    var isValid: Bool = false
    var normalizedInput: String = ""
    var appKeyPubkey: String = ""
    var adminAppKeyPubkey: String = ""
    var hasInvitePubkey: Bool = false
    var shareSourcePath: String = ""
    var shareDisplayName: String = ""
    var shareRecipientNpubHint: String = ""
    var shareRecipientDisplayName: String = ""
    var shareRecipientProfileId: String = ""
    var contentNhash: String = ""
    var contentPathHint: String = ""
    var openDisplayName: String = ""
    var localOpenUrl: String = ""
    var error: String = ""

    init(error: String = "") {
        self.error = error
    }

    enum CodingKeys: String, CodingKey {
        case kind, guest
        case isComplete = "is_complete"
        case isValid = "is_valid"
        case normalizedInput = "normalized_input"
        case appKeyPubkey = "app_key_pubkey"
        case adminAppKeyPubkey = "admin_app_key_pubkey"
        case hasInvitePubkey = "has_invite_pubkey"
        case shareSourcePath = "share_source_path"
        case shareDisplayName = "share_display_name"
        case shareRecipientNpubHint = "share_recipient_npub_hint"
        case shareRecipientDisplayName = "share_recipient_display_name"
        case shareRecipientProfileId = "share_recipient_profile_id"
        case contentNhash = "content_nhash"
        case contentPathHint = "content_path_hint"
        case openDisplayName = "open_display_name"
        case localOpenUrl = "local_open_url"
        case error
    }
}

struct NativeProviderResolvedPath: Codable {
    var parentPath: String = ""
    var displayName: String = ""
    var path: String = ""
    var error: String = ""

    init(error: String = "") {
        self.error = error
    }

    enum CodingKeys: String, CodingKey {
        case parentPath = "parent_path"
        case displayName = "display_name"
        case path
        case error
    }
}

struct NativeSyncRoot: Codable {
    var name: String
    var localPath: String

    enum CodingKeys: String, CodingKey {
        case name
        case localPath = "local_path"
    }
}

struct NativeShare: Codable {
    var row: DriveShareRow?
    var shareId: String
    var displayName: String
    var sourcePath: String
    var sharedWithMePath: String
    var role: String
    var roleLabel: String
    var keyStatus: String
    var keyStatusLabel: String
    var writeAuthorization: String
    var writeAuthorizationLabel: String
    var canWrite: Bool
    var canAdmin: Bool
    var currentKeyEpoch: UInt64?
    var hasCurrentKeyWrap: Bool
    var keyUnavailable: Bool
    var repairNeeded: Bool
    var missingKeyWraps: [String]
    var participantCount: UInt64
    var appKeyCount: UInt64
    var members: [NativeShareMember]
    var pendingInvites: [NativePendingShareInvite]
    var shortcutPaths: [String]
    var owned: Bool
    var location: String

    enum CodingKeys: String, CodingKey {
        case row, owned, location
        case shareId = "share_id"
        case displayName = "display_name"
        case sourcePath = "source_path"
        case sharedWithMePath = "shared_with_me_path"
        case role
        case roleLabel = "role_label"
        case keyStatus = "key_status"
        case keyStatusLabel = "key_status_label"
        case writeAuthorization = "write_authorization"
        case writeAuthorizationLabel = "write_authorization_label"
        case canWrite = "can_write"
        case canAdmin = "can_admin"
        case currentKeyEpoch = "current_key_epoch"
        case hasCurrentKeyWrap = "has_current_key_wrap"
        case keyUnavailable = "key_unavailable"
        case repairNeeded = "repair_needed"
        case missingKeyWraps = "missing_key_wraps"
        case participantCount = "participant_count"
        case appKeyCount = "app_key_count"
        case members
        case pendingInvites = "pending_invites"
        case shortcutPaths = "shortcut_paths"
    }
}

struct NativePendingShareJoin: Codable, Identifiable, Equatable {
    var id: String { shareId }
    var shareId: String
    var displayName: String
    var role: String
    var roleLabel: String

    enum CodingKeys: String, CodingKey {
        case shareId = "share_id"
        case displayName = "display_name"
        case role
        case roleLabel = "role_label"
    }
}

struct NativePendingShareInvite: Codable {
    var person: IrisDrivePerson?
    var representativeNpubHint: String
    var displayName: String
    var role: String
    var roleLabel: String
    var status: String
    var statusLabel: String

    enum CodingKeys: String, CodingKey {
        case person
        case representativeNpubHint = "representative_npub_hint"
        case displayName = "display_name"
        case role
        case roleLabel = "role_label"
        case status
        case statusLabel = "status_label"
    }
}

struct NativeShareMember: Codable {
    var canRevoke: Bool
    var person: IrisDrivePerson?
    var profileId: String
    var name: String
    var detail: String
    var displayName: String
    var representativeNpubHint: String
    var role: String
    var roleLabel: String
    var status: String
    var statusLabel: String
    var appKeyCount: UInt64

    enum CodingKeys: String, CodingKey {
        case person
        case profileId = "profile_id"
        case name, detail
        case canRevoke = "can_revoke"
        case displayName = "display_name"
        case representativeNpubHint = "representative_npub_hint"
        case role
        case roleLabel = "role_label"
        case status
        case statusLabel = "status_label"
        case appKeyCount = "app_key_count"
    }
}

struct NativeProfile: Codable {
    var profileId: String
    var currentAppKeyPubkey: String
    var currentAppKeyNpub: String
    var currentAppKeyLabel: String
    var appKeyLabel: String
    var authorizationState: String
    var canAdminProfile: Bool
    var canWriteRoots: Bool
    var canExportRecoveryPhrase: Bool
    var appKeyLinkRequest: String
    var appKeyLinkInvite: String
    var inboundAppKeyLinkRequests: [NativeAppKeyLinkRequest]
    var pendingDeviceApprovalReceiptCount: UInt64? = nil

    var devicePubkey: String { currentAppKeyNpub }

    enum CodingKeys: String, CodingKey {
        case profileId = "profile_id"
        case currentAppKeyPubkey = "current_app_key_pubkey"
        case currentAppKeyNpub = "current_app_key_npub"
        case currentAppKeyLabel = "current_app_key_label"
        case appKeyLabel = "app_key_label"
        case authorizationState = "authorization_state"
        case canAdminProfile = "can_admin_profile"
        case canWriteRoots = "can_write_roots"
        case canExportRecoveryPhrase = "can_export_recovery_phrase"
        case appKeyLinkRequest = "app_key_link_request"
        case appKeyLinkInvite = "app_key_link_invite"
        case inboundAppKeyLinkRequests = "inbound_app_key_link_requests"
        case pendingDeviceApprovalReceiptCount = "pending_device_approval_receipt_count"
    }
}

struct NativeRecoverySecretExport: Codable {
    var canExport: Bool = false
    var recoveryPhrase: String = ""
    var words: [String] = []
    var secretKey: String = ""
    var error: String = ""

    enum CodingKeys: String, CodingKey {
        case canExport = "can_export"
        case recoveryPhrase = "recovery_phrase"
        case words
        case secretKey = "secret_key"
        case error
    }
}

struct NativeGeneratedRecoveryKey: Codable {
    var words: [String] = []
    var recoveryPubkey: String = ""
    var error: String = ""

    enum CodingKeys: String, CodingKey {
        case words
        case recoveryPubkey = "recovery_pubkey"
        case error
    }
}

struct NativeAppKeyLinkRequest: Codable {
    var devicePubkey: String
    var label: String
    var requestedAt: UInt64
    var requestLink: String

    enum CodingKeys: String, CodingKey {
        case devicePubkey = "app_key_pubkey"
        case label
        case requestedAt = "requested_at"
        case requestLink = "request_link"
    }
}

struct QrMatrix: Codable, Equatable, Sendable {
    var width: Int = 0
    var cells: [Bool] = []
    var error: String = ""
}

struct NativeDevice: Codable {
    var actorKind: String?
    var pubkey: String
    var label: String
    var displayLabel: String
    var role: String
    var roleLabel: String
    var state: String
    var stateLabel: String
    var connectionState: String
    var connectionLabel: String
    var detail: String
    var isCurrentDevice: Bool
    var isOnline: Bool
    var canRevoke: Bool
    var canAppointAdmin: Bool
    var canDemoteAdmin: Bool

    enum CodingKeys: String, CodingKey {
        case actorKind = "actor_kind"
        case pubkey
        case label
        case displayLabel = "display_label"
        case role
        case roleLabel = "role_label"
        case state
        case stateLabel = "state_label"
        case connectionState = "connection_state"
        case connectionLabel = "connection_label"
        case detail
        case isCurrentDevice = "is_current_app_key"
        case isOnline = "is_online"
        case canRevoke = "can_revoke"
        case canAppointAdmin = "can_appoint_admin"
        case canDemoteAdmin = "can_demote_admin"
    }
}

/// What each of the profile's devices holds of the Drive, worded by the core.
struct NativeDeviceStorage: Codable, Equatable {
    var summary: String = ""
    var devices: [NativeDeviceStorageRow] = []
}

struct NativeDeviceStorageRow: Codable, Equatable, Identifiable {
    var id: String { pubkey }
    var pubkey: String = ""
    var npub: String = ""
    var name: String = ""
    var isCurrent: Bool = false
    var app: String = ""
    var icon: String = ""
    var hasReport: Bool = false
    var heldLabel: String = ""
    var holdsAll: Bool = false
    var heldPermille: UInt32 = 0
    var connected: Bool = false
    var connectionLabel: String = ""
    var connectionDetail: String = ""
    var syncState: String = ""
    var syncLabel: String = ""
    var syncDetail: String = ""
    var spaceLabel: String = ""
    var spaceDetail: String = ""
    var ageLabel: String = ""
    var folders: [NativeDeviceStorageFolder] = []
    var notes: [String] = []

    enum CodingKeys: String, CodingKey {
        case pubkey
        case npub
        case name
        case isCurrent = "is_current"
        case app
        case icon
        case hasReport = "has_report"
        case heldLabel = "held_label"
        case holdsAll = "holds_all"
        case heldPermille = "held_permille"
        case connected
        case connectionLabel = "connection_label"
        case connectionDetail = "connection_detail"
        case syncState = "sync_state"
        case syncLabel = "sync_label"
        case syncDetail = "sync_detail"
        case spaceLabel = "space_label"
        case spaceDetail = "space_detail"
        case ageLabel = "age_label"
        case folders
        case notes
    }
}

struct NativeDeviceStorageFolder: Codable, Equatable {
    var label: String = ""
    var depth: UInt32 = 0
    var detail: String = ""
    var heldPermille: UInt32 = 0

    enum CodingKeys: String, CodingKey {
        case label
        case depth
        case detail
        case heldPermille = "held_permille"
    }
}

struct NativeBackup: Codable {
    var id: String
    var kind: String
    var target: String
    var label: String
    var configuredLabel: String
    var state: String
    var detail: String
    var enabled: Bool

    enum CodingKeys: String, CodingKey {
        case id
        case kind
        case target
        case label
        case configuredLabel = "configured_label"
        case state
        case detail
        case enabled
    }
}

struct NativeRelayStatus: Codable {
    var url: String
    var status: String
    var statusLabel: String
    var health: String

    enum CodingKeys: String, CodingKey {
        case url
        case status
        case statusLabel = "status_label"
        case health
    }
}

struct NativePaths: Codable {
    var dataDir: String
    var configPath: String
    var blocksDir: String

    enum CodingKeys: String, CodingKey {
        case dataDir = "data_dir"
        case configPath = "config_path"
        case blocksDir = "blocks_dir"
    }
}

struct NativeSyncStatus: Codable {
    var running: Bool
    var status: String
    var statusLabel: String

    enum CodingKeys: String, CodingKey {
        case running
        case status
        case statusLabel = "status_label"
    }
}

struct NativeFipsStatus: Codable {
    var enabled: Bool
    var running: Bool
    var fresh: Bool
    var state: String
    var stateLabel: String
    var endpointNpub: String
    var discoveryScope: String
    var rosterLabel: String
    var rosterPeerCount: UInt64
    var rosterOnlineDeviceCount: UInt64
    var rosterDirectDeviceCount: UInt64
    var onlineDeviceCount: UInt64
    var directDeviceCount: UInt64
    var meshDeviceCount: UInt64
    var otherPeerCount: UInt64
    var onlineDevices: [String]
    var directDevices: [String]
    var meshDevices: [String]
    var peerStatuses: [NativeFipsPeerStatus]
    var error: String

    enum CodingKeys: String, CodingKey {
        case enabled
        case running
        case fresh
        case state
        case stateLabel = "state_label"
        case endpointNpub = "endpoint_npub"
        case discoveryScope = "discovery_scope"
        case rosterLabel = "roster_label"
        case rosterPeerCount = "roster_peer_count"
        case rosterOnlineDeviceCount = "roster_online_device_count"
        case rosterDirectDeviceCount = "roster_direct_device_count"
        case onlineDeviceCount = "online_device_count"
        case directDeviceCount = "direct_device_count"
        case meshDeviceCount = "mesh_device_count"
        case otherPeerCount = "other_peer_count"
        case onlineDevices = "online_devices"
        case directDevices = "direct_devices"
        case meshDevices = "mesh_devices"
        case peerStatuses = "peer_statuses"
        case error
    }
}

struct NativeFipsPeerStatus: Codable {
    var npub: String
    var transportType: String
    var srttMS: UInt64?
    var connectionLabel: String

    enum CodingKeys: String, CodingKey {
        case npub
        case transportType = "transport_type"
        case srttMS = "srtt_ms"
        case connectionLabel = "connection_label"
    }
}
