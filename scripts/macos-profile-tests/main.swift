import FileProvider
import Foundation
import UniformTypeIdentifiers

#if !PACKAGED_DRIVE_RUNTIME
func invokeNativeMacOSProvider(
    configDirectory: String,
    arguments: [String],
    timeoutSeconds: UInt64
) throws -> Data {
    fatalError("unexpected native provider invocation in profile isolation test: \(arguments)")
}

#endif

func check(_ condition: @autoclosure () -> Bool, _ message: String) {
    guard condition() else { fatalError(message) }
}

let files = FileManager.default
let root = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
try files.createDirectory(at: root, withIntermediateDirectories: true)
defer { try? files.removeItem(at: root) }
let shared = root.appendingPathComponent("shared", isDirectory: true)
let firstBase = root.appendingPathComponent("first", isDirectory: true)
let secondBase = root.appendingPathComponent("second", isDirectory: true)
for directory in [shared, firstBase, secondBase] {
    try files.createDirectory(at: directory.appendingPathComponent("Config"), withIntermediateDirectories: true)
}
let main = IrisDriveFileProviderProfile(appBaseDirectory: nil)
let first = IrisDriveFileProviderProfile(appBaseDirectory: firstBase.path)
let second = IrisDriveFileProviderProfile(appBaseDirectory: secondBase.path)
check(main.domainIdentifier == "main", "default domain changed")
check(main.registrationIdentityKey == "fileProviderRegistrationIdentity", "default registration key changed")
check(main.storageDirectory(in: shared) == shared, "default storage directory changed")
check(IrisDriveFileProviderProfile(appBaseDirectory: "").domainIdentifier == "main", "empty override must use default")
check(first.domainIdentifier == IrisDriveFileProviderProfile(appBaseDirectory: firstBase.path + "/../first/").domainIdentifier, "normalized profile identity changed")
check(first.domainIdentifier != second.domainIdentifier, "explicit profiles share a domain")
check(!first.domainIdentifier.contains(firstBase.path), "domain leaks profile path")
check(first.registrationIdentityKey != main.registrationIdentityKey, "explicit profile overwrites default registration")
check(!first.owns(main.domainIdentifier) && !first.owns(second.domainIdentifier), "repair accepts another profile")
check(first.owns(first.domainIdentifier), "repair rejects own domain")
check(first.accepts(configDirectory: firstBase.appendingPathComponent("Config").path), "own config rejected")
check(!first.accepts(configDirectory: secondBase.appendingPathComponent("Config").path), "foreign config accepted")

func domain(_ profile: IrisDriveFileProviderProfile) -> NSFileProviderDomain {
    NSFileProviderDomain(identifier: NSFileProviderDomainIdentifier(profile.domainIdentifier),
                         displayName: profile.domainDisplayName)
}
check(domain(main).displayName.isEmpty, "default CloudStorage root name changed")
check(domain(first).displayName != domain(main).displayName, "explicit profile collides with default domain name")
check(domain(first).displayName != domain(second).displayName, "explicit profiles collide in FileProvider registration")
check(domain(first).displayName == domain(IrisDriveFileProviderProfile(appBaseDirectory: firstBase.path + "/../first/")).displayName,
      "normalized profile display name changed")
