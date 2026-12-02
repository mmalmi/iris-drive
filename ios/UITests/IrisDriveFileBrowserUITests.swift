import XCTest

extension IrisDriveIOSUITests {
    func testBrowseCreateAndReturnToFolder() throws {
        let app = launchApp(environment: try isolatedBaseEnvironment())
        let files = tabButton("Files", in: app)
        if !files.exists {
            let create = app.buttons["welcomeCreateProfile"]
            XCTAssertTrue(create.waitForExistence(timeout: 10), app.debugDescription)
            create.tap()
            app.buttons["createProfileSubmit"].tap()
        }
        XCTAssertTrue(files.waitForExistence(timeout: 20), app.debugDescription)
        XCTAssertTrue(files.isSelected)
        XCTAssertTrue(app.navigationBars["My Drive"].exists)

        let folder = "Trip " + UUID().uuidString.prefix(8)
        let add = app.buttons["addDriveItem"]
        XCTAssertTrue(add.waitForExistence(timeout: 15))
        add.tap()
        app.buttons["Create folder"].tap()
        let field = app.textFields["Folder name"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.typeText(folder)
        app.buttons["Create"].tap()

        let row = app.buttons["driveItem-\(folder)"]
        XCTAssertTrue(row.waitForExistence(timeout: 15), app.debugDescription)
        row.tap()
        XCTAssertTrue(app.navigationBars[folder].waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["This folder is empty"].waitForExistence(timeout: 10))
        add.tap()
        app.buttons["Upload file"].tap()
        let cancel = app.buttons["Cancel"].firstMatch
        XCTAssertTrue(cancel.waitForExistence(timeout: 10), app.debugDescription)
        cancel.tap()
        XCTAssertTrue(app.navigationBars[folder].waitForExistence(timeout: 5))
        app.navigationBars[folder].buttons["My Drive"].tap()
        XCTAssertTrue(row.waitForExistence(timeout: 5), app.debugDescription)
    }

    func testMyDriveShowsSyncStatusWithoutMobilePauseControls() throws {
        let app = launchApp()
        ensureMyDriveReady(in: app)

        openDriveDetails(in: app)
        for _ in 0..<6 where !app.staticTexts["Sync"].exists {
            app.swipeUp()
        }
        XCTAssertTrue(app.staticTexts["Sync"].exists, app.debugDescription)
        XCTAssertFalse(app.buttons["Pause sync"].exists)
        XCTAssertFalse(app.buttons["Resume sync"].exists)
    }

    func openDriveDetails(in app: XCUIApplication) {
        if app.navigationBars["Drive details"].exists { return }
        let details = app.buttons["driveDetails"]
        XCTAssertTrue(details.waitForExistence(timeout: 5), app.debugDescription)
        details.tap()
    }
}
