# GPUI on the development server

Checked on 2026-12-28.

## Verdict: GO

A GPUI 0.3.0 app builds on this server and renders on a virtual X server (Xvfb) to a PNG,
with Hebrew in the right order. No root access was needed, but the build needs development
packages that are not installed, so they are unpacked into a user directory (a "sysroot").
`crates/ui` holds the app shell (it started as a smoke window with one Hebrew label).

Not checked: Windows (build, rendering, title bar), Wayland (no compositor is installed),
keyboard and mouse input, GPU acceleration.

## Server

- Debian 13 (trixie), x86_64, 6 cores, headless. No passwordless `sudo`.
- rustc and cargo 1.101.0.
- Installed: `cc`, `Xvfb`, `xvfb-run`, `ffmpeg`, Mesa 25.0.7 (EGL and Vulkan drivers, including
  the software one, `lvp`), `libvulkan1`, `libxkbcommon0`, the Wayland client libraries,
  `zlib1g-dev`, `libexpat1-dev`, Hebrew fonts (DejaVu, Heebo, Assistant, Rubik and others).
- Missing: `pkg-config`; the fontconfig, FreeType, xkbcommon and xcb development packages; the
  runtime libraries `libxkbcommon-x11-0` and `libxcb-xkb1`; `clang`, `cmake`; `weston`, `sway`,
  `cage`. `clang` and `cmake` turned out not to be needed.

## What was tried, in order

The first three steps ran in a throwaway crate, `/tmp/gpui-probe`, with `gpui = "=0.3.0"` (the
newest release on crates.io) and `gpui_platform = "=0.3.0"` with the `x11` feature.

1. `cargo build` with the system as it is. Failed in `yeslogic-fontconfig-sys v6.0.2`:

   ```
   Could not run `PKG_CONFIG_ALLOW_SYSTEM_LIBS=1 PKG_CONFIG_ALLOW_SYSTEM_CFLAGS=1 pkg-config --libs --cflags fontconfig`
   The pkg-config command could not be found.
   ```

2. `apt-get download` of the missing packages, unpacked with `dpkg -x`. Two downloads failed,
   probably because the package index on the server is out of date:

   ```
   E: Failed to fetch http://deb.debian.org/debian/pool/main/b/brotli/libbrotli-dev_1.1.0-2%2bb7_amd64.deb  404  Not Found
   E: Failed to fetch http://security.debian.org/debian-security/pool/updates/main/libp/libpng1.6/libpng-dev_1.6.48-1%2bdeb13u5_amd64.deb  404  Not Found
   ```

   `pkg-config` only needs their `.pc` files to exist (`Package 'libpng', required by
   'freetype2', not found`), so stub files are enough. System `.pc` files that the sysroot
   hides (`expat`, `zlib`) are copied into it.

3. `cargo build` with the sysroot, then the binary under `xvfb-run`. It built. Without the
   sysroot on `LD_LIBRARY_PATH` it did not start:

   ```
   error while loading shared libraries: libxkbcommon-x11.so.0: cannot open shared object file: No such file or directory
   ```

   With it, the window drew and `ffmpeg -f x11grab` saved the PNG.

4. The same in the workspace, as `crates/ui` and `crates/ui/tools/screenshot.sh`.

5. The setup below, from an empty sysroot, with the software Vulkan driver forced
   (`VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json`). The PNG rendered, so no GPU is
   needed.

## How to reproduce

Set up the sysroot once, in `~/.cache/gpui-sysroot`: it survives a reboot, unlike `/tmp`.

```sh
export GPUI_SYSROOT="$HOME/.cache/gpui-sysroot"
debs=$(mktemp -d)
mkdir -p "$GPUI_SYSROOT"
(
    cd "$debs"
    for p in $(apt-get -s install --no-install-recommends pkgconf libfontconfig-dev \
        libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev | awk '/^Inst/{print $2}'); do
        apt-get download "$p" || echo "skipped $p"
    done
    for f in *.deb; do dpkg -x "$f" "$GPUI_SYSROOT"; done
)
lib=$GPUI_SYSROOT/usr/lib/x86_64-linux-gnu
# Some dev symlinks point at runtime libraries that live in the real root.
for l in "$lib"/*.so; do
    [ -e "$l" ] || ln -sf "/usr/lib/x86_64-linux-gnu/$(readlink "$l")" "$l"
done
for n in expat zlib; do
    [ -f "$lib/pkgconfig/$n.pc" ] || cp "/usr/lib/x86_64-linux-gnu/pkgconfig/$n.pc" "$lib/pkgconfig/"
done
for n in libpng libbrotlidec; do
    [ -f "$lib/pkgconfig/$n.pc" ] ||
        printf 'Name: %s\nDescription: stub\nVersion: 99\n' "$n" > "$lib/pkgconfig/$n.pc"
done
```

Then render the window to `target/ui-light.png` and `target/ui-dark.png`. The script uses
`~/.cache/gpui-sysroot` unless `GPUI_SYSROOT` points elsewhere:

```sh
crates/ui/tools/screenshot.sh
AUDEN_THEME=dark crates/ui/tools/screenshot.sh
```

With root, the cleaner way is below (not tried here), after which `GPUI_SYSROOT` is not needed:

```sh
sudo apt-get update
sudo apt-get install pkgconf libfontconfig-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev
```

## Things to know

- `crates/ui` is a workspace member but not a default member, so `cargo build` and `cargo test`
  keep working without any of the above. `cargo build --workspace` and `cargo test --workspace`
  do need it.
- GPUI adds several hundred packages to `Cargo.lock` and about 2 GB of debug build output.
- The app has no logger, so GPUI's errors are not printed.
- GPUI has no text direction of its own. Hebrew labels are wrapped in RLE...PDF, and the layout
  is mirrored by hand (see `references/gpui.md` in the `windows-native-design` skill).

## Next step for the UI phase

1. Add demo mode (sample data, page) and extend the screenshot script to every screen.
2. Build and look at it on Windows before calling any screen finished. The UI font is Assistant,
   which Windows does not ship, so it has to be bundled with the app.