check(!domain(first).displayName.contains(firstBase.path), "display name leaks profile path")
func writeRuntime(_ profile: IrisDriveFileProviderProfile, base: URL) throws -> Data {
    let data = try JSONSerialization.data(withJSONObject: ["config_dir": base.appendingPathComponent("Config").path])
    let directory = profile.storageDirectory(in: shared)
    try files.createDirectory(at: directory, withIntermediateDirectories: true)
    try data.write(to: directory.appendingPathComponent("fileprovider-runtime.json"))
    return data
}
let mainBytes = try writeRuntime(main, base: shared)
_ = try writeRuntime(first, base: firstBase)
_ = try writeRuntime(second, base: secondBase)
let mainStorage = FileProviderStorage(domain: domain(main), applicationSupportDirectory: shared)
let firstStorage = FileProviderStorage(domain: domain(first), applicationSupportDirectory: shared)
let secondStorage = FileProviderStorage(domain: domain(second), applicationSupportDirectory: shared)
check(firstStorage.configDirectory.path == firstBase.appendingPathComponent("Config").path, "first mapping missed")
check(secondStorage.configDirectory.path == secondBase.appendingPathComponent("Config").path, "second mapping missed")
check(firstStorage.configDirectory != secondStorage.configDirectory, "last initialized domain replaced earlier runtime")
check(mainStorage.configDirectory.path == shared.appendingPathComponent("Config").path, "default mapping changed")
firstStorage.recordSnapshot(items: [.root()], anchor: NSFileProviderSyncAnchor(Data("first".utf8)))
check(!secondStorage.hasStoredSnapshot() && !mainStorage.hasStoredSnapshot(), "snapshot crossed domains")
secondStorage.recordSnapshot(items: [.trash()], anchor: NSFileProviderSyncAnchor(Data("second".utf8)))
check(firstStorage.storedSnapshotIdentifiers() == Set([NSFileProviderItemIdentifier.rootContainer.rawValue]), "second domain overwrote first snapshot")
check(secondStorage.storedSnapshotIdentifiers() == Set([NSFileProviderItemIdentifier.trashContainer.rawValue]), "second snapshot missing")
let firstAnchor = NSFileProviderSyncAnchor(Data("first".utf8))
let nextAnchor = NSFileProviderSyncAnchor(Data("next".utf8))
let matchingIDs = try firstStorage.snapshotIdentifiers(from: firstAnchor, current: nextAnchor)
check(matchingIDs == [.init(NSFileProviderItemIdentifier.rootContainer.rawValue)], "snapshot did not match the requested baseline")
do {
    _ = try firstStorage.snapshotIdentifiers(from: nextAnchor, current: firstAnchor)
    fatalError("unknown baseline reported an empty change history")
} catch let error as NSError {
    check(error.domain == NSFileProviderErrorDomain && error.code == NSFileProviderError.syncAnchorExpired.rawValue,
          "unknown baseline produced the wrong File Provider error")
}
let unchangedMain = try Data(contentsOf: shared.appendingPathComponent("fileprovider-runtime.json"))
check(unchangedMain == mainBytes, "default runtime was modified")

try files.removeItem(at: first.storageDirectory(in: shared).appendingPathComponent("fileprovider-runtime.json"))
check(firstStorage.runtime == nil, "missing custom mapping fell back to default")
check(firstStorage.configDirectory != mainStorage.configDirectory, "missing custom config selected default")
var missingMappingRejected = false
do {
    _ = try firstStorage.createItem(
        template: FileProviderItem(itemIdentifier: .init("new"), parentItemIdentifier: .rootContainer,
                                   filename: "new", contentType: .folder),
        contents: nil, mayAlreadyExist: false
    )
} catch {
    missingMappingRejected = error.localizedDescription.contains("runtime is missing or invalid for this profile")
}
check(missingMappingRejected, "missing profile mapping reached provider mutation instead of failing closed")
_ = try writeRuntime(first, base: secondBase)
check(firstStorage.runtime == nil, "custom mapping accepted another profile's config")
if #available(macOS 15.0, *) {
    let wrongDomain = domain(first)
    wrongDomain.userInfo = ["config_dir": secondBase.appendingPathComponent("Config").path]
    let invalid = FileProviderStorage(domain: wrongDomain, applicationSupportDirectory: shared)
    check(invalid.runtime == nil, "domain userInfo crossed profile boundary")
    wrongDomain.userInfo = ["config_dir": firstBase.appendingPathComponent("Config").path]
    let valid = FileProviderStorage(domain: wrongDomain, applicationSupportDirectory: shared)
    check(valid.configDirectory.path == firstBase.appendingPathComponent("Config").path, "valid userInfo was rejected")
}
let unavailableMainConfig = root.appendingPathComponent("unavailable/Config")
let unavailableMainBytes = try JSONSerialization.data(withJSONObject: ["config_dir": unavailableMainConfig.path])
try unavailableMainBytes.write(to: shared.appendingPathComponent("fileprovider-runtime.json"))
check(mainStorage.configDirectory.path == unavailableMainConfig.path, "default runtime lookup behavior changed")

// A prior signing team's reachable, empty configuration can outlive an upgrade.
let oldGroup = root.appendingPathComponent("Library/Group Containers/\(IrisDriveSigningTeamMove.previousTeam).to.iris.drive/Iris Drive")
let newGroup = root.appendingPathComponent("Library/Group Containers/NEWTEAM.to.iris.drive/Iris Drive")
for base in [oldGroup, newGroup] {
    try files.createDirectory(at: base.appendingPathComponent("Config"), withIntermediateDirectories: true)
}
let staleConfig = oldGroup.appendingPathComponent("Config").path
let currentConfig = newGroup.appendingPathComponent("Config").path
let staleMapping = try JSONSerialization.data(withJSONObject: ["config_dir": staleConfig])
try staleMapping.write(to: newGroup.appendingPathComponent("fileprovider-runtime.json"))
let upgradedDomain = domain(main)
if #available(macOS 15.0, *) { upgradedDomain.userInfo = ["config_dir": staleConfig] }
let upgradedStorage = FileProviderStorage(domain: upgradedDomain, applicationSupportDirectory: newGroup)
check(upgradedStorage.configDirectory.path == currentConfig, "Finder selected the previous team's empty configuration")

