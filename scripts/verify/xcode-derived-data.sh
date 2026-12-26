#!/usr/bin/env bash
# Tries the rule `xcode-derived-data`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

XCODE=$HOME/Library/Developer/Xcode
CACHE=("$XCODE/DerivedData")
AROUND=("$XCODE" "$APP")

make_package() {
  mkdir -p "$APP/Sources/trial" "$APP/Tests/trialTests"
  cd "$APP"
  cat > Package.swift <<'END'
// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "trial",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(url: "https://github.com/apple/swift-argument-parser", from: "1.5.0")
    ],
    targets: [
        .executableTarget(
            name: "trial",
            dependencies: [.product(name: "ArgumentParser", package: "swift-argument-parser")]),
        .testTarget(name: "trialTests"),
    ]
)
END
  cat > Sources/trial/Trial.swift <<'END'
import ArgumentParser

@main
struct Trial: ParsableCommand {
    @Argument var words: [String]
    func run() { print(words.joined(separator: " ")) }
}
END
  cat > Tests/trialTests/WaitingTest.swift <<'END'
import Foundation
import XCTest

final class WaitingTest: XCTestCase {
    func testWaits() throws {
        let hold = try XCTUnwrap(ProcessInfo.processInfo.environment["HOLD"])
        let process = Process()
        process.executableURL = URL(fileURLWithPath: hold)
        try process.run()
        process.waitUntilExit()
    }
}
END
}

xcode() {
  xcodebuild -quiet -scheme trial -destination 'platform=macOS,arch=arm64' "$@"
}

builds() {
  local program
  xcode build
  program=$(compgen -G "$XCODE/DerivedData/*/Build/Products/Debug/trial")
  [ "$("$program" it works)" = "it works" ] || fail "the program does not work"
}

# Xcode hands a variable with this prefix on to the tests, without the prefix.
xcode_tests() {
  TEST_RUNNER_HOLD=$HOLD xcode test
}

begin "Xcode $(version_in "$(xcodebuild -version)")" xcode-derived-data
say "make a package with one dependency"
make_package
xcodebuild -list
builds
mkdir -p "$XCODE/Archives/2026-12-26"
echo 'a build that was shipped' > "$XCODE/Archives/2026-12-26/trial"

is_offered xcode-derived-data
held_while xcode-derived-data xcodebuild xcode_tests
held_while xcode-derived-data Xcode until_released /Applications/Xcode.app/Contents/MacOS/Xcode

clean_all xcode-derived-data
is_emptied

# The program that was built is not tried before it is built again: it lay in DerivedData, and is
# gone with it, as the rule says.
say "the package after it"
builds

passed xcode-derived-data
