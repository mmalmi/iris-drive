import FileProvider
import Foundation

struct FileProviderRuntimeConfig: Codable {
    let configDirectory: String
    let idriveExecutable: String?

    var domainUserInfo: [String: String] {
        var userInfo = ["config_dir": configDirectory]
        if let idriveExecutable, !idriveExecutable.isEmpty {
            userInfo["idrive_executable"] = idriveExecutable
        }
        return userInfo
    }

    enum CodingKeys: String, CodingKey {
        case configDirectory = "config_dir"
        case idriveExecutable = "idrive_executable"
    }
}

enum FileProviderDomainState {
    case unknown
    case registered
    case disabled
    case unavailable
}

private func currentFileProviderRegistrationIdentity() -> String {
    let profileIdentity = currentFileProviderProfileRegistrationIdentity()
    guard !profileIdentity.isEmpty else {
        return ""
    }
    return profileIdentity + "|" + currentFileProviderAppRegistrationIdentity()
}

private func currentFileProviderProfileRegistrationIdentity() -> String {
    let status = IrisDriveStatus.shared
    return IrisDriveFileProviderLifecycle.registrationProfileIdentity(
        setupComplete: status.setupComplete,
        profileId: status.profileId,
        appKeyNpub: status.currentAppKeyNpub,
        deviceNpub: status.deviceNpub,
        configDirectory: status.configDirectory
    )
}

private func currentFileProviderAppRegistrationIdentity() -> String {
    let bundle = Bundle.main
    let appURL = bundle.bundleURL.standardizedFileURL.resolvingSymlinksInPath()
    let bundleIdentifier = bundle.bundleIdentifier ?? "unknown"
    let version = bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
    let build = bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "0"
    let providerURL = bundle.builtInPlugInsURL?
        .appendingPathComponent("IrisDriveFileProvider.appex", isDirectory: true)
        .standardizedFileURL
        .resolvingSymlinksInPath()
    let providerPath = providerURL?.path ?? "missing"
    return "app:\(bundleIdentifier):\(version):\(build):\(appURL.path):provider:\(providerPath)"
}

func storedFileProviderRegistrationIdentity() -> String? {
    UserDefaults.standard.string(forKey: irisDriveFileProviderRegistrationIdentityKey)
}

func fileProviderRegistrationIdentityIsCurrent() -> Bool {
    let identity = currentFileProviderRegistrationIdentity()
    guard !identity.isEmpty else {
        return false
    }
    return storedFileProviderRegistrationIdentity() == identity
}

private func markFileProviderRegistrationCurrent(_ identity: String) {
    if identity.isEmpty {
        UserDefaults.standard.removeObject(forKey: irisDriveFileProviderRegistrationIdentityKey)
    } else {
        UserDefaults.standard.set(identity, forKey: irisDriveFileProviderRegistrationIdentityKey)
    }
}

private func clearFileProviderRegistrationIdentity() {
    UserDefaults.standard.removeObject(forKey: irisDriveFileProviderRegistrationIdentityKey)
}

private func clearLocalFileProviderState() {
    let support = IrisDriveAppGroup.applicationSupportDirectory(
        teamIdentifier: IrisDriveCodeSigning.currentTeamIdentifier()
    )
    IrisDriveFileProviderLifecycle.clearLocalState(
        for: irisDriveFileProviderProfile,
        in: support
    )
}

func ensureFileProviderDomainRegistered(
    attempt: Int = 1,
    runtime: FileProviderRuntimeConfig,
    _ completion: @escaping (FileProviderDomainState) -> Void
) {
    guard irisDriveFileProviderProfile.accepts(configDirectory: runtime.configDirectory) else {
        completion(.unavailable)
        return
    }
    addFileProviderDomain(attempt: attempt, runtime: runtime, completion)
}

func irisDriveFileProviderDomain(
    runtime: FileProviderRuntimeConfig? = nil
) -> NSFileProviderDomain {
    let domain = NSFileProviderDomain(
        identifier: irisDriveDomainIdentifier,
        displayName: irisDriveFileProviderDomainDisplayName
    )
    if let runtime, #available(macOS 15.0, *) {
        domain.userInfo = runtime.domainUserInfo
    }
    if currentProcessHasEntitlement("com.apple.developer.fileprovider.testing-mode") {
        domain.testingModes = [.alwaysEnabled]
    }
    return domain
}