let testProfileId = "550e8400-e29b-41d4-a716-446655440000"
check(IrisDriveWebHome.url(profileId: testProfileId).absoluteString == "https://drive.iris.to/#/\(testProfileId)/main",
      "View on drive.iris.to did not open the editable profile route")
for noProfile in [nil, "", "nhash1-opaque-snapshot"] as [String?] {
    check(IrisDriveWebHome.url(profileId: noProfile).absoluteString == "https://drive.iris.to/",
          "missing profile should open web sign-in or the browser's active My Drive")
}

var phases: [DriveStartupPhase] = []
let denied = NSError(domain: NSPOSIXErrorDomain, code: Int(EACCES))
let firstLaunch = DriveStartupPhase.attemptMigration(report: { phases.append($0) }) { throw denied }
check(!firstLaunch && phases == [.migrating, .failed(reason: denied.localizedDescription, migrating: true)],
      "denied migration stranded the panel on Loading or advanced into new-account setup")
check(phases.last?.showsStartup(stateLoaded: true) == true, "an incidental status update hid recovery")
check(DriveStartupPhase.attemptMigration(report: { phases.append($0) }) {} && phases.last == .loading,
      "retry did not resume startup")

// "Share with Iris Drive…" in Finder: the extension's link carries the folder
// and a one-time token only that profile's app accepts.
let shareStorage = first.storageDirectory(in: shared)
let shareLink = try IrisDriveFinderShare.link(path: "Photos/Trips & more+1/Åland", storage: shareStorage)
check(shareLink.absoluteString.hasPrefix("iris-drive://share?path=Photos%2FTrips%20%26%20more%2B1%2F%C3%85land&request="),
      "Finder share link does not carry the folder")
check(!IrisDriveFinderShare.accept(shareLink, storage: second.storageDirectory(in: shared)), "Finder share request crossed profiles")
check(!IrisDriveFinderShare.accept(URL(string: "iris-drive://share?path=Photos")!, storage: shareStorage),
      "a plain share link passed as a Finder request")
check(!IrisDriveFinderShare.accept(URL(string: "iris-drive://share?path=Photos&request=guess")!, storage: shareStorage),
      "a guessed token passed as a Finder request")
check(IrisDriveFinderShare.accept(shareLink, storage: shareStorage), "Finder share request rejected")
check(!IrisDriveFinderShare.accept(shareLink, storage: shareStorage), "Finder share request accepted twice")
func folder(_ name: String, canShare: Bool) -> FileProviderItem {
    FileProviderItem(itemIdentifier: .init(name), parentItemIdentifier: .rootContainer, filename: name,
                     contentType: .folder, canShare: canShare)
}
let plainFolder = folder("Plain", canShare: false)
let shareFolder = folder("Trip", canShare: true)
check(plainFolder.itemVersion.metadataVersion != folder("Plain", canShare: true).itemVersion.metadataVersion,
      "Finder does not learn that a folder became shareable")
let extensionInfo = try PropertyListSerialization.propertyList(
    from: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1])), format: nil
) as? [String: Any]
let actions = (extensionInfo?["NSExtension"] as? [String: Any])?["NSExtensionFileProviderActions"] as? [[String: String]] ?? []
check(actions.count == 1 && actions[0]["NSExtensionFileProviderActionIdentifier"] == IrisDriveFinderShare.actionIdentifier,
      "Finder share action is not declared")
let shareRule = NSPredicate(format: actions[0]["NSExtensionFileProviderActionActivationRule"] ?? "FALSEPREDICATE")
func offersShare(_ items: [FileProviderItem]) -> Bool { shareRule.evaluate(with: ["fileproviderItems": items]) }
check(offersShare([shareFolder]), "Share is not offered on a folder that can be shared")
check(!offersShare([plainFolder]), "Share is offered on a folder inside or around a share")
check(!offersShare([shareFolder, folder("Other", canShare: true)]), "Share is offered on several folders at once")

// Logout and relogin into another Drive profile must invalidate the previous
// FileProvider domain registration and remove stale local snapshot/cache state.
let accountAIdentity = IrisDriveFileProviderLifecycle.registrationProfileIdentity(
    setupComplete: true,
    profileId: "11111111-1111-4111-8111-111111111111",
    appKeyNpub: "npub1accounta",
    deviceNpub: "npub1devicea",
    configDirectory: firstBase.appendingPathComponent("Config").path
)
let accountBIdentity = IrisDriveFileProviderLifecycle.registrationProfileIdentity(
    setupComplete: true,
    profileId: "22222222-2222-4222-8222-222222222222",
    appKeyNpub: "npub1accountb",
    deviceNpub: "npub1deviceb",
    configDirectory: firstBase.appendingPathComponent("Config").path
)
check(!accountAIdentity.isEmpty && accountAIdentity != accountBIdentity,
      "different accounts produced identical FileProvider registration identities")
