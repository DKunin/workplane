# Workplane

[Русский](README.md) · **English** · [Changelog](CHANGELOG.en.md)

Workplane is an offline 3D editor for macOS and Windows, with a dice editor for iPhone. Geometry, projects, STL, and SVG are processed on the device. The Apple Silicon archive contains an ad hoc signed app.

[Download for macOS (Apple Silicon)](https://github.com/DKunin/workplane/releases/latest/download/Workplane-macOS-arm64.zip) · [Download for Windows x64](https://github.com/DKunin/workplane/releases/latest/download/Workplane-Windows-x64.zip) · [Build for iPhone](ios/README.md)

## Desktop quick start

1. Extract the archive and open Workplane. To run from source, execute `cargo run --release --locked` from the repository root.
2. Drag a thumbnail onto the workplane or click it. **Shapes** contains Box, Cylinder, and mesh blanks for D4, D6, D8, D10, D12, and D20 at their original scale. Click W, D, or H beside the selected shape to enter an exact measurement in millimeters.
3. To make a through-hole, create a 40 × 30 × 10 mm box at X = 0, Y = 0, Z = 0 and an 8 × 8 × 12 mm cylinder with **Lift Z** = −1. Set the cylinder to **Hole**. Its translucent walls reveal the geometry inside and behind it. Shift-click both shapes, press L, and choose the box as the **Fixed reference**. Click **X Center** and **Y Center**, then press ⌘G.
4. Save with ⌘S and reopen with ⌘O. To revise a hole, select the group and press ⇧⌘G, edit the cylinder, and group the shapes again. Workplane opens project formats 1–3 and saves format 4, which supports parametric dice. On Windows, use Ctrl in place of ⌘.
5. The **File** menu and the top-right toolbar contain SVG import and STL import and export. STL import accepts watertight meshes with consistent winding and interprets coordinates in millimeters. STL export saves the selection directly. Clear the selection to choose one STL for the project or one file per model. During export, a group subtracts its hole objects.

Workplane loads large STLs in the background. The viewport uses a simplified mesh for responsive editing. Picking, measurements, Boolean operations, and exports use the original geometry.

## Import SVG

1. Choose **File → Import SVG…**. Set the scale and extrusion height, which defaults to 10 mm. At 100% scale, dimensions specified in millimeters are preserved, and pixels convert at 96 DPI.
2. Choose **Art** to place the center of the artwork at the workplane origin or **Artboard** to center the page. **Solid** extrudes the filled regions. **Inner Line** and **Outer Line** build a wall of the specified width inside or outside the outline.
3. Click **Import**. Move or resize the result, or set it to **Hole** in a group. The project embeds the geometry.

SVG supports filled vector outlines, including compound paths with holes. Convert text, open strokes, masks, and clipping paths to regular vector shapes before importing. Embedded raster images are skipped.

## Text and engraving

1. Press W and select a face. Click the **Aa** thumbnail or drag it to the desired position. Enter text, choose the font, and set the letter height and extrusion depth. Hack, Ubuntu Light, and Libre Baskerville are available offline. Use **Edit text…** to revise an existing text object.
2. Rotate the text with the ring handle or **Workplane angle** under **Selection**. The object's Z axis stays perpendicular to the plane. For a previously tilted object, **Align axes to workplane** aligns it first.
3. For raised lettering, use **Solid**. For engraving, use **Hole**, lower the lettering into the face with the lift arrow, Shift-click the lettering and body, and press ⌘G. Press ⇧⌘G to ungroup an existing design before editing.

Use **File → Manage Fonts…** to add or remove custom `.ttf` and `.otf` fonts. Projects retain an embedded copy of the fonts already assigned to text.

## Editable dice

[English dice guide](docs/dice-en.md) · [Руководство на русском](docs/dice-ru.md)

**Editable dice** contains 14 parametric presets, including alternate D4 shapes, the percentile D00, and rhombic D12. The guides cover setup, numbering, text and SVG on individual faces, bumpers, preview, and STL export.

![Seven numbered dice on the workplane beside the Editable dice palette](docs/images/dice-set.jpg)

*A seven-die RPG set.*

![D20 live preview showing engraved marks and the face editor](docs/images/dice-live-preview.jpg)

*D20 live preview and face controls.*

## iPhone app

Workplane for iPhone is an offline dice editor for **iOS 17 or later**. It supports the same 14 presets, touch orbit and zoom, live face editing, SVG artwork, and custom `.ttf` and `.otf` fonts via **Files → Add font…**. It opens and saves desktop-compatible `.workplane` projects and can share STL through the iOS share sheet.

Install the iPhone app from source with Xcode and a development signing team. The mobile app also opens and exports non-dice objects in compatible projects. Use the desktop editor to create and modify other CAD shapes and Boolean groups. [iPhone build and usage guide](ios/README.md) · [Инструкция на русском](ios/README.ru.md)

<img src="docs/images/iphone-workplane.jpg" width="300" alt="Workplane on the iPhone simulator with a numbered D20, Add die, and the 3D viewport">

*Workplane running in the iPhone simulator.*

Save the same `.workplane` project in iCloud Drive to continue editing on both devices. The project embeds the custom fonts and SVG geometry it uses. [Mac and iPhone handoff](ios/README.md#continue-a-project-from-your-mac)

## Desktop controls

| Action | Controls |
| --- | --- |
| Select and move | Left-click or drag. Shift-click adds to the selection. |
| Resize, lift, and rotate | Corner squares resize along both workplane axes while holding the opposite corner fixed. Edge diamonds resize one axis. Shift-drag a corner to scale width and depth proportionally around the center of the base. For STL meshes, height scales by the same factor. On a tilted plane, base resizing preserves height above it. The ↕ handle resizes height while keeping the base in place, and the ↑ handle lifts along the plane normal. Both use **Snap**. The ring rotates around the plane normal. Hold Shift for 15° increments. Click W, D, or H to enter an exact dimension along the active plane. Enter applies it and Esc cancels it. These measurements are independent of **Snap**. |
| Align | Press L with at least two shapes selected. Click a selected shape or use **Fixed reference**. **Min**, **Center**, and **Max** align bounds or centers along X and Y while keeping height and Z. Esc closes Align. |
| Workplane | Press W and click a face, including a vertical or tilted face. New shapes orient to the plane. D drops the selection onto it, and dragging or arrow keys move along its grid. On curved geometry the plane follows the selected mesh triangle. **Ground**, or a click on empty space while picking, resets the plane to Z = 0. Esc cancels picking. The plane lasts until another project opens. |
| Ruler | Press R or click **Ruler**, then click the grid to set the origin. It snaps to a nearby vertex on the plane or to **Snap**. Select one shape. Yellow guides and X/Y/Z offset fields measure from the origin to the lowest corner of its bounds. A tilted plane uses U/V and distance along its normal. Enter an offset to move the shape along that axis. **Clear ruler** restores absolute coordinates. |
| Camera | Right-drag to orbit, including beneath the workplane. **Bottom** looks from below. Turn on **Pan** before dragging or scrolling with two fingers. Space-drag, middle-drag, and Shift + right-drag also pan. Scroll in normal mode to zoom. F frames the shapes. |
| Snap | **Snap** controls the movement step. Arrow keys move the selection, with Shift multiplying the step by 10. |
| Edit | H makes a hole, S makes a solid, D drops onto the plane, ⌘D duplicates, and ⌘Z / ⇧⌘Z undo or redo. |

### Resize on an angled face

1. Press W and click the desired face to set the grid.
2. Add a box and drag a diamond along an edge of its base. The other base dimension and the thickness along the plane normal stay fixed. The box stays on the face.
3. Click W, D, or H, enter a dimension, and press Enter. The lower face or the edge with the lower coordinate stays fixed. Press ⌘Z to undo.

`cargo test --locked` covers resizing on a 30° slope, subtraction, project reopening, and reimporting exported STL.

## Build for macOS

`./macos/package.sh` packages the Apple Silicon app with the icon from `assets/icon.png`. The default archive is `target/Workplane-macOS-arm64.zip`. Pass a different output path as the first argument.

## Build for Windows

On Windows x64, install the Rust target `x86_64-pc-windows-msvc` and the C++ and Windows SDK components of Visual Studio Build Tools. Run `cargo build --release --locked --target x86_64-pc-windows-msvc`. The executable is `target/x86_64-pc-windows-msvc/release/workplane.exe`.

Workplane uses Direct3D 12 or Vulkan. Windows shortcuts use Ctrl instead of ⌘. Custom fonts are stored in `%APPDATA%\Workplane\fonts.json`.

## License

Workplane is distributed under the [MIT License](LICENSE). See the [third-party notices](THIRD_PARTY_NOTICES.txt) for dependency licenses.
