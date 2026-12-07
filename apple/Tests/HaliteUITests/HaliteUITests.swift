import CryptoKit
import SwiftUI
import XCTest
@testable import HaliteUI

final class IconTests: XCTestCase {
    func testEveryIconDrawsInsidePhosphorsGrid() {
        XCTAssertEqual(HaliteIcon.all.count, 26)
        for icon in HaliteIcon.all {
            XCTAssertFalse(icon.paths.isEmpty, icon.name)
            for p in icon.paths {
                let path = HaliteIconShape(path: p).path(in: CGRect(x: 0, y: 0, width: 256, height: 256))
                let box = path.boundingRect
                XCTAssertFalse(path.isEmpty, icon.name)
                XCTAssertTrue(box.minX >= -0.5 && box.minY >= -0.5 && box.maxX <= 256.5 && box.maxY <= 256.5, "\(icon.name): \(box)")
            }
        }
    }

    func testTheStatusSetComesInBothWeightsAndOfflineInBold() {
        let status: [HaliteIcon] = [
            .checkCircle, .checkCircleFill, .xDiamond, .xDiamondFill, .question, .questionFill, .warning, .warningFill,
            .clock, .clockFill, .circleHalf, .circleHalfFill, .minusSquare, .minusSquareFill, .circle, .circleFill,
            .circleBold, .info, .infoFill,
        ]
        XCTAssertEqual(Set(status.map(\.name)).count, 19)
    }

    func testXDiamondsFillKnocksTheCrossOut() {
        XCTAssertEqual(HaliteIcon.xDiamondFill.paths.map(\.evenOdd), [true])
        XCTAssertEqual(HaliteIcon.xDiamond.paths.map(\.evenOdd), [false])
    }

    func testOnlyBackIsMirroredRightToLeft() {
        XCTAssertEqual(HaliteIcon.all.filter(\.mirrored).map(\.name), ["ArrowLeft"])
    }

    func testTheSameNamesAsAndroid() throws {
        let kt = try String(contentsOf: repo("android/halite-ui-android/src/main/kotlin/sh/halite/ui/HaliteIcons.kt"), encoding: .utf8)
        for icon in HaliteIcon.all {
            XCTAssertTrue(kt.contains("val \(icon.name): ImageVector"), icon.name)
        }
    }
}

final class ThemeTests: XCTestCase {
    func testEveryAppAndThemeHasItsOwnColoursExceptFleetsSharedAccent() {
        var seen = [HaliteColors]()
        for app in HaliteApp.allCases where app != .fleet {
            for mode in HaliteMode.allCases {
                let c = HaliteColors.of(app, mode)
                XCTAssertFalse(seen.contains(c), "\(app) \(mode) repeats another theme")
                seen.append(c)
            }
        }
        XCTAssertEqual(seen.count, 24)
        // D33: Halite Fleet shares Halite Deploy's teal accent (its mark carries the difference).
        for mode in HaliteMode.allCases {
            XCTAssertEqual(HaliteColors.of(.fleet, mode), HaliteColors.of(.deploy, mode))
        }
    }

    /// WCAG 2 contrast of two opaque colours (Color.Resolved's components are linear sRGB).
    private func contrast(_ a: Color, _ b: Color) -> Double {
        func lum(_ c: Color) -> Double {
            let r = c.resolve(in: EnvironmentValues())
            return 0.2126 * Double(r.linearRed) + 0.7152 * Double(r.linearGreen) + 0.0722 * Double(r.linearBlue)
        }
        let (x, y) = (lum(a), lum(b))
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }

    func testEveryButtonIsReadableInEveryAppAndTheme() {
        for app in HaliteApp.allCases {
            for mode in HaliteMode.allCases {
                let colors = HaliteColors.of(app, mode)
                for kind in HaliteButtonStyle.Kind.allCases {
                    for pressed in [false, true] {
                        let look = HaliteButtonStyle.look(kind, colors, pressed: pressed, enabled: true)
                        let behind = look.fill ?? colors.surfacePage
                        XCTAssertGreaterThanOrEqual(contrast(look.label, behind), 4.5, "\(app) \(mode) \(kind) pressed \(pressed)")
                    }
                }
            }
        }
        // The bug this replaces: white on Vault's dark fill.
        XCTAssertLessThan(contrast(.white, HaliteColors.of(.vault, .dark).actionPrimary), 2)
    }

    func testDisabledButtonsUseTheMutedPair() {
        let colors = HaliteColors.of(.vault, .dark)
        for kind in HaliteButtonStyle.Kind.allCases {
            XCTAssertEqual(HaliteButtonStyle.look(kind, colors, pressed: false, enabled: false).label, colors.textMuted)
        }
        XCTAssertEqual(HaliteButtonStyle.look(.primary, colors, pressed: true, enabled: false).fill, colors.borderSubtle)
    }

