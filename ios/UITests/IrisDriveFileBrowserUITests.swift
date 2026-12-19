import XCTest

extension IrisDriveIOSUITests {
    func testContentNavigationAndPersistentLayout() throws {
        let environment = try isolatedBaseEnvironment()
        let app = launchApp(environment: environment)
        ensureMyDriveReady(in: app)
        let bar = app.tabBars.firstMatch
        let titles = ["My Drive", "Devices", "Shares", "Backups", "Settings"]
        XCTAssertEqual(bar.buttons.allElementsBoundByIndex.map(\.label), titles)

        let toggle = app.buttons["driveLayout"]
        XCTAssertTrue(toggle.waitForExistence(timeout: 10))
        if toggle.label == "Show list" { toggle.tap() }
        toggle.tap()
        XCTAssertEqual(toggle.label, "Show list")
        let add = app.buttons["addDriveItem"]
        add.tap()
        app.buttons["Create folder"].tap()
        app.textFields["Folder name"].typeText("Grid folder")
        app.buttons["Create"].tap()
        let tile = app.buttons["driveItem-Grid folder"]
        XCTAssertTrue(tile.waitForExistence(timeout: 10))
        let gridShot = XCTAttachment(screenshot: app.screenshot())
        gridShot.name = "My Drive grid"
        gridShot.lifetime = .keepAlways
        self.add(gridShot)
        tile.tap()
        XCTAssertTrue(app.navigationBars["Grid folder"].waitForExistence(timeout: 10))
        app.navigationBars["Grid folder"].buttons.element(boundBy: 0).tap()
        app.openDriveMenu()
        app.buttons["Recent"].tap()
        XCTAssertTrue(app.buttons["driveItem-Grid folder"].waitForExistence(timeout: 10))
        app.buttons["driveItem-Grid folder"].tap()
        XCTAssertTrue(app.navigationBars["Grid folder"].waitForExistence(timeout: 10))
        app.terminate()
        app.launch()
        XCTAssertTrue(toggle.waitForExistence(timeout: 15))
        XCTAssertEqual(toggle.label, "Show list")
        toggle.tap()
        XCTAssertEqual(toggle.label, "Show grid")
        let listShot = XCTAttachment(screenshot: app.screenshot())
        listShot.name = "My Drive list"
        listShot.lifetime = .keepAlways
        self.add(listShot)
    }

    func testBrowseCreateAndReturnToFolder() throws {
        let app = launchApp(environment: try isolatedBaseEnvironment())
        let files = tabButton("My Drive", in: app)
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
        app.openDriveMenu()
        let details = app.buttons["Drive details"]
        XCTAssertTrue(details.waitForExistence(timeout: 5), app.debugDescription)
        details.tap()
    }
}

extension XCUIApplication {
    func openDriveMenu() {
        let done = buttons["closeDriveTool"]
        if done.exists { done.tap() }
        if !tabBars.buttons["My Drive"].isSelected { tabBars.buttons["My Drive"].tap() }
        let menu = buttons["driveMenu"]
        XCTAssertTrue(menu.waitForExistence(timeout: 10), debugDescription)
        menu.tap()
    }

    func openDriveTool(_ title: String) {
        if navigationBars[title].exists { return }
        let tab = tabBars.buttons[title]
        XCTAssertTrue(tab.waitForExistence(timeout: 10), debugDescription)
        tab.tap()
    }
}
