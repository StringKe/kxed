// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "KxedWebView",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [
        .library(name: "KxedWebView", targets: ["KxedWebView"]),
    ],
    targets: [
        .target(
            name: "KxedWebView",
            path: "Sources/KxedWebView"
        ),
    ]
)
