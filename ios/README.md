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
3. Use **Die actions → Die settings…** to adjust the size, edge rounding, bumpers, font, or position. **Generate Blank** adds a separate unmarked solid sized to clear the die's engravings. **Auto-number** in the die actions menu replaces face artwork with the preset layout.
4. Tap the folder icon, then **Add font…**, and select a single `.ttf` or `.otf` file from Files. The font appears in both the die and face pickers. Projects embed the fonts used by their marks.
5. The folder menu opens and saves editable `.workplane` projects. **Export STL** saves the selected model immediately. To export all solids, choose **Deselect model** in the object menu, then choose **One STL** or **Separate STLs** when exporting. Find the results in **Files → On My iPhone → Workplane → Exports**, or tap **Share** after exporting.

Other desktop shapes and groups in compatible projects can be displayed and exported on iPhone. Use the desktop editor to create or modify those shapes and Boolean groups. [Detailed dice guide](../docs/dice-en.md)

## Continue a project from your Mac

1. On the Mac, save your design as a `.workplane` file in iCloud Drive or another folder both devices can access. Wait for the file to sync.
2. On iPhone, tap the folder icon, choose **Open project…**, and select that same file. Edit the die, tap **Done**, then choose **Save project** in the folder menu to update the shared file. Choose **Save As…** to make a separate version.
3. After the file syncs, open it on the Mac or choose **File → Reload Project** if it is already open. When switching back to iPhone, use **Reload project** in its folder menu.

The project includes font data for custom fonts used in it and the geometry from face SVGs. You can continue editing text, relief, and placement even without the original font or SVG file. On iPhone, the last working project is also kept in local recovery. If another device has already changed the shared file, Workplane keeps your local changes and asks you to reload the shared version or use **Save As…**. Wait for sync between editing sessions.

## Tests

From the repository root, run `cargo test --locked --manifest-path ios/Core/Cargo.toml` for the shared geometry checks and mobile integration tests.
