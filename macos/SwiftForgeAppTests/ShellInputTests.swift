import XCTest

final class ShellInputTests: XCTestCase {
    func testNamedKeys() {
        XCTAssertEqual(ShellInput.engineKey(keyCode: 51, characters: "\u{8}"), "Backspace")
        XCTAssertEqual(ShellInput.engineKey(keyCode: 36, characters: "\r"), "Enter")
        XCTAssertEqual(ShellInput.engineKey(keyCode: 76, characters: "\r"), "Enter")
        XCTAssertEqual(ShellInput.engineKey(keyCode: 53, characters: "\u{1b}"), "Escape")
        XCTAssertEqual(ShellInput.engineKey(keyCode: 123, characters: nil), "ArrowLeft")
        XCTAssertEqual(ShellInput.engineKey(keyCode: 124, characters: nil), "ArrowRight")
        XCTAssertEqual(ShellInput.engineKey(keyCode: 125, characters: nil), "ArrowDown")
        XCTAssertEqual(ShellInput.engineKey(keyCode: 126, characters: nil), "ArrowUp")
    }

    func testPrintableCharactersArePassedThrough() {
        XCTAssertEqual(ShellInput.engineKey(keyCode: 0, characters: "a"), "a")
        XCTAssertEqual(ShellInput.engineKey(keyCode: 0, characters: "é"), "é")
        XCTAssertEqual(ShellInput.engineKey(keyCode: 0, characters: " "), " ")
    }

    func testTabAndShiftTabAreNamedKeys() {
        XCTAssertEqual(ShellInput.engineKey(keyCode: 48, characters: "\t"), "Tab")
        XCTAssertEqual(
            ShellInput.engineKey(keyCode: 48, characters: "\t", shift: true),
            "Shift+Tab"
        )
    }

    func testShiftArrowsExtendASelectionAndTextIsNotNamed() {
        // Shift+arrow is the engine's name for extending a selection; a plain
        // printable key is not a named key, so an IME can compose it.
        XCTAssertEqual(
            ShellInput.namedKey(keyCode: 123, shift: true),
            "Shift+ArrowLeft"
        )
        XCTAssertEqual(
            ShellInput.namedKey(keyCode: 124, shift: true),
            "Shift+ArrowRight"
        )
        XCTAssertNil(ShellInput.namedKey(keyCode: 0))
    }

    func testControlCharactersAreNotTyped() {
        XCTAssertNil(ShellInput.engineKey(keyCode: 0, characters: "\u{7f}"))
        XCTAssertNil(ShellInput.engineKey(keyCode: 0, characters: nil))
        XCTAssertNil(ShellInput.engineKey(keyCode: 0, characters: ""))
    }
}
