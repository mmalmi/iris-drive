import Foundation

precondition(IrisDriveDeviceModel.label(identifier: "iPhone18,3", family: "iPhone") == "iPhone 17")
precondition(IrisDriveDeviceModel.label(identifier: "iPhone18,1", family: "iPhone") == "iPhone 17 Pro")
precondition(IrisDriveDeviceModel.label(identifier: "iPhone99,1", family: "iPhone") == "iPhone")
precondition(IrisDriveDeviceModel.label(identifier: "", family: "iPad") == "iPad")

let checked: [String: Any] = ["verified": true, "tag": "v0.1.43", "available": false, "asset": "Drive.app.tar.gz"]
let check = try IrisDriveUpdateCheck(checked)
precondition(check.statusText == "Newest release seen: v0.1.43")
var newer = checked
newer["available"] = true
let update = try IrisDriveUpdateCheck(newer)
precondition(update.statusText == "Update v0.1.43 available")
for key in ["verified", "available", "tag"] {
    var partial = checked
    partial.removeValue(forKey: key)
    precondition((try? IrisDriveUpdateCheck(partial)) == nil)
}
var unverified = checked
unverified["verified"] = false
precondition((try? IrisDriveUpdateCheck(unverified)) == nil)
let failed = ["error": "No current peer observation"]
do {
    _ = try IrisDriveUpdateCheck(failed)
    preconditionFailure("An inconclusive check cannot report a release")
} catch {
    precondition(error.localizedDescription == "No current peer observation")
}

let downloadingJson = """
{"step":"downloading","active":true,"busy":true,"title":"Downloading v0.1.55… 55%","detail":"38 MB of 69 MB","progress":0.55,"primaryAction":"","primaryLabel":"","secondaryAction":"","secondaryLabel":"","quit":false,"downloadPath":""}
"""
let downloading = try JSONDecoder().decode(DesktopUpdateView.self, from: Data(downloadingJson.utf8))
precondition(downloading.active && downloading.busy && !downloading.isFailed)
precondition(downloading.title == "Downloading v0.1.55… 55%" && downloading.detail == "38 MB of 69 MB")
precondition(downloading.progress == 0.55)

let failedJson = """
{"step":"failed","active":true,"busy":false,"title":"Couldn't install the update.","detail":"Administrator install was cancelled","progress":null,"primaryAction":"retry","primaryLabel":"Retry","secondaryAction":"show_file","secondaryLabel":"Show in Finder","quit":false,"downloadPath":"/tmp/Iris Drive.app"}
"""
let failedView = try JSONDecoder().decode(DesktopUpdateView.self, from: Data(failedJson.utf8))
precondition(failedView.isFailed && failedView.primaryLabel == "Retry" && failedView.secondaryLabel == "Show in Finder")

print("APPLE_STATUS_TESTS_OK")
