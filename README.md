# disk_usage

English | [한국어](README.ko.md)

A disk usage analyzer for Linux, written in Rust. It shows which directories take up space, as text,
a tree, JSON, or an interactive chart window. It is inspired by GNOME's
[Baobab](https://gitlab.gnome.org/GNOME/baobab) and is not affiliated with it.

**Treemap**: the larger the block, the larger the directory.

![Treemap view of a sample project directory, with a tooltip on the "assets" block](docs/images/treemap.png)

**Rings**: each ring outward is one directory level deeper.

![Rings view of the same directory, with a tooltip on "assets/video"](docs/images/rings.png)

The help text, messages and window labels are in Korean only. The controls are explained in English
[below](#window-controls).

## Features

- Scans subdirectories in parallel on five threads.
- Prints a one-level list, an indented tree, or JSON.
- Opens a native window with treemap and rings charts. No browser, GPU or OpenGL is needed.
- Counts a hard-linked file once and does not follow symbolic links inside the scanned directory.
- Measures allocated disk blocks by default, or file lengths with `--apparent`.
- On Ctrl-C, prints what it has scanned so far.
- Ships as a single binary of about 3.9 MB.

## Supported environments

| Environment | Status |
| --- | --- |
| Linux x86_64 (glibc), command line | Tested |
| Linux x86_64, window on X11 | Tested |
| Linux x86_64, window on Wayland | Only checked that it opens and draws, in a nested Muffin session |
| Regular GNOME or KDE Wayland sessions | Not tested |
| Touch input, composing Korean with a live input method | Implemented, not tested on real devices |
| Other CPU architectures, musl | Not tested |
| macOS, Windows | Not supported |

## Install

There are no prebuilt binaries. You need Git, a C linker (such as the one installed with `gcc`) and
[Rust](https://rustup.rs). No `-dev` system packages are required.

**Rust version:** a dependency declares Rust 1.92 as its minimum. Builds were tested with 1.97.1 and
1.99.1.

```bash
git clone https://github.com/jee1/disk_usage.git
cd disk_usage
cargo build --release --locked
./target/release/disk_usage /usr
```

To put `disk_usage` in Cargo's bin directory (usually `~/.cargo/bin`), run this in the same directory:

```bash
cargo install --path . --locked
```

The window loads the X11 or Wayland client libraries when it starts; a Linux desktop normally has
them. To draw Korean file names it asks fontconfig (`fc-match`) for a Korean font.

## Usage

```text
disk_usage <path> [options]
disk_usage gui <path> [options]
```

| Option | Meaning |
| --- | --- |
| `-t`, `--tree` | Print an indented tree |
| `--json` | Print JSON |
| `--max-depth <n>` | Limit the depth of the tree, JSON or window. `0` means unlimited, which is the default. The plain list always shows one level |
| `-n <n>`, `--top <n>` | Keep only the `n` largest subdirectories of each directory. `0` keeps all, which is the default |
| `--apparent` | Add up file lengths instead of allocated disk blocks |
| `-x`, `--one-filesystem` | Skip directories on other filesystems |
| `-h`, `--help` | Print help |

`--tree` and `--json` have no effect with `gui`. If both are given on the command line, JSON is printed.

### Examples

The list shows subdirectories, largest first. `총 합계` is the total, and `(직속 파일)` is the files
directly inside the scanned directory.

```console
$ disk_usage project --top 3
총 합계: 1.02 GiB
assets: 302.03 MiB
datasets: 274.02 MiB
build: 251.02 MiB
(직속 파일): 1.04 MiB
```

```console
$ disk_usage project --tree --max-depth 2 --top 2
project: 1.02 GiB
  assets: 302.03 MiB
    video: 240.02 MiB
    images: 31.01 MiB
  datasets: 274.02 MiB
    training: 213.01 MiB
    validation: 36.00 MiB
```

JSON sizes are in bytes. `children` is left out when it is empty.

```console
$ disk_usage project --json --max-depth 1 --top 2
{
  "name": "project",
  "size": 1091702784,
  "children": [
    {
      "name": "assets",
      "size": 316698624
    },
    {
      "name": "datasets",
      "size": 287330304
    }
  ]
}
```

### Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Finished. Items that could not be read are counted on stderr |
| `1` | Bad arguments, or the path could not be scanned |
| `130` | Interrupted by Ctrl-C or `SIGTERM`. The output covers only what was scanned. The window exits with `0` instead |

## Window controls

```bash
disk_usage gui /usr
```

The window opens at once and the scan runs in the background. The second line shows the current path,
then its size, number of files (`파일`) and number of direct subdirectories (`하위 디렉터리`).

| Input | Action |
| --- | --- |
| `treemap` / `rings` buttons | Switch the chart |
| Move the pointer over a block | Show its path, size, file count and subdirectory count |
| Click a block | Enter that directory, if it has subdirectories |
| Right-click the chart, or click `↑` | Go up one level |
| Type in the search box (`이름 검색`) | Go to the largest directory whose name contains the text, searching the whole scan. If it has no subdirectories, its parent is shown |
| Clear the search box, or no match | Return to the scanned directory |
| Ctrl `+` / Ctrl `-` / Ctrl `0` | Zoom in / zoom out / reset zoom |

## Performance

Measured on 2026-12-26 with a release build on Linux 7.0, an Intel Core Ultra 7 155H (22 threads), 30 GiB
of RAM and an NVMe disk. Other programs were running (load average 8 to 13), so treat the times as rough.
Memory is peak resident memory.

| Run | Time | Memory |
| --- | --- | --- |
| Plain list of `/usr` (14 GiB, about 570,000 files), five runs in a row | 1.2 s for the first, then 0.24 to 0.44 s | 4.1 to 5.0 MB |
| Plain list of `/home` (611 GiB, many hard links), two runs | 24.5 s, 12.8 s | 16.7 MB, 18.6 MB |
| Window on `/usr`, after using both charts | | 26.3 MB |
| Window on a directory with 33 files | | 14.5 MB |

Memory grows with the number of directories shown and with the number of hard-linked files whose other
links have not been seen yet.

## Known limitations

- **Korean only.** There is no option to change the language.
- **Directories only.** Individual files are not listed; their sizes are added to their directory.
- **Totals are slightly lower than `du`.** The blocks used by directories themselves are not counted. On
  `/usr` this was 13.8 GiB here against 14.1 GiB from `du`. Sockets, pipes and device files are not
  counted either.
- **Hard links across directories.** The file is added to whichever directory the scan reaches first, so
  the size of those directories can differ between runs. The total does not.
- **Symbolic link as the path.** `disk_usage link` fails with `not a directory`. Add a slash: `disk_usage link/`.
- **Non-UTF-8 path argument.** The program stops with a panic. Such names inside the scanned directory
  work, with the invalid bytes shown as `�`.
- **Clipboard.** Copy and paste in the search box do not reach other programs.
- **Read-only view.** The window cannot rescan, open or delete anything.

## Development

```bash
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --check
```

[DESIGN.md](DESIGN.md) describes the data model, the modules and the reasons behind the main choices.
Comments in the source are in Korean.

## License

[MIT](LICENSE). The binary embeds four fonts that keep their own licenses; see
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