func resetFileProviderDomain(
    reason: String,
    runtime: FileProviderRuntimeConfig,
    _ completion: @escaping (FileProviderDomainState) -> Void
) {
    let domain = irisDriveFileProviderDomain(runtime: runtime)
    clearFileProviderRegistrationIdentity()
    clearLocalFileProviderState()
    irisDriveDebugLog("Iris Drive FileProvider domain reset: \(reason)")
    let finish: (Error?) -> Void = { error in
        if let error {
            irisDriveDebugLog("Iris Drive FileProvider domain remove during reset failed: \(error)")
            completion(.unavailable)
            return
        } else {
            irisDriveDebugLog("Iris Drive FileProvider domain removed during reset")
        }
        clearLocalFileProviderState()
        ensureFileProviderDomainRegistered(runtime: runtime, completion)
    }
    removeFileProviderDomain(domain, reason: reason, finish)
}

func removeFileProviderDomainRegistration(
    reason: String,
    runtime: FileProviderRuntimeConfig? = nil
) {
    let domain = irisDriveFileProviderDomain(runtime: runtime)
    clearFileProviderRegistrationIdentity()
    clearLocalFileProviderState()
    irisDriveDebugLog("Iris Drive FileProvider domain remove requested: \(reason)")
    let finish: (Error?) -> Void = { error in
        clearLocalFileProviderState()
        if let error {
            irisDriveDebugLog("Iris Drive FileProvider domain remove without re-add failed: \(error)")
        } else {
            irisDriveDebugLog("Iris Drive FileProvider domain removed without re-add")
        }
    }
    removeFileProviderDomain(domain, reason: reason, finish)
}

private func removeFileProviderDomain(
    _ domain: NSFileProviderDomain,
    reason: String,
    _ completion: @escaping (Error?) -> Void
) {
    guard irisDriveFileProviderProfile.owns(domain.identifier.rawValue) else {
        completion(NSError(
            domain: NSFileProviderErrorDomain,
            code: NSFileProviderError.serverUnreachable.rawValue,
            userInfo: [NSLocalizedDescriptionKey: "Refusing to remove a different profile's domain"]
        ))
        return
    }
    if #available(macOS 13.0, *) {
        NSFileProviderManager.remove(domain, mode: .removeAll) { _, error in
            completion(error)
        }
        return
    }
    NSFileProviderManager.remove(domain) { error in
        completion(error)
    }
}

private func addFileProviderDomain(
    attempt: Int,
    runtime: FileProviderRuntimeConfig,
    _ completion: @escaping (FileProviderDomainState) -> Void
) {
    irisDriveDebugLog(
        "Iris Drive FileProvider registration attempt \(attempt) " +
        "config=\(runtime.configDirectory) idrive=\(runtime.idriveExecutable ?? "nil")"
    )
    let domain = irisDriveFileProviderDomain(runtime: runtime)
    let registrationIdentity = currentFileProviderRegistrationIdentity()
    let storedIdentity = storedFileProviderRegistrationIdentity()

    NSFileProviderManager.getDomainsWithCompletionHandler { existingDomains, _ in
        if let existingDomain = existingDomains.first(where: {
            $0.identifier == irisDriveDomainIdentifier
        }), IrisDriveFileProviderLifecycle.shouldResetExistingDomain(
            domainExists: true,
            storedIdentity: storedIdentity,
            currentIdentity: registrationIdentity
        ) {
            irisDriveDebugLog(
                "Iris Drive FileProvider domain already exists for a different registration identity; resetting"
            )
            repairFileProviderRegistration(
                existingDomain: existingDomain,
                runtime: runtime,
                currentIdentity: registrationIdentity,
                completion
            )
            return
        }

        performAddFileProviderDomain(
            domain,
            attempt: attempt,
            runtime: runtime,
            registrationIdentity: registrationIdentity,
            completion
        )
    }
}

private func performAddFileProviderDomain(
    _ domain: NSFileProviderDomain,
    attempt: Int,
    runtime: FileProviderRuntimeConfig,
    registrationIdentity: String,
    _ completion: @escaping (FileProviderDomainState) -> Void
) {
    NSFileProviderManager.add(domain) { error in
        if let error {
            NSFileProviderManager.getDomainsWithCompletionHandler { domains, queryError in
                if let queryError {
                    irisDriveDebugLog("Iris Drive FileProvider domain query failed: \(queryError)")
                    if shouldRepairFileProviderDomain(after: queryError) {
                        repairFileProviderRegistration(
                            existingDomain: domain,
                            runtime: runtime,
                            currentIdentity: registrationIdentity,
                            completion
                        )
                        return
                    }
                }
                if let existingDomain = domains.first(where: {
                    $0.identifier == irisDriveDomainIdentifier
                }) {
                    if shouldRepairFileProviderRegistration(
                        existingDomain,
                        currentIdentity: registrationIdentity
                    ) {
                        repairFileProviderRegistration(
                            existingDomain: existingDomain,
                            runtime: runtime,
                            currentIdentity: registrationIdentity,
                            completion
                        )
                        return
                    }

                    let state = fileProviderDomainState(for: existingDomain)
                    if state == .registered || state == .disabled {
                        markFileProviderRegistrationCurrent(registrationIdentity)
                        irisDriveDebugLog(
                            "Iris Drive FileProvider domain found after add error: \(error)"
                        )
                        completion(state)
                        return
                    }
                }

                if attempt < 5 {
                    let delay = Double(attempt)
                    irisDriveDebugLog(
                        "Iris Drive FileProvider registration attempt \(attempt) failed; retrying in \(delay)s: \(error)"
                    )
                    DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + delay) {
                        ensureFileProviderDomainRegistered(
                            attempt: attempt + 1,
                            runtime: runtime,
                            completion
                        )
                    }
                    return
                }

                irisDriveDebugLog("Iris Drive FileProvider registration failed: \(error)")
                completion(.unavailable)
            }
        } else {
            markFileProviderRegistrationCurrent(registrationIdentity)
            queryFileProviderDomainStateWithError { state, queryError in
                if let queryError, shouldRepairFileProviderDomain(after: queryError) {
                    repairFileProviderRegistration(
                        existingDomain: domain,
                        runtime: runtime,
                        currentIdentity: registrationIdentity,
                        completion
                    )
                    return
                }
                if state == .registered || state == .disabled {
                    completion(state)
                } else {
                    irisDriveDebugLog("Iris Drive FileProvider domain registered")
                    completion(.registered)
                }
            }
        }
    }
}

