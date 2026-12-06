import Foundation
import ZMarkChecks

// The Swift contract suite as a plain executable, for a Mac with only
// the Command Line Tools: `swift run ZMarkContract` exits non-zero when
// a check fails. The checks themselves live in `ZMarkChecks`, which the
// `ZMarkTests` XCTest suite also runs, on macOS and on the iOS
// simulator (decision 0062).

let (checks, failures) = runContract(log: { print($0) })
print("\(checks - failures)/\(checks) checks passed")
if failures > 0 {
    exit(1)
}
