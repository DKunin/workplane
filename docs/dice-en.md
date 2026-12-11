# Create RPG dice in Workplane

[Русская версия](dice-ru.md) · [Project README](../README.en.md)

## 1. Install Workplane

- **macOS on Apple Silicon (M series)** — [download the macOS ZIP](https://github.com/DKunin/workplane/releases/latest/download/Workplane-macOS-arm64.zip), extract it, move **Workplane.app** to **Applications**, and open it. Use ⌘ for shortcuts.
- **Windows x64** — [download the Windows ZIP](https://github.com/DKunin/workplane/releases/latest/download/Workplane-Windows-x64.zip), extract the whole archive, and open **Workplane.exe**. Keep the two runtime DLLs next to the executable. Workplane uses Direct3D 12 or Vulkan. Use Ctrl for shortcuts.
- **iPhone (iOS 17 or later)** — [build and install with Xcode](../ios/README.md). The iPhone guide uses touch controls. The steps below describe the desktop interface.

Dice creation, font outlines, and STL export all run locally. The guide uses the English labels shown in the app.

## 2. Make your first numbered die

1. Choose **File → New**. In the right sidebar, scroll to **Editable dice** and click **D6** to add it to the workplane. You can also drag a thumbnail to place it at a specific spot. Choose from **Editable dice** to get face controls. The dice in **Shapes** are fixed mesh blanks.
2. Select the die and click **Edit die…** in **Selection**. Set **Size** to **16 mm**, **Mark size** to **38%**, and **Mark depth / height** to **0.5 mm** as a starting point. Leave **Edge rounding** at **0 mm** and **Bumpers** off for this first example.
3. Enable **Live preview**, choose a font under **Font for all text faces**, and click **Auto-number**. A new numbered die uses engraved marks by default. On a D6, opposite faces add to 7.
4. Click **Apply**. Right-drag the view to inspect different faces, or use **Iso**, **Top**, **Front**, or **Bottom** to center the view on the selection. **Fit** frames the whole scene. Save the editable `.workplane` project using **File → Save** (⌘S / Ctrl+S) and reopen it from **File → Recent Projects**.

## 3. Choose a shape and its dimensions

| Shape | What to set or expect |
| --- | --- |
| D2 | **Size** is the coin diameter. |
| D3 and tetrahedral D4 | D3 has two mark positions per numbered face. The tetrahedral D4 has three corner marks per face. Use the face dropdown to edit each position. |
| D4 Crystal, D4 Infinity, D4 Pyramid | **D4 Crystal** has **Body length** and **Point length**. The defaults are 1.4× **Size** for the straight section and 0.4× for each tip. **D4 Infinity** and **D4 Pyramid** have distinct silhouettes. |
| D6 | **Size** is the edge length. |
| D8, D12, D12 Rhombic, D20 | **Size** is the distance across opposite faces. D20 opposite faces add to 21. |
| D10 and D00 | **Size** is the long edge. D10 reads 0–9. D00 is the percentile die (D100), with 00–90 in tens. Raise **Length modifier** to make the die pointier while keeping the long edge fixed. At 16 mm the defaults are 10 for D10 and 0 for D00. |
| D16 | **Size** is the long edge. |

**Auto-number** uses the PolyDiceGenerator layouts. It replaces existing face content and resets its rotation and position offsets, so run it before adding custom labels or artwork. On D20, each number points toward the same face corner as in the PolyDiceGenerator reference die. On D10 and D00, the top of each auto-numbered mark points toward the tip of its face as you change the length modifier. Use **Rotation** to turn it relative to that direction.

To edit several dice at once, Shift-click them and choose **Edit dice…**. The dialog offers common settings and **Auto-number** for the selection. Select one die to edit its faces.

Select a single die and click **Generate Blank** in its editor to add a separate, unmarked solid to the project. The blank preserves the body's proportions and scales to clear the engraved numbers and artwork, including individual depth overrides. Raised marks and edge bumpers are omitted. The command uses the current editor settings. Use **Apply** to update the original die.

## 4. Customize a face

1. Double-click the desired face of an editable die in the viewport to open **Edit die**. You can also select the die and use **Pick face**, or open **Edit die…** and choose a face or mark position from the dropdown.
2. Choose **Text** and enter a number or label, **Load SVG…** to use an icon, or **Blank** to clear the mark. Use a simple SVG with filled vector paths. Convert letters and open strokes to outlines before importing.
3. Choose **Engraved** to cut the mark into the face or **Raised** to add relief. Enable **Face depth / height → Override** to give that mark its own depth or height. For example, start with **0.4 mm** for an engraved icon.
4. Start with **Face scale** at **100%**. For an SVG, click the value beside the slider to type a scale above **200%**. The desktop **Face preview** shows the face in its upright orientation. **Rotation** starts at 0° for new marks and measures the turn from that orientation. **Horizontal offset** and **Vertical offset** move the primary mark along the preview axes. Workplane checks the shape of the mark and reserves clearance for rounded edges and bumpers. If it reports that a mark crosses an edge, reduce its scale or move it toward the center. Check that thin parts of the artwork remain printable in your slicer.
5. For a different font on one text face, use **Face font**. **Use die font** restores inheritance. Selecting a font under **Font for all text faces** clears individual overrides. To add a font, open **File → Manage Fonts… → Add font…** and choose a `.ttf` or `.otf` file. Projects retain the fonts already assigned to marks and the geometry from face SVGs.

### Add an SVG to every face

In the desktop **Edit die** dialog, choose **SVG for all faces → Load SVG…**. Set a shared scale, rotation, and X/Y offset. The SVG appears alongside the primary marks on faces set to **Use shared**, once per physical face.

### Override an additional SVG

Select a face and use **Additional SVG** to choose **Use shared**, **Override**, or **Hide**. **Override** starts from the shared SVG when available. Edit its placement or choose **Replace…** to use a different file while keeping the placement. Existing face-specific SVGs are overrides. **Hide** suppresses the additional SVG on that face and keeps its override available. If there is no shared SVG, you can load one for the selected face from this section.

Set **Scale** independently of **Face scale**. Newly loaded SVGs start at **25%**. Click the value beside the slider to type a scale above **200%**. Rotation is measured from the upright face orientation. Offsets are measured in millimeters from the physical face center. Positive X moves right and positive Y moves up in **Face preview**. Both marks share the **Engraved** or **Raised** setting and depth.

### Distinguish 6 and 9

Use **6 / 9 marks → Set all…** to apply **Dot**, **Underline**, or **None** to the existing single-digit 6 and 9 marks. On an individual face use **6 / 9 mark** and adjust **6 / 9 mark size**, **X**, and **Y** as needed. An underline comes from the same font as the number. If a custom font lacks an underscore glyph, choose **Dot** or switch fonts.

### Add edge bumpers

Set **Bumpers** to **On** and adjust **Bumper width**. Clear **Bumper around this face** on faces where you want to disable them. A shared edge keeps its bumper as long as either adjacent face has it enabled. Keep **Edge rounding** at **0 mm** to show bumpers. Rounded edges suppress them.

## 5. Preview, save, and export

- **Live preview** updates after a brief pause. If a draft fails to build, the previous preview stays visible and Workplane shows the error. **Apply** commits the edits in one undo step. **Cancel** discards the draft.
- Clicking outside live preview with unapplied changes offers **Apply changes**, **Discard**, and **Keep editing**. **Apply changes** updates the design. Use **File → Save** separately to write the project to disk.
- Use **File → Export STL…** or the toolbar export button. A selected model exports immediately as `<project>-<model>.stl` beside the project file. An unsaved project uses Downloads and the name `Untitled`. With nothing selected, choose **One STL** (`<project>.stl`) or **Separate STLs** (`<project>-<model>.stl` for each solid), then choose the destination folder. If a filename already exists, the new file gets a numeric suffix.
- Open the STL in a slicer, confirm the scale in millimeters, and inspect the numbers, fine details, and print orientation. Reopen the `.workplane` file in Workplane to revise the design.

For the same editable project on Mac and iPhone, follow the [handoff instructions](../ios/README.md#continue-a-project-from-your-mac).
