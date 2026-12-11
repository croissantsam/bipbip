// EngineBridge+Media.swift — the shell's transport commands to the page.
//
// A remote command (the Mac's play/pause key, Control Center, the Now Playing
// panel) moves the shell's player, and it also moves the element the engine
// owns: `paused`, `currentTime` and the page's `play`/`pause`/`timeupdate`
// events must agree with what is on screen (ADR 0066).

import Foundation

extension Page {
    /// Drive one media element of the document: `play`, `pause` or `seek` to
    /// `value` seconds. Answers whether the element took it; a node that is not
    /// media answers false.
    @discardableResult
    func mediaCommand(node: UInt32, command: String, value: Double = 0) -> Bool {
        guard let handle else { return false }
        return SFEngineThread.sync {
            var accepted = false
            let status = command.withCString {
                sf_page_media_command(handle, node, $0, value, &accepted)
            }
            return status.code == 0 && accepted
        }
    }
}
