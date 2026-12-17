// swift-tools-version:5.5
import PackageDescription
let package = Package(
    name: "tauri-plugin-moonkey",
    platforms: [.iOS(.v13)],
    products: [.library(name: "tauri-plugin-moonkey", type: .static, targets: ["tauri-plugin-moonkey"])],
    dependencies: [.package(name: "Tauri", path: "../.tauri/tauri-api")],
    targets: [.target(name: "tauri-plugin-moonkey", dependencies: [.byName(name: "Tauri")], path: "Sources")]
)
