import FileProvider
import Foundation

/// Runs against the supplied packaged helper. Every profile belongs to this test.
func checkMigratedDrive(helper: URL, root: URL) throws {
    let files = FileManager.default
    let groups = root.appendingPathComponent("migration/Library/Group Containers")
    let prior = groups.appendingPathComponent("\(IrisDriveSigningTeamMove.previousTeam).to.iris.drive/Iris Drive")
    let current = groups.appendingPathComponent("CURRENT.to.iris.drive/Iris Drive")
    let oldConfig = prior.appendingPathComponent("Config")
    let config = current.appendingPathComponent("Config")
    try files.createDirectory(at: oldConfig, withIntermediateDirectories: true)
    func run(_ arguments: [String], in directory: URL) throws -> Data {
        // A migration with a synthetic profile must never touch a real launch service.
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/sandbox-exec")
        process.arguments = ["-p", "(version 1)(allow default)(deny network*)(deny process-exec (literal \"/bin/launchctl\"))",
                             helper.path, "--config-dir", directory.path] + arguments
        let output = Pipe()
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        try process.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else {
            throw NSError(domain: "Drive migration fixture", code: Int(process.terminationStatus),
                          userInfo: [NSLocalizedDescriptionKey: "\(arguments[0]) exited \(process.terminationStatus)"])
        }
        return data
    }
    _ = try run(["init", "--label", "Upgrade fixture"], in: oldConfig)
    let key = try Data(contentsOf: oldConfig.appendingPathComponent("key"))
    let adopt = ["app-data", "adopt", "--from", prior.path, "--to", current.path, "--json"]
    var phases: [DriveStartupPhase] = []
    try files.setAttributes([.posixPermissions: 0], ofItemAtPath: oldConfig.path)
    let advanced = DriveStartupPhase.attemptMigration(report: { phases.append($0) }) {
        _ = try run(adopt, in: config)
    }
    try files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: oldConfig.path)
    guard !advanced, case .failed(_, migrating: true) = phases.last,
          !files.fileExists(atPath: config.appendingPathComponent("key").path) else {
        fatalError("A denied upgrade must offer recovery and preserve the original profile")
    }
    let recovered = DriveStartupPhase.attemptMigration(report: { phases.append($0) }) {
        _ = try run(adopt, in: config)
    }
    let adoptedKey = try Data(contentsOf: config.appendingPathComponent("key"))
    let retainedKey = try Data(contentsOf: oldConfig.appendingPathComponent("key"))
    check(recovered && adoptedKey == key && retainedKey == key, "Retry did not preserve the profile identity")

    let source = root.appendingPathComponent("fixture-files")
    try files.createDirectory(at: source, withIntermediateDirectories: true)
    let filenames = Set((0..<140).map { "document-\($0).txt" })
    for name in filenames { try Data(name.utf8).write(to: source.appendingPathComponent(name)) }
    _ = try run(["import", source.path], in: config)
    let providerJSON = try run(["provider", "list"], in: config)
    let provider = try JSONSerialization.jsonObject(with: providerJSON) as? [String: Any]
    check((provider?["entries"] as? [[String: Any]])?.count == filenames.count, "The native provider count disagrees with the fixture")

    let runtime: [String: String] = ["config_dir": config.path, "idrive_executable": helper.path]
    try JSONSerialization.data(withJSONObject: runtime).write(to: current.appendingPathComponent("fileprovider-runtime.json"))
    let finder = NSFileProviderDomain(identifier: .init("main"), displayName: "")
    if #available(macOS 15.0, *) {
        finder.userInfo = ["config_dir": oldConfig.path, "idrive_executable": helper.path]
    }
    let storage = FileProviderStorage(domain: finder, applicationSupportDirectory: current)
    let items = try storage.children(of: .rootContainer)
    check(Set(items.map(\.filename)) == filenames, "Finder must enumerate all 140 current files after an upgrade")
    print("Migrated Drive passed: denied access, retry, retained identity, and 140 matching Finder entries")
}
