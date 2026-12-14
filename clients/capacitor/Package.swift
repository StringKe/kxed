// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "KxedCapacitorPlugin",
    platforms: [
        .iOS(.v15),
        .macOS(.v13),
    ],
    products: [
        .library(
            name: "KxedCapacitorPlugin",
            targets: ["KxedCapacitorPlugin"]
        ),
    ],
    targets: [
        .target(
            name: "KxedCapacitorPlugin",
            path: "ios/Sources/KxedCapacitorPlugin"
        ),
        .testTarget(
            name: "KxedCapacitorPluginTests",
            dependencies: ["KxedCapacitorPlugin"],
            path: "ios/Tests/KxedCapacitorPluginTests"
        ),
    ]
)
