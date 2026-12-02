# Workplane for iPhone

[Русский](README.ru.md) · **English** · [Project README](../README.en.md)

Workplane is an offline dice editor for iPhone. The SwiftUI interface and SceneKit viewport use the same Rust geometry, dice, SVG, font, and STL code as the desktop app. Local projects share the `.workplane` format.

## Build and install

You need a Mac with Xcode that supports the iOS version on your device, XcodeGen, and Rust installed through rustup. The app runs on iOS 17 or later. Installation uses an Xcode development build.

1. From the repository root, install the Rust targets and generate the Xcode project:

   ```sh
   rustup target add aarch64-apple-ios aarch64-apple-ios-sim
   cd ios
   xcodegen generate
   open Workplane.xcodeproj
   ```

2. Connect and pair the iPhone with Xcode. Enable Developer Mode if Xcode asks for it.
3. Choose the **Workplane** scheme and the paired iPhone as the destination. Under **Signing & Capabilities**, select your development team. Use a unique bundle identifier if your team cannot register the default one.
4. Click **Run**. Xcode builds the Rust library, links it with the app, and installs a signed build on the iPhone.

For a simulator, choose an iPhone destination in Xcode. Apple Silicon uses the simulator target in step 1. On an Intel Mac, also run `rustup target add x86_64-apple-ios`.

## Make and export a die

1. Tap **Add die** and choose one of the 14 presets. New dice start with their standard numbering. Drag the viewport to orbit, pinch to zoom, or tap **Fit model**.
2. Tap a face to open the inspector. Use **Text**, **SVG**, or **Blank** and adjust font, depth, relief, orientation, or placement. **Live preview** updates the model as you edit. Tap **Done** to apply the draft. The editor asks before leaving a modified draft. Loading SVG artwork applies it to the current face.
3. Use **Die actions → Die settings…** to adjust the size, edge rounding, bumpers, font, or position. **Auto-number** replaces face artwork with the preset layout.
4. Tap the folder icon, then **Add font…**, and select a single `.ttf` or `.otf` file from Files. The font appears in both the die and face pickers. Projects embed the fonts used by their marks.
5. The folder menu opens and saves editable `.workplane` projects. The app also restores the last working project on launch. Tap **Share STL** to export the scene and save it to Files or send it to another app.

Other desktop shapes and groups in compatible projects can be displayed and exported on iPhone. Use the desktop editor to create or modify those shapes and Boolean groups. [Detailed dice guide](../docs/dice-en.md)

## Tests

From the repository root, run `cargo test --locked --manifest-path ios/Core/Cargo.toml` for the shared geometry checks and mobile integration tests.
