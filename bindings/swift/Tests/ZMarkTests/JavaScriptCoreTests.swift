#if canImport(JavaScriptCore)
import JavaScriptCore
import XCTest

/// Answers whether WebAssembly is available in a `JSContext`, the
/// JavaScriptCore an app embeds outside a web view (decision 0062).
/// The answer decides which binding such an app uses: where WebAssembly
/// is missing, it uses the Swift binding, which the cross-binding suite
/// proves renders the same output.
final class JavaScriptCoreTests: XCTestCase {
    /// A module with one export, `add(i32, i32) -> i32`.
    private static let probe = """
        (() => {
          if (typeof WebAssembly !== "object") return "no WebAssembly object";
          try {
            const bytes = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 7, 1, 96, 2, 127, 127, 1,
              127, 3, 2, 1, 0, 7, 7, 1, 3, 97, 100, 100, 0, 0, 10, 9, 1, 7, 0, 32, 0, 32, 1, 106, 11]);
            const instance = new WebAssembly.Instance(new WebAssembly.Module(bytes));
            return "add(2, 3) = " + instance.exports.add(2, 3);
          } catch (error) {
            return "instantiation failed: " + error;
          }
        })()
        """

    func testWebAssemblyInJSContext() throws {
        let context = try XCTUnwrap(JSContext())
        let answer = try XCTUnwrap(context.evaluateScript(Self.probe)?.toString())
        #if targetEnvironment(simulator)
        let platform = "the iOS simulator"
        #elseif os(macOS)
        let platform = "macOS"
        #else
        let platform = "this platform"
        #endif
        print("JavaScriptCore in a JSContext on \(platform): \(answer)")
        XCTAssertFalse(answer.isEmpty)
    }
}
#endif