check(IrisDriveFileProviderLifecycle.registrationProfileIdentity(
    setupComplete: false,
    profileId: "22222222-2222-4222-8222-222222222222",
    appKeyNpub: "npub1accountb",
    deviceNpub: "npub1deviceb",
    configDirectory: firstBase.appendingPathComponent("Config").path
).isEmpty, "incomplete setup produced a FileProvider registration identity")
check(IrisDriveFileProviderLifecycle.shouldResetExistingDomain(
    domainExists: true,
    storedIdentity: accountAIdentity,
    currentIdentity: accountBIdentity
), "existing FileProvider domain for a different account must be reset instead of reused")
check(IrisDriveFileProviderLifecycle.shouldResetExistingDomain(
    domainExists: true,
    storedIdentity: nil,
    currentIdentity: accountBIdentity
), "existing FileProvider domain with cleared registration identity must be reset")
check(!IrisDriveFileProviderLifecycle.shouldResetExistingDomain(
    domainExists: true,
    storedIdentity: accountBIdentity,
    currentIdentity: accountBIdentity
), "current FileProvider domain identity should not reset unnecessarily")
check(!IrisDriveFileProviderLifecycle.shouldResetExistingDomain(
    domainExists: false,
    storedIdentity: accountAIdentity,
    currentIdentity: accountBIdentity
), "absent domain should not request a reset")

_ = try writeRuntime(first, base: firstBase)
_ = try writeRuntime(second, base: secondBase)
let firstCacheDir = first.storageDirectory(in: shared).appendingPathComponent(
    IrisDriveFileProviderLifecycle.contentCacheDirectoryName, isDirectory: true
)
let firstTmpDir = first.storageDirectory(in: shared).appendingPathComponent(
    IrisDriveFileProviderLifecycle.tempDirectoryName, isDirectory: true
)
try files.createDirectory(at: firstCacheDir, withIntermediateDirectories: true)
try files.createDirectory(at: firstTmpDir, withIntermediateDirectories: true)
try Data("old-login-file".utf8).write(to: firstCacheDir.appendingPathComponent("stale.bin"))
try Data("old-tmp".utf8).write(to: firstTmpDir.appendingPathComponent("tmp.bin"))
firstStorage.recordSnapshot(
    items: [.root(), folder("OldLoginFile", canShare: false)],
    anchor: firstAnchor
)
secondStorage.recordSnapshot(items: [.root()], anchor: NSFileProviderSyncAnchor(Data("second-keep".utf8)))
check(firstStorage.hasStoredSnapshot(), "expected pre-logout snapshot to exist")

IrisDriveFileProviderLifecycle.clearLocalState(for: first, in: shared)
check(!firstStorage.hasStoredSnapshot(), "logout/reset left stale fileprovider-snapshot.json behind")
check(!files.fileExists(atPath: firstCacheDir.path), "logout/reset left stale FileProviderContentCache behind")
check(!files.fileExists(atPath: firstTmpDir.path), "logout/reset left stale FileProviderTmp behind")
check(files.fileExists(atPath: first.storageDirectory(in: shared).appendingPathComponent("fileprovider-runtime.json").path),
      "clearing local FileProvider state removed fileprovider-runtime.json")
check(secondStorage.hasStoredSnapshot(), "clearing one profile's FileProvider state touched another profile")
do {
    _ = try firstStorage.snapshotIdentifiers(from: firstAnchor, current: nextAnchor)
    fatalError("stale pre-logout sync anchor was accepted after clearLocalState")
} catch let error as NSError {
    check(error.domain == NSFileProviderErrorDomain && error.code == NSFileProviderError.syncAnchorExpired.rawValue,
          "post-logout enumeration must expire the old sync anchor so Finder re-enumerates the new Drive")
}

print("macOS profile isolation passed: stable domains, scoped ownership, runtime mappings, concurrent storage, snapshots, logout reset, and fail-closed custom configuration")

#if PACKAGED_DRIVE_RUNTIME
if CommandLine.arguments.count > 2 {
    try checkMigratedDrive(helper: URL(fileURLWithPath: CommandLine.arguments[2]), root: root)
    MainActor.assumeIsolated { checkHomePanels() }
}
#endif
