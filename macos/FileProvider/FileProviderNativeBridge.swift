import Foundation

@_silgen_name("iris_drive_macos_provider_run_json")
private func irisDriveMacosProviderRunJson(
    _ configDir: UnsafePointer<CChar>,
    _ argsJson: UnsafePointer<CChar>,
    _ timeoutSecs: UInt64
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_string_free")
private func irisDriveProviderStringFree(_ value: UnsafeMutablePointer<CChar>?)

private struct NativeMacOSProviderEnvelope: Decodable {
    let okJson: String?
    let error: String?

    enum CodingKeys: String, CodingKey {
        case okJson = "ok_json"
        case error
    }
}

func invokeNativeMacOSProvider(
    configDirectory: String,
    arguments: [String],
    timeoutSeconds: UInt64
) throws -> Data {
    let argsData = try JSONSerialization.data(withJSONObject: arguments)
    guard let argsJson = String(data: argsData, encoding: .utf8) else {
        throw NSError(
            domain: "to.iris.drive.macos.FileProvider",
            code: 1,
            userInfo: [NSLocalizedDescriptionKey: "failed to encode provider arguments"]
        )
    }
    let rawPointer = configDirectory.withCString { configPtr in
        argsJson.withCString { argsPtr in
            irisDriveMacosProviderRunJson(configPtr, argsPtr, timeoutSeconds)
        }
    }
    guard let rawPointer else {
        throw NSError(
            domain: "to.iris.drive.macos.FileProvider",
            code: 2,
            userInfo: [NSLocalizedDescriptionKey: "in-process provider returned null response"]
        )
    }
    defer { irisDriveProviderStringFree(rawPointer) }
    let rawData = Data(String(cString: rawPointer).utf8)
    let envelope = try JSONDecoder().decode(NativeMacOSProviderEnvelope.self, from: rawData)
    if let error = envelope.error, !error.isEmpty {
        throw NSError(
            domain: "to.iris.drive.macos.FileProvider",
            code: 3,
            userInfo: [NSLocalizedDescriptionKey: error]
        )
    }
    guard let okJson = envelope.okJson else {
        throw NSError(
            domain: "to.iris.drive.macos.FileProvider",
            code: 4,
            userInfo: [NSLocalizedDescriptionKey: "in-process provider response missing payload"]
        )
    }
    return Data(okJson.utf8)
}
