import CryptoKit
import Foundation

/// The default installation keeps its existing domain; explicit profiles own
/// separate registration, runtime handoff, and provider cache directories.
struct IrisDriveFileProviderProfile {
    let domainIdentifier: String

    init(appBaseDirectory: String?) {
        if let directory = appBaseDirectory, !directory.isEmpty {
            let path = URL(fileURLWithPath: directory, isDirectory: true)
                .standardizedFileURL.resolvingSymlinksInPath().path
            domainIdentifier = "profile-" + Self.digest(path)
        } else {
            domainIdentifier = "main"
        }
    }

    init(domainIdentifier: String) {
        self.domainIdentifier = domainIdentifier
    }

    var isDefault: Bool { domainIdentifier == "main" }

    var domainDisplayName: String {
        // Preserve the default IrisDrive root. macOS rejects a second domain
        // with that same name, even when its identifier is different.
        isDefault ? "" : domainIdentifier
    }

    var registrationIdentityKey: String {
        isDefault ? "fileProviderRegistrationIdentity"
            : "fileProviderRegistrationIdentity.\(domainIdentifier)"
    }

    func owns(_ identifier: String) -> Bool {
        identifier == domainIdentifier
    }

    func accepts(configDirectory: String) -> Bool {
        isDefault || Self(appBaseDirectory: URL(fileURLWithPath: configDirectory)
            .deletingLastPathComponent().path).domainIdentifier == domainIdentifier
    }

    func accepts(_ runtime: Runtime, in supportDirectory: URL) -> Bool {
        guard let config = runtime.configDirectory, !config.isEmpty else { return isDefault }
        return accepts(configDirectory: config)
            && !(isDefault && IrisDriveSigningTeamMove.isPreviousConfig(config, currentSupport: supportDirectory))
    }

    func storageDirectory(in applicationSupport: URL) -> URL {
        if isDefault { return applicationSupport }
        return applicationSupport.appendingPathComponent("FileProviderDomains", isDirectory: true)
            .appendingPathComponent(Self.digest(domainIdentifier), isDirectory: true)
    }

    private static func digest(_ value: String) -> String {
        SHA256.hash(data: Data(value.utf8)).map { String(format: "%02x", $0) }.joined()
    }
}

extension IrisDriveFileProviderProfile {
    struct Runtime: Decodable {
        let configDirectory: String?
        let idriveExecutable: String?

        init(configDirectory: String?, idriveExecutable: String?) {
            self.configDirectory = configDirectory
            self.idriveExecutable = idriveExecutable
        }

        init?(userInfo: [AnyHashable: Any]?) {
            let configDirectory = userInfo?["config_dir"] as? String
            let idriveExecutable = userInfo?["idrive_executable"] as? String
            guard configDirectory != nil || idriveExecutable != nil else {
                return nil
            }
            self.init(
                configDirectory: configDirectory,
                idriveExecutable: idriveExecutable
            )
        }

        enum CodingKeys: String, CodingKey {
            case configDirectory = "config_dir"
            case idriveExecutable = "idrive_executable"
        }
    }
}

/// Pure lifecycle rules for resetting and cleaning macOS FileProvider state
/// across logout, revocation, and switching to a different Drive profile.
enum IrisDriveFileProviderLifecycle {
    static let snapshotFileName = "fileprovider-snapshot.json"
    static let contentCacheDirectoryName = "FileProviderContentCache"
    static let tempDirectoryName = "FileProviderTmp"

    static func registrationProfileIdentity(
        setupComplete: Bool,
        profileId: String?,
        appKeyNpub: String?,
        deviceNpub: String?,
        configDirectory: String?
    ) -> String {
        guard setupComplete else {
            return ""
        }
        let profile = (profileId ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let appKey = (appKeyNpub ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let device = (deviceNpub ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if !appKey.isEmpty && !device.isEmpty {
            return profile.isEmpty ? "\(appKey):\(device)" : "\(profile):\(appKey):\(device)"
        }
        let config = (configDirectory ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if !config.isEmpty {
            return profile.isEmpty ? "config:\(config)" : "\(profile):config:\(config)"
        }
        return ""
    }

    /// macOS `NSFileProviderManager.add(domain)` succeeds silently when a domain
    /// already exists, keeping the previous account's FPFS database intact.
    /// Any existing domain whose stored registration identity differs from the
    /// active profile must be removed (`.removeAll`) and re-added cleanly.
    static func shouldResetExistingDomain(
        domainExists: Bool,
        storedIdentity: String?,
        currentIdentity: String
    ) -> Bool {
        guard domainExists else {
            return false
        }
        guard !currentIdentity.isEmpty else {
            return true
        }
        return storedIdentity != currentIdentity
    }

    /// Remove cached FileProvider snapshots and materialized temp/content files
    /// belonging to `profile` without touching `fileprovider-runtime.json` or
    /// any other profile's storage directory.
    static func clearLocalState(
        for profile: IrisDriveFileProviderProfile,
        in applicationSupport: URL,
        fileManager: FileManager = .default
    ) {
        let storageDirectory = profile.storageDirectory(in: applicationSupport)
        for name in [snapshotFileName, contentCacheDirectoryName, tempDirectoryName] {
            let url = storageDirectory.appendingPathComponent(name)
            if fileManager.fileExists(atPath: url.path) {
                try? fileManager.removeItem(at: url)
            }
        }
    }
}
