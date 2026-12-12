// EngineBridge+Media.swift — the shell's transport commands to the page.
//
// A remote command (the Mac's play/pause key, Control Center, the Now Playing
// panel) moves the shell's player, and it also moves the element the engine
// owns: `paused`, `currentTime` and the page's `play`/`pause`/`timeupdate`
// events must agree with what is on screen (ADR 0066).

import Foundation

extension Page {
    /// Hand the engine the picture the platform player shows for `node`, as
    /// straight RGBA8.
    ///
    /// A confined renderer decodes nothing (ADR 0066), so a page's own
    /// `captureStream()` and canvas reads have no picture of their own. The
    /// player copies the frame it shows, and the engine answers the page with
    /// it (ADR 0077). A picture whose bytes do not match its size is dropped.
    func mediaPicture(node: UInt32, width: Int, height: Int, rgba: Data) {
        guard let handle, width > 0, height > 0, rgba.count == width * height * 4 else {
            return
        }
        SFEngineThread.sync {
            rgba.withUnsafeBytes { raw in
                guard let base = raw.baseAddress else { return }
                _ = sf_page_media_picture(
                    handle,
                    node,
                    UInt32(width),
                    UInt32(height),
                    base.assumingMemoryBound(to: UInt8.self),
                    rgba.count
                )
            }
        }
    }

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
