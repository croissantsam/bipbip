import XCTest

final class TextRunTests: XCTestCase {
    func testParsesAClippedRunWithItsFaceAndTracking() throws {
        let json = """
        [{"x":1.5,"y":20,"size":16,"family":"Helvetica","weight":700,"italic":true,
          "r":1,"g":2,"b":3,"ls":2,"ws":5,"text":"Bonjour","clip":[0,0,100,50,8]}]
        """
        let run = try XCTUnwrap(TextRun.parse(json).first)
        XCTAssertEqual(run.x, 1.5)
        XCTAssertEqual(run.y, 20)
        XCTAssertEqual(run.size, 16)
        XCTAssertEqual(run.family, "Helvetica")
        XCTAssertEqual(run.weight, 700)
        XCTAssertTrue(run.italic)
        XCTAssertEqual(run.r, 1)
        XCTAssertEqual(run.text, "Bonjour")
        XCTAssertEqual(run.letterSpacing, 2)
        XCTAssertEqual(run.wordSpacing, 5)
        let clip = try XCTUnwrap(run.clip)
        XCTAssertEqual(clip, CGRect(x: 0, y: 0, width: 100, height: 50))
        XCTAssertEqual(run.clipRadius, 8)
    }

    func testAnUnclippedRunHasNoClipAndNoTracking() throws {
        let json = #"[{"x":0,"y":10,"size":12,"color":0,"text":"hi","clip":null}]"#
        let run = try XCTUnwrap(TextRun.parse(json).first)
        XCTAssertNil(run.clip)
        XCTAssertEqual(run.clipRadius, 0)
        XCTAssertEqual(run.letterSpacing, 0)
        XCTAssertEqual(run.wordSpacing, 0)
        XCTAssertEqual(run.family, "", "an absent family means the system font")
        XCTAssertEqual(run.weight, 400)
    }

    func testMalformedInputYieldsNoRuns() {
        XCTAssertTrue(TextRun.parse(nil).isEmpty)
        XCTAssertTrue(TextRun.parse("not json").isEmpty)
        XCTAssertTrue(TextRun.parse("{}").isEmpty)
        // A run without its mandatory geometry is dropped, not crashed on.
        XCTAssertTrue(TextRun.parse(#"[{"x":1,"y":2,"text":"no size"}]"#).isEmpty)
    }

    func testChannelValuesAreClamped() throws {
        let json = #"[{"x":0,"y":0,"size":10,"r":999,"g":-4,"b":128,"text":"x"}]"#
        let run = try XCTUnwrap(TextRun.parse(json).first)
        XCTAssertEqual(run.r, 255)
        XCTAssertEqual(run.g, 0)
        XCTAssertEqual(run.b, 128)
    }
}
