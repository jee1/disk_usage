# Design

`disk_usage` covers the core of what GNOME's Baobab does: scan a directory, then show where the space
went. The feature list was drawn up from the symbol names in the Baobab 41.0 binary. The implementation
is separate, and no Baobab source code or artwork is included.

## Data model

A scan produces one tree of directories (`scan::Node`).

```text
Node {
  name: String,
  size: u64,           // all files below, allocated or apparent depending on the option
  self_size: u64,      // files directly inside
  file_count: u64,     // all files below
  dir_count: u64,      // direct subdirectories, including ones hidden by max_depth or top
  children: Vec<Node>, // subdirectories only, largest first
}
```

- Files are not nodes. They are added to the `self_size`, `size` and `file_count` of their directory.
- Allocated size is `st_blocks * 512`; apparent size is `st_size`.
- Regular files with `nlink > 1` are tracked by `(dev, ino)` and counted once. An entry is dropped when
  its last link is seen, so the map holds only files with links still to come.
- Symbolic links are not followed. Only the size of the link itself is added.
- The blocks of directories themselves are not counted. Neither are sockets, pipes and device files.
- Directories below `max_depth` get no node. Their size and file count go to the parent.
- `top` keeps the N largest children of each node. `size` is the value before trimming.
- Directories and entries that cannot be read are counted in `ScanResult::unreadable`.
- When hard links to one file sit in different directories, the file goes to whichever directory the
  parallel scan reaches first. The root total is always the same; the sizes of those directories can vary.
- When a signal stops the scan, the command line prints what is complete and exits with 130.

## Compared with Baobab

| Baobab | disk_usage |
| --- | --- |
| One scanning thread | Parallel recursion on five rayon threads |
| Allocated size | Allocated size, or apparent size with `--apparent` |
| Folder tree view | `--tree` text output |
| Treemap and rings charts | `gui` subcommand |
| `--all-file-systems` to include other mounts | Includes them by default; `-x` skips them |
| Volume list and filesystem usage | Not implemented |
| Recent files, drag and drop | Not implemented |

## Modules

- `main.rs`: arguments, signal handling, the rayon pool.
- `scan.rs`: scans directories into a `Node` tree. Knows nothing about output or the window.
- `output.rs`: writes a `Node` as a list, tree or JSON to any `io::Write`.
- `layout.rs`: squarified treemap and ring segment layout, as pure functions.
- `gui.rs`: the screen: scan thread, navigation, search, both charts.
- `gui/window.rs`: window and input (winit) and presenting pixels (softbuffer). Wakes only when a redraw
  is needed.
- `gui/ui.rs`: buttons, labels, text box, tooltips and focus. Hit-testing uses the widget positions of the
  previous frame.
- `gui/edit.rs`: text box state: caret, selection, Hangul composition, undo.
- `gui/text.rs`: font selection, text layout and glyph bitmaps (outlines and hinting come from skrifa).
- `gui/paint.rs`: draws rectangles, polygons, lines and bitmaps into a pixel buffer.
- `build.rs`: compresses the four embedded fonts. A font is unpacked at run time only when it is used.

## Memory

The target for the command line is a peak of 20 MB or less. The pool is fixed at five threads for this
reason. Current measurements are in the [README](README.md#performance).

The window is outside that target but is kept as small as practical. The figures below were measured during
development, before the current drawing code, and explain why it draws on the CPU:

| Rendering method | Peak memory, empty window |
| --- | --- |
| OpenGL (eframe with glow) | 87 MB, about 40 MB of it libLLVM loaded by Mesa |
| wgpu | 112 MB |
| CPU rendering | 17 MB |

The system Korean font is memory-mapped instead of read into memory, which saved about 27 MB.

## Binary size

The release binary is about 3.9 MB. An earlier version built on egui was 6.8 MB. Options compared in
December 2026:

- Keeping egui and only compressing fonts and tuning the build gave 5.6 MB and used about 3 MB more memory.
- Keeping only epaint gave 4.6 MB, before adding fonts and widgets.
- The windowing crates (winit, softbuffer) are the largest part, about 1.6 MB. Dropping Wayland would save
  about 1.2 MB, and dropping only its title bar (`wayland-csd-adwaita`) about 0.4 MB. Both were kept because
  users would lose functionality.
- `panic = "abort"` would save about 0.26 MB, but a panic in the scan thread would then kill the program
  instead of showing an error in the window.
