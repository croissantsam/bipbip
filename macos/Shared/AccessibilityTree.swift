// AccessibilityTree.swift — the engine's accessibility tree, as the shell reads it.
//
// The engine builds the tree (role, name, value, frame, states, live politeness)
// from the live document and its layout, and hands it over as JSON. This file is
// the shell's side of that contract, and the source of the `NSAccessibility`
// elements the view exposes: a node is never guessed from a class name, and a
// document that does not parse yields no tree rather than a wrong one.
//
// Kept free of AppKit so the unit-test target compiles it on its own: the role
// mapping is a string for that reason, and the element itself is built in the
// shell where the window lives.

import CoreGraphics
import Foundation

/// One node of the engine's accessibility tree.
struct AccessibilityNode {
    /// The engine's role name (`button`, `heading`, `text field`, ...).
    let role: String
    /// The accessible name a screen reader speaks.
    let name: String
    /// A form control's edited value, when it has one.
    let value: String?
    /// Border box in engine coordinates (CSS pixels, document space).
    let frame: CGRect
    /// `false` when the element has no box of its own and reports its ancestor's
    /// frame: VoiceOver's highlight is then approximate, and says so.
    let exactFrame: Bool
    /// `off`, `polite` or `assertive`.
    let live: String
    let children: [AccessibilityNode]

    /// The `NSAccessibility` role this node maps to.
    ///
    /// A role the shell does not know is exposed as a group: VoiceOver then
    /// reads its name and its children. Answering `AXUnknown` would stop the
    /// walk at that node and hide everything under it.
    var roleTag: String {
        switch role {
        case "document": return "AXWebArea"
        case "button": return "AXButton"
        case "link": return "AXLink"
        case "heading": return "AXHeading"
        case "paragraph": return "AXParagraph"
        case "text field": return "AXTextField"
        case "checkbox": return "AXCheckBox"
        case "radio button": return "AXRadioButton"
        case "combo box": return "AXPopUpButton"
        case "image": return "AXImage"
        case "list": return "AXList"
        case "list item": return "AXListItem"
        case "navigation": return "AXLandmarkNavigation"
        case "main": return "AXLandmarkMain"
        case "banner": return "AXLandmarkBanner"
        case "content info": return "AXLandmarkContentInfo"
        case "form": return "AXLandmarkForm"
        case "table": return "AXTable"
        case "row": return "AXRow"
        case "cell": return "AXCell"
        case "dialog": return "AXDialog"
        case "progress bar": return "AXProgressIndicator"
        case "slider": return "AXSlider"
        case "separator": return "AXSplitter"
        case "status": return "AXStaticText"
        case "alert": return "AXStaticText"
        default: return "AXGroup"
        }
    }

    /// Parse the engine's JSON tree. `nil` when the string is absent, is not an
    /// object, or carries no role: a node without a role cannot be exposed.
    static func parse(_ json: String?) -> AccessibilityNode? {
        guard let json, let data = json.data(using: .utf8),
              let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return nil
        }
        return node(from: dict)
    }

    private static func node(from dict: [String: Any]) -> AccessibilityNode? {
        guard let role = dict["role"] as? String else { return nil }
        let frameDict = dict["frame"] as? [String: Any]
        let rect = CGRect(
            x: CGFloat((frameDict?["x"] as? NSNumber)?.doubleValue ?? 0),
            y: CGFloat((frameDict?["y"] as? NSNumber)?.doubleValue ?? 0),
            width: CGFloat((frameDict?["width"] as? NSNumber)?.doubleValue ?? 0),
            height: CGFloat((frameDict?["height"] as? NSNumber)?.doubleValue ?? 0)
        )
        let children = (dict["children"] as? [[String: Any]])?.compactMap(node) ?? []
        return AccessibilityNode(
            role: role,
            name: dict["name"] as? String ?? "",
            value: dict["value"] as? String,
            frame: rect,
            exactFrame: (dict["exactFrame"] as? NSNumber)?.boolValue ?? false,
            live: dict["live"] as? String ?? "off",
            children: children
        )
    }

    /// Every node in tree order, this one first.
    func all() -> [AccessibilityNode] {
        var out = [self]
        for child in children {
            out.append(contentsOf: child.all())
        }
        return out
    }
}
