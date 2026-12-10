// AccessibilityTreeTests.swift — the engine's accessibility JSON, as the shell
// reads it.
//
// These tests never launch NSApp: the model is plain Foundation plus CoreGraphics,
// so they check that a role, a name and a frame survive the trip from the engine
// to the node the shell exposes.

import CoreGraphics
import XCTest

final class AccessibilityTreeTests: XCTestCase {
    /// The exact shape `AccessibilityTree::to_json` writes for one button.
    private let button = """
    {"node":5,"role":"button","level":null,"name":"Save draft","value":null,
     "text":"Save draft","frame":{"x":10,"y":10,"width":120,"height":40},
     "exactFrame":true,"live":"off",
     "states":{"disabled":false,"required":false,"invalid":false,
               "checked":null,"expanded":null,"pressed":null,"selected":null},
     "children":[]}
    """

    func testAButtonNodeKeepsItsRoleAndName() throws {
        let node = try XCTUnwrap(AccessibilityNode.parse(button))
        XCTAssertEqual(node.role, "button")
        XCTAssertEqual(node.name, "Save draft")
        XCTAssertEqual(node.roleTag, "AXButton", "VoiceOver gets a button, not a group")
        XCTAssertEqual(node.frame, CGRect(x: 10, y: 10, width: 120, height: 40))
        XCTAssertTrue(node.exactFrame)
        XCTAssertEqual(node.live, "off")
        XCTAssertTrue(node.children.isEmpty)
    }

    func testChildrenComeBackInTreeOrder() throws {
        let json = """
        {"node":1,"role":"document","name":"A page","frame":{"x":0,"y":0,"width":600,"height":400},
         "exactFrame":true,"live":"off","children":[
           {"node":2,"role":"heading","name":"Title","frame":{"x":0,"y":0,"width":600,"height":30},
            "exactFrame":true,"live":"off","children":[]},
           {"node":3,"role":"link","name":"Read more","value":"https://a.test/",
            "frame":{"x":0,"y":30,"width":90,"height":20},"exactFrame":true,"live":"polite",
            "children":[]}
         ]}
        """
        let root = try XCTUnwrap(AccessibilityNode.parse(json))
        XCTAssertEqual(root.roleTag, "AXWebArea")
        XCTAssertEqual(root.all().map(\.role), ["document", "heading", "link"])
        XCTAssertEqual(root.children[1].roleTag, "AXLink")
        XCTAssertEqual(root.children[1].value, "https://a.test/")
        XCTAssertEqual(root.children[1].live, "polite")
    }

    func testAnUnknownRoleIsStillAReadableGroup() throws {
        let json = """
        {"role":"bogus-role","name":"Something","frame":{"x":1,"y":2,"width":3,"height":4},
         "children":[{"role":"button","name":"Inside","frame":{"x":1,"y":2,"width":3,"height":4},
                      "children":[]}]}
        """
        let node = try XCTUnwrap(AccessibilityNode.parse(json))
        XCTAssertEqual(node.roleTag, "AXGroup")
        XCTAssertEqual(node.children.count, 1, "its children are not lost to the unknown role")
        XCTAssertFalse(node.exactFrame, "an absent exactFrame is not an exact frame")
    }

    func testAFoldedInlineBoxKeepsItsAncestorsFrameAndItsOwnRole() throws {
        // An inline box folded into a paragraph reports its ancestor's frame and
        // says the frame is not exact: it is still exposed, and the shell must
        // not drop it for the approximation.
        let json = """
        {"role":"text field","name":"Email","value":"a@b.test",
         "frame":{"x":4,"y":8,"width":200,"height":20},"exactFrame":false,
         "live":"off","children":[]}
        """
        let node = try XCTUnwrap(AccessibilityNode.parse(json))
        XCTAssertEqual(node.roleTag, "AXTextField")
        XCTAssertEqual(node.value, "a@b.test")
        XCTAssertFalse(node.exactFrame, "the shell knows the frame is the ancestor's")
        XCTAssertEqual(node.frame.width, 200)
    }

    func testAMalformedTreeYieldsNothing() {
        XCTAssertNil(AccessibilityNode.parse(nil))
        XCTAssertNil(AccessibilityNode.parse("not json"))
        XCTAssertNil(AccessibilityNode.parse("{}"), "a node with no role is not exposed")
    }
}
