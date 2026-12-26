"""The XCFramework says which architectures its slices hold.

Xcode and Swift Package Manager pick a slice by the architectures its
property list names, so a wrong name hides a library that is there.
bindings/swift/make-xcframework.sh runs here in a copy of the tree with
stand-ins for cargo, rustc, rustup, and lipo, so the test needs no Mac.
"""

import os
import plistlib
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = Path("bindings/swift/make-xcframework.sh")
HEADER = Path("crates/zmark-ffi/include/zmark.h")
NOTICE = Path("tools/data/UNICODE-LICENSE-V3.txt")

# `cargo rustc ... --target TRIPLE ...` leaves a file where the library
# would be; `lipo -create A B -output C` joins two of them.
STAND_INS = {
    "cargo": """
while [ "$1" != --target ]; do shift; done
mkdir -p "target/$2/release"
echo "$2" >"target/$2/release/libzmark_ffi.a"
""",
    "lipo": """
cat "$2" "$3" >"$5.joined"
mv "$5.joined" "$5"
""",
    "rustc": "echo 'host: x86_64-apple-darwin'\n",
    "rustup": "",
}

# What scripts/swift-xcframework.sh builds for a release.
RELEASE = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-apple-ios",
    "aarch64-apple-ios-sim",
    "x86_64-apple-ios",
]


class MakeXcframework(unittest.TestCase):
    def build(self, *triples):
        """Runs the script for `triples`; the framework's directory."""
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        tree = Path(scratch.name)
        for path in (SCRIPT, HEADER, NOTICE):
            (tree / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / path, tree / path)
        tools = tree / "stand-ins"
        tools.mkdir()
        for name, body in STAND_INS.items():
            tool = tools / name
            tool.write_text("#!/bin/sh\nset -eu\n" + body, newline="\n")
            tool.chmod(0o755)
        env = dict(os.environ, PATH=f"{tools}{os.pathsep}{os.environ['PATH']}")
        subprocess.run(
            ["sh", SCRIPT.as_posix(), *triples],
            cwd=tree,
            env=env,
            check=True,
            capture_output=True,
        )
        return tree / "bindings/swift/CZMark.xcframework"

    def slices(self, framework):
        """Each slice's architectures, from the framework's own list and
        from the slice's, which must agree."""
        with open(framework / "Info.plist", "rb") as file:
            libraries = plistlib.load(file)["AvailableLibraries"]
        found = {}
        for library in libraries:
            name = library["LibraryIdentifier"]
            with open(framework / name / "Info.plist", "rb") as file:
                own = plistlib.load(file)
            self.assertEqual(
                own["SupportedArchitectures"], library["SupportedArchitectures"]
            )
            self.assertTrue((framework / name / library["LibraryPath"]).is_file())
            found[name] = library["SupportedArchitectures"]
        return found

    def test_a_release_names_every_architecture(self):
        framework = self.build(*RELEASE)
        self.assertEqual(
            self.slices(framework),
            {
                "macos-arm64_x86_64": ["arm64", "x86_64"],
                "ios-arm64": ["arm64"],
                "ios-arm64_x86_64-simulator": ["arm64", "x86_64"],
            },
        )
        notice = framework / "LICENSE-UNICODE"
        self.assertTrue(notice.is_file() and not notice.is_symlink())
        self.assertEqual(notice.read_bytes(), (ROOT / NOTICE).read_bytes())

    def test_a_build_for_this_machine_names_its_architecture(self):
        framework = self.build()
        self.assertEqual(self.slices(framework), {"macos-x86_64": ["x86_64"]})
        notice = framework / "LICENSE-UNICODE"
        self.assertTrue(notice.is_file() and not notice.is_symlink())
        self.assertEqual(notice.read_bytes(), (ROOT / NOTICE).read_bytes())


if __name__ == "__main__":
    unittest.main()
