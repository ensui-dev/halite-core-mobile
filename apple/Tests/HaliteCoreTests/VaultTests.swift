import Foundation
import XCTest
@testable import HaliteCore

/// The generated bindings against the real Rust library (the macOS slice).
final class VaultTests: XCTestCase {
    let link = "otpauth://totp/GitHub:me@example.net?secret=JBSWY3DPEHPK3PXP&issuer=GitHub"
    let passphrase = "correct horse battery staple"

    func tempDir() -> String {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        return url.path
    }

    func testCreateLockAndUnlock() throws {
        let store = VaultStore(dir: tempDir())
        let key = try newDataKey()
        let vault = try store.create(dataKey: key, wrappedKey: Data("wrapped by the Keychain".utf8))
        let id = try vault.addLink(link: Data(link.utf8))
        XCTAssertEqual(try vault.backupNeed(), .first)
        XCTAssertEqual(try vault.accounts(query: "").first?.title, "GitHub")
        XCTAssertEqual(try vault.codes(unixTime: 59).first?.id, id)

        vault.lock()
        XCTAssertTrue(vault.isLocked())
        XCTAssertThrowsError(try vault.accounts(query: "")) { error in
            guard case CoreError.Locked = error else { return XCTFail("\(error)") }
        }
        let again = try store.open(dataKey: key)
        XCTAssertEqual(try again.accounts(query: "git").count, 1)
        XCTAssertThrowsError(try store.open(dataKey: try newDataKey()))
    }

    func testBackupAndRestore() throws {
        let vault = try VaultStore(dir: tempDir()).create(dataKey: try newDataKey(), wrappedKey: Data([1]))
        _ = try vault.addLink(link: Data(link.utf8))
        let file = try vault.backup(passphrase: Data(passphrase.utf8))
        XCTAssertThrowsError(try openBackup(file: file, passphrase: Data("not the passphrase".utf8)))
        let contents = try openBackup(file: file, passphrase: Data(passphrase.utf8))
        XCTAssertEqual(contents.count(), 1)
        let restored = try VaultStore(dir: tempDir()).createRestored(
            dataKey: try newDataKey(), wrappedKey: Data([2]), backup: contents)
        XCTAssertEqual(try restored.backupNeed(), .none)
    }
}
