import XCTest

final class ShellGeometryTests: XCTestCase {
    func testEnginePointFlipsTheVerticalAxis() {
        let surface = CGSize(width: 800, height: 600)
        let p = ShellGeometry.enginePoint(viewPoint: CGPoint(x: 10, y: 20), surface: surface)
        XCTAssertEqual(p.x, 10)
        XCTAssertEqual(p.y, 580)
    }

    func testTheEdgesCorrespond() {
        let surface = CGSize(width: 800, height: 600)
        XCTAssertEqual(ShellGeometry.enginePoint(viewPoint: .zero, surface: surface).y, 600)
        XCTAssertEqual(
            ShellGeometry.enginePoint(viewPoint: CGPoint(x: 0, y: 600), surface: surface).y,
            0
        )
    }

    func testAnEmptySurfaceMapsToTheOrigin() {
        XCTAssertEqual(
            ShellGeometry.enginePoint(viewPoint: CGPoint(x: 4, y: 4), surface: .zero),
            .zero
        )
    }

    func testScrollIsClampedToTheDocument() {
        XCTAssertEqual(
            ShellGeometry.clampedScroll(-10, contentHeight: 2000, viewportHeight: 600),
            0
        )
        XCTAssertEqual(
            ShellGeometry.clampedScroll(100, contentHeight: 2000, viewportHeight: 600),
            100
        )
        XCTAssertEqual(
            ShellGeometry.clampedScroll(5000, contentHeight: 2000, viewportHeight: 600),
            1400
        )
        XCTAssertEqual(
            ShellGeometry.clampedScroll(50, contentHeight: 400, viewportHeight: 600),
            0,
            "a document shorter than the viewport does not scroll"
        )
    }

    func testWheelNotchesBecomePixels() {
        XCTAssertEqual(ShellGeometry.scrollDelta(hasPreciseDeltas: true, deltaY: 3), 3)
        XCTAssertEqual(ShellGeometry.scrollDelta(hasPreciseDeltas: false, deltaY: 1), 24)
        XCTAssertEqual(ShellGeometry.scrollDelta(hasPreciseDeltas: false, deltaY: -2), -48)
    }

    func testBackingScaleIsUsable() {
        XCTAssertEqual(ShellGeometry.clampedScale(2), 2)
        XCTAssertEqual(ShellGeometry.clampedScale(0), 1, "a window not on a display reports 0")
        XCTAssertEqual(ShellGeometry.clampedScale(.nan), 1)
        XCTAssertEqual(ShellGeometry.clampedScale(4), 3)
    }
}