    func testTheModeFollowsDarkAndContrast() {
        XCTAssertEqual(HaliteMode(dark: false, highContrast: false), .light)
        XCTAssertEqual(HaliteMode(dark: true, highContrast: true), .darkHC)
    }

    func testTheAppsAreAndroidsApps() throws {
        let kt = try String(contentsOf: repo("android/halite-ui-android/src/main/kotlin/sh/halite/ui/HaliteColorTokens.kt"), encoding: .utf8)
        let names = HaliteApp.allCases.map { $0.rawValue.uppercased() }.joined(separator: ", ")
        XCTAssertTrue(kt.contains("enum class HaliteApp { \(names) }"))
    }
}

final class NoticesTests: XCTestCase {
    func testHaliteUIShipsTheIconNoticeUnderTheLicencesHash() throws {
        let notices = try Notices.load(from: Bundle(for: NoticesTests.self))
        XCTAssertEqual(notices.sections.first?.title, "Icons")
        let group = try XCTUnwrap(notices.sections.first?.groups.first)
        XCTAssertEqual("\(group.name) · \(group.licence)", "Phosphor Icons · MIT")
        // Tidied as every notices generator does: \n line ends, no trailing spaces, no blank ends.
        let raw = try String(contentsOf: repo("design/icons/phosphor/LICENSE"), encoding: .utf8)
        let tidy = raw.replacingOccurrences(of: "\r\n", with: "\n").split(separator: "\n", omittingEmptySubsequences: false)
            .map { $0.replacingOccurrences(of: "\\s+$", with: "", options: .regularExpression) }
            .joined(separator: "\n").trimmingCharacters(in: CharacterSet(charactersIn: "\n"))
        let id = SHA256.hash(data: Data(tidy.utf8)).prefix(12).map { String(format: "%02x", $0) }.joined()
        XCTAssertEqual(group.texts, [id])
        XCTAssertEqual(notices.texts(of: group).first, tidy)
    }

    func testSectionsComeInTheDesignsOrderAndSharedTextsOnce() throws {
        let rust = #"{"format":1,"kind":"rust","groups":[{"name":"zeroize","licence":"MIT","packages":[],"texts":["t1"],"notes":[]},{"name":"anyhow","licence":"MIT","packages":[],"texts":["t1"],"notes":[]}],"texts":{"t1":"MIT text"}}"#
        let icons = #"{"format":1,"kind":"icons","groups":[{"name":"Phosphor Icons","licence":"MIT","packages":[],"texts":["t1"],"notes":[]}],"texts":{"t1":"MIT text"}}"#
        let n = try Notices.parse([Data(rust.utf8), Data(icons.utf8)])
        XCTAssertEqual(n.sections.map(\.title), ["Icons", "Rust libraries"])
        XCTAssertEqual(n.sections[1].groups.map(\.name), ["anyhow", "zeroize"])
        XCTAssertEqual(n.texts.count, 1)
    }

    func testAnotherFormatIsAnError() {
        let v2 = #"{"format":2,"kind":"rust","groups":[]}"#
        XCTAssertThrowsError(try Notices.parse([Data(v2.utf8)]))
    }
}

/// A file in the repository, from this test file's place in it.
final class SwipeTintTests: XCTestCase {
    /// Pattern 1's swipe rule: the system's white label on a swipe tint reaches 4.5:1 in every
    /// app and theme, for actions and destructive ones.
    func testSwipeTintsKeepTheWhiteLabelReadable() {
        for app in HaliteApp.allCases {
            for mode in HaliteMode.allCases {
                let colors = HaliteColors.of(app, mode)
                for kind in [HaliteSwipeKind.primary, .danger] {
                    let ratio = contrast(.white, colors.swipeTint(kind, dark: mode.isDark))
                    XCTAssertGreaterThanOrEqual(ratio, 4.5, "\(app) \(mode) \(kind)")
                }
            }
        }
        XCTAssertTrue(HaliteMode.darkHC.isDark)
        XCTAssertFalse(HaliteMode.lightHC.isDark)
    }
}

/// WCAG contrast ratio of two colours.
private func contrast(_ a: Color, _ b: Color) -> Double {
    func luminance(_ c: Color) -> Double {
        let r = c.resolve(in: EnvironmentValues())
        return 0.2126 * Double(r.linearRed) + 0.7152 * Double(r.linearGreen) + 0.0722 * Double(r.linearBlue)
    }
    let (x, y) = (luminance(a), luminance(b))
    return (max(x, y) + 0.05) / (min(x, y) + 0.05)
}

private func repo(_ path: String) -> URL {
    URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent(path)
}
