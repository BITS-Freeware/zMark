import XCTest
import ZMarkChecks

/// The Swift contract suite under XCTest, so it runs wherever XCTest
/// does: `swift test` on macOS and `xcodebuild test` on the iOS
/// simulator (decision 0062).
final class ContractTests: XCTestCase {
    func testContract() {
        var lines: [String] = []
        let (checks, failures) = runContract(log: { lines.append($0) })
        for line in lines where !line.hasPrefix("ok - ") {
            XCTFail(line)
        }
        XCTAssertGreaterThan(checks, 0)
        XCTAssertEqual(failures, 0, "\(failures) of \(checks) contract checks failed")
    }
}
