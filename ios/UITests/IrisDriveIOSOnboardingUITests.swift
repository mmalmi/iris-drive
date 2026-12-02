import XCTest

extension IrisDriveIOSUITests {
    func testWelcomeRoutesWithoutSetupTitle() throws {
        let app = launchApp(environment: try isolatedBaseEnvironment())
        XCTAssertFalse(app.navigationBars["Setup"].exists)
        XCTAssertTrue(app.descendants(matching: .any)["brandLogo"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["Iris Drive"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["welcomeCreateProfile"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["welcomeCreateProfile"].label.contains("Create profile"))
        XCTAssertTrue(app.buttons["welcomeSignIn"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["welcomeSignIn"].label.contains("Sign in"))

        XCTAssertFalse(app.buttons["openRemoteSigner"].exists)

        app.buttons["welcomeCreateProfile"].tap()
        XCTAssertTrue(app.navigationBars["Create profile"].waitForExistence(timeout: 5))

        app.terminate()
        app.launch()
        app.buttons["welcomeSignIn"].tap()
        let awaitingApproval = app.descendants(matching: .any)["awaitingApprovalView"]
        XCTAssertTrue(awaitingApproval.waitForExistence(timeout: 15), app.debugDescription)
        let openRecoveryPhrase = app.buttons["openRecoveryPhrase"]
        for _ in 0..<4 where !openRecoveryPhrase.isHittable {
            awaitingApproval.swipeUp()
        }
        XCTAssertTrue(openRecoveryPhrase.waitForExistence(timeout: 5), app.debugDescription)
        XCTAssertTrue(openRecoveryPhrase.label.contains("Restore from recovery phrase"))
        let openSecretKey = app.buttons["openSecretKey"]
        for _ in 0..<4 where !openSecretKey.isHittable {
            awaitingApproval.swipeUp()
        }
        XCTAssertTrue(openSecretKey.waitForExistence(timeout: 5), app.debugDescription)
        XCTAssertTrue(openSecretKey.isHittable, openSecretKey.debugDescription)
        XCTAssertTrue(openSecretKey.label.contains("Restore from secret key"))
        let copyRequestLink = app.buttons["copyRequestLink"]
        let deadline = Date().addingTimeInterval(5)
        while Date() < deadline, !copyRequestLink.exists, !awaitingApproval.exists {
            RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        }
        XCTAssertTrue(copyRequestLink.exists || awaitingApproval.exists)
    }

    func testRemoteSignerFromExistingAccount() throws {
        let app = launchApp(environment: try isolatedBaseEnvironment())
        app.buttons["welcomeSignIn"].tap()
        let awaiting = app.descendants(matching: .any)["awaitingApprovalView"]
        XCTAssertTrue(awaiting.waitForExistence(timeout: 15))
        let signer = app.buttons["openRemoteSigner"]
        for _ in 0..<4 where !signer.isHittable { awaiting.swipeUp() }
        XCTAssertTrue(signer.isHittable, app.debugDescription)
        signer.tap()
        XCTAssertTrue(app.secureTextFields["remoteSignerInput"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["remoteSignerSubmit"].isEnabled)
    }

    func testLinkThisDeviceFromWelcome() throws {
        let app = launchApp(environment: try isolatedBaseEnvironment())

        app.buttons["welcomeSignIn"].tap()

        let copyRequestLink = app.buttons["copyRequestLink"]
        let awaitingApproval = app.descendants(matching: .any)["awaitingApprovalView"]
        let deadline = Date().addingTimeInterval(30)
        while Date() < deadline {
            if awaitingApproval.exists || copyRequestLink.exists {
                return
            }
            RunLoop.current.run(until: Date().addingTimeInterval(0.25))
        }
        XCTFail(app.debugDescription)
    }

    func testAwaitingApprovalViewVisible() throws {
        let app = launchApp()

        let awaitingApproval = app.descendants(matching: .any)["awaitingApprovalView"]
        XCTAssertTrue(awaitingApproval.waitForExistence(timeout: 15), app.debugDescription)
        XCTAssertTrue(app.buttons["awaitingApprovalBack"].isHittable, app.debugDescription)
        XCTAssertFalse(app.buttons["Start over"].exists, app.debugDescription)
    }

    func testSettingsLogoutRequiresConfirmation() throws {
        let app = launchApp(environment: try isolatedBaseEnvironment())
        ensureMyDriveReady(in: app)
        app.openDriveMenu()
        let settings = app.buttons["Settings"]
        let logout = app.buttons["Log out"]
        let confirmation = app.alerts["Log out of Iris Drive on this device?"]
        settings.tap()
        makeHittable(logout, in: app)
        logout.tap()
        XCTAssertTrue(confirmation.waitForExistence(timeout: 5), app.debugDescription)
        confirmation.buttons["Cancel"].tap()
        XCTAssertTrue(app.navigationBars["Settings"].exists, app.debugDescription)
        logout.tap()
        confirmation.buttons["Log out"].tap()
        XCTAssertTrue(app.buttons["welcomeSignIn"].waitForExistence(timeout: 15), app.debugDescription)
        app.terminate()
        app.launch()
        XCTAssertTrue(app.buttons["welcomeSignIn"].waitForExistence(timeout: 15), app.debugDescription)
    }

    func testCancelSignInRequestRequiresConfirmation() throws {
        let app = launchApp(environment: try isolatedBaseEnvironment())
        app.buttons["welcomeSignIn"].tap()
        let awaitingApproval = app.descendants(matching: .any)["awaitingApprovalView"]
        XCTAssertTrue(awaitingApproval.waitForExistence(timeout: 15), app.debugDescription)
        let back = app.buttons["awaitingApprovalBack"]
        XCTAssertTrue(back.isHittable, app.debugDescription)
        back.tap()
        let confirmation = app.alerts["Cancel this sign-in request?"]
        XCTAssertTrue(confirmation.waitForExistence(timeout: 5), app.debugDescription)
        confirmation.buttons["Keep waiting"].tap()
        XCTAssertTrue(awaitingApproval.exists, app.debugDescription)
        back.tap()
        confirmation.buttons["Cancel request"].tap()
        XCTAssertTrue(app.buttons["welcomeSignIn"].waitForExistence(timeout: 15), app.debugDescription)
        app.terminate()
        app.launch()
        XCTAssertTrue(app.buttons["welcomeSignIn"].waitForExistence(timeout: 15), app.debugDescription)
    }

    func testSignInStartsJoinRequest() throws {
        let app = launchApp(environment: try isolatedBaseEnvironment())

        app.buttons["welcomeSignIn"].tap()

        let copyRequestLink = app.buttons["copyRequestLink"]
        let awaitingApproval = app.descendants(matching: .any)["awaitingApprovalView"]
        let deadline = Date().addingTimeInterval(5)
        while Date() < deadline, !copyRequestLink.exists, !awaitingApproval.exists {
            RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        }
        XCTAssertTrue(copyRequestLink.exists || awaitingApproval.exists)
    }

    func testCreateProfileFromWelcome() throws {
        let app = launchApp()

        app.buttons["welcomeCreateProfile"].tap()
        app.buttons["createProfileSubmit"].tap()

        XCTAssertTrue(tabButton("My Drive", in: app).waitForExistence(timeout: 15))
    }

    func testCreateProfileWithUsernameCanSkipProfilePhoto() throws {
        let app = launchApp()

        app.buttons["welcomeCreateProfile"].tap()
        let username = app.textFields["createUsername"]
        XCTAssertTrue(username.waitForExistence(timeout: 5))
        username.tap()
        username.typeText("Ada")
        app.buttons["createProfileSubmit"].tap()

        XCTAssertTrue(app.navigationBars["Profile photo"].waitForExistence(timeout: 5))
        let photoSubmit = app.buttons["createPhotoSubmit"]
        XCTAssertTrue(photoSubmit.waitForExistence(timeout: 5), app.debugDescription)
        photoSubmit.tap()
        if !tabButton("My Drive", in: app).waitForExistence(timeout: 8), photoSubmit.exists {
            photoSubmit.tap()
        }

        XCTAssertTrue(tabButton("My Drive", in: app).waitForExistence(timeout: 20), app.debugDescription)
    }
}
