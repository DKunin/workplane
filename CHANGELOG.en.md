# Changelog

[Русский](CHANGELOG.md) · **English** · [Project README](README.en.md)

## Unreleased

- **File → Recent Projects** remembers projects opened or saved on desktop.
- The **Iso**, **Top**, **Front**, and **Bottom** views center on the selection while keeping the current zoom.
- Dragging a die's height handle reuses its evaluated geometry, so engraved and raised marks resize smoothly.
- Face edge checks use the shape of the engraving or raised mark, so empty space around the artwork no longer blocks Apply.
- In the desktop face editor, **Additional SVG** has its own scale and rotation controls.
- The desktop face preview and placement controls use the face's upright orientation for numbers and SVGs.
- **SVG for all faces** adds shared artwork to a die. Each face can use, override, or hide it. Existing face SVGs stay as overrides.
- **Auto-number** on D20 matches all 20 number orientations in the PolyDiceGenerator reference die.
- **Auto-number** matches the reference orientations on D4 Crystal, D4 Infinity, D4 Pyramid, D6, D8, D00, D12, and D12 Rhombic.
- Shift-dragging an STL mesh corner scales width, depth, and height uniformly and keeps the center of the base fixed.

## 0.3.3 — 2026-12-05

- Double-click an editable die in the viewport to open its editor at the clicked face.
- Type an SVG face scale above 200%. The slider still tops out at 200%.

## 0.3.2 — 2026-12-05

- STL export saves selected models directly. With nothing selected, export the workplane as one STL named after the project or as separate files named after the project and each model.

## 0.3.1 — 2026-12-05

- **Generate Blank** creates a fitted, unmarked copy from the die settings on desktop and iPhone.
- The desktop face editor supports a second SVG alongside the primary mark, with independent X and Y offsets and a live face preview.
- Added in-place save and reload for shared Mac/iPhone projects with embedded SVG and fonts. Saves protect the versions already changed by another device.
- Added an iPhone dice editor with a touch-controlled 3D viewport, per-face editing, SVG and custom font import, compatible projects, and STL export.
- Added English and Russian project documentation, dice creation and iPhone guides, and screenshots in both READMEs.

## 0.3.0

- Underlines for 6 and 9 use the same font glyph as the number, including per-face fonts.
- D10 and D00 auto-numbering points the tops of numbers toward the tips. Added a length modifier for D10/D00 and body and tip length controls for D4 Crystal.
- Clicking outside live preview with an unapplied draft asks for confirmation.
- Added D2, D3, D4 variants, D8, D10, D00, D12, rhombic D12, and D16. Auto-numbering uses the PolyDiceGenerator layouts and aligns marks with face edges.
- Added live preview, per-face font and depth overrides, and customizable dots or underlines for 6 and 9.
- Added parametric D6 and D20 with batch editing, auto-numbering, text and SVG face marks, and optional edge bumpers.
- Added a Windows x64 build with Direct3D 12 and Vulkan, Ctrl shortcuts, and a separate custom-font directory.
- Large STL imports run in the background. Moving and rotating use a cached display mesh. Measurements, face picking, and export retain the original geometry.
- Added management for custom .ttf and .otf fonts and toolbar buttons for SVG import and STL import and export.
- Added a font picker to the text creation and editing dialogs. Projects retain the chosen font.
- Added an editable Text shape with letter height and extrusion depth for relief and engraving.
- The ring handle and Workplane angle rotate shapes around the active plane normal. Align axes to workplane realigns previously tilted shapes.
- Thin edge outlines make sharp edges easier to see and hide triangulation across smooth and planar surfaces.
- Added offline SVG import with extrusion, scale, artwork or page centering, and Solid, Inner Line, and Outer Line modes.
- Added shape thumbnails and mesh blanks for D4, D6, D8, D10, D12, and D20.
- The ruler displays offsets to the selected shape's bounds. Height is measured from the active workplane.
- Translucent Hole objects reveal inner and rear faces.
- Moving and lifting use cached meshes and update position, keeping groups with holes responsive.
- Made the app icon background transparent.
- Added a macOS app icon and packaging script.
- W, D, and H dimensions can be edited directly in the viewport along the active workplane axes.
- Added four corner handles that resize width and depth with the opposite corner anchored. Shift scales proportionally around the center.
- The workplane attaches to faces of any orientation. Placement, Drop, dragging, and the ruler follow its local axes.
- Edge midpoint handles resize one dimension with the opposite edge anchored. Corner handles use the same axes.

## 0.2.0 — 2026-12-01

- Published the source under the MIT license.
- Added undoable X/Y edge and center alignment relative to a fixed shape.
- Added screen-plane panning with Pan mode, two-finger scrolling, Space-drag, and Shift + right-drag.
- Added temporary workplanes on horizontal faces. New objects and Drop follow the selected plane.
- Added a workplane ruler with vertex snapping and editable X/Y offsets.
- Added in-viewport dimensions and a vertical movement handle that displays height above the workplane.
- Added a separate, base-anchored height handle for shapes, groups, and imported STLs.
- Allowed orbiting under the workplane and added the Bottom view.
- Version 1 projects open in the new editor and save in format 2.

## 0.1.0 — 2026-12-01

- Added an offline macOS editor with a workplane, adjustable boxes and cylinders, grouping, and hole subtraction.
- Added project saving and opening, plus STL import and export.
