// ShellInput.swift — how a key event becomes the engine's key name.
//
// Split out of the view controller (which needs AppKit) so the mapping is
// testable on its own; the controller passes the event's key code and
// characters.

import Foundation

enum ShellInput {
    /// The engine's own name for a key event that is not text: a key the
    /// editing model treats specially. `Shift+` marks the ones that extend a
    /// selection. Printable input is not named here — the input context turns
    /// it into text, so an IME can compose it.
    static func namedKey(keyCode: UInt16, shift: Bool = false) -> String? {
        switch keyCode {
        case 48: return shift ? "Shift+Tab" : "Tab"
        case 51: return "Backspace"
        case 36, 76: return "Enter"
        case 53: return "Escape"
        case 123: return shift ? "Shift+ArrowLeft" : "ArrowLeft"
        case 124: return shift ? "Shift+ArrowRight" : "ArrowRight"
        case 125: return shift ? "Shift+ArrowDown" : "ArrowDown"
        case 126: return shift ? "Shift+ArrowUp" : "ArrowUp"
        default: return nil
        }
    }

    /// The engine's name for a key event: the literal characters for printable
    /// input, a named key for the ones a text control treats specially.
    static func engineKey(keyCode: UInt16, characters: String?, shift: Bool = false) -> String? {
        if let named = namedKey(keyCode: keyCode, shift: shift) {
            return named
        }
        guard let characters, !characters.isEmpty,
              characters.unicodeScalars.allSatisfy({ $0.value >= 0x20 && $0.value != 0x7f })
        else { return nil }
        return characters
    }
}
