// ShellInput.swift — how a key event becomes the engine's key name.
//
// Split out of the view controller (which needs AppKit) so the mapping is
// testable on its own; the controller passes the event's key code and
// characters.

import Foundation

enum ShellInput {
    /// The engine's name for a key event: the literal characters for printable
    /// input, a named key for the ones a text control treats specially.
    static func engineKey(keyCode: UInt16, characters: String?, shift: Bool = false) -> String? {
        switch keyCode {
        case 48: return shift ? "Shift+Tab" : "Tab"
        case 51: return "Backspace"
        case 36, 76: return "Enter"
        case 53: return "Escape"
        case 123: return "ArrowLeft"
        case 124: return "ArrowRight"
        case 125: return "ArrowDown"
        case 126: return "ArrowUp"
        default:
            guard let characters, !characters.isEmpty,
                  characters.unicodeScalars.allSatisfy({ $0.value >= 0x20 && $0.value != 0x7f })
            else { return nil }
            return characters
        }
    }
}