private func shouldRepairFileProviderRegistration(
    _ existingDomain: NSFileProviderDomain,
    currentIdentity: String
) -> Bool {
    _ = existingDomain
    return IrisDriveFileProviderLifecycle.shouldResetExistingDomain(
        domainExists: true,
        storedIdentity: storedFileProviderRegistrationIdentity(),
        currentIdentity: currentIdentity
    )
}

private func repairFileProviderRegistration(
    existingDomain: NSFileProviderDomain,
    runtime: FileProviderRuntimeConfig,
    currentIdentity: String,
    _ completion: @escaping (FileProviderDomainState) -> Void
) {
    let freshDomain = irisDriveFileProviderDomain(runtime: runtime)
    clearFileProviderRegistrationIdentity()
    clearLocalFileProviderState()
    irisDriveDebugLog("Iris Drive repairing stale FileProvider domain registration")
    let addFreshDomain: (Error?) -> Void = { removeError in
        if let removeError {
            irisDriveDebugLog(
                "Iris Drive FileProvider domain removal before repair failed: \(removeError)"
            )
            completion(.unavailable)
            return
        }
        clearLocalFileProviderState()
        addFreshFileProviderDomain(
            freshDomain,
            currentIdentity: currentIdentity,
            reason: "domain repair",
            completion
        )
    }

    removeFileProviderDomain(
        existingDomain,
        reason: "stale registration repair",
        addFreshDomain
    )
}

private func addFreshFileProviderDomain(
    _ domain: NSFileProviderDomain,
    currentIdentity: String,
    reason: String,
    _ completion: @escaping (FileProviderDomainState) -> Void
) {
    NSFileProviderManager.add(domain) { addError in
        if let addError {
            irisDriveDebugLog("Iris Drive FileProvider \(reason) failed: \(addError)")
            completion(.unavailable)
            return
        }
        markFileProviderRegistrationCurrent(currentIdentity)
        queryFileProviderDomainState { state in
            completion(state == .unavailable ? .registered : state)
        }
    }
}

private func queryFileProviderDomainState(
    _ completion: @escaping (FileProviderDomainState) -> Void
) {
    queryFileProviderDomainStateWithError { state, _ in
        completion(state)
    }
}

private func queryFileProviderDomainStateWithError(
    _ completion: @escaping (FileProviderDomainState, Error?) -> Void
) {
    NSFileProviderManager.getDomainsWithCompletionHandler { domains, error in
        if let error {
            irisDriveDebugLog("Iris Drive FileProvider domain query failed: \(error)")
        }
        guard let domain = domains.first(where: { $0.identifier == irisDriveDomainIdentifier }) else {
            completion(.unavailable, error)
            return
        }

        completion(fileProviderDomainState(for: domain), error)
    }
}

private func fileProviderDomainState(for domain: NSFileProviderDomain) -> FileProviderDomainState {
    irisDriveDebugLog(
        "Iris Drive FileProvider domain state userEnabled=\(domain.userEnabled) " +
        "hidden=\(domain.isHidden) disconnected=\(domain.isDisconnected)"
    )
    return domain.userEnabled ? .registered : .disabled
}

func shouldRepairFileProviderDomain(after error: Error) -> Bool {
    let nsError = error as NSError
    if nsError.domain == NSCocoaErrorDomain && nsError.code == NSFileReadNoPermissionError {
        return true
    }
    if nsError.domain == NSFileProviderErrorDomain && [-2001, -2014].contains(nsError.code) {
        return true
    }
    return false
}
