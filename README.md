# !zap (The Editor that used to be THE EDITOR)

A small text and hex editor in the style of Zap on RISC OS.

## Layout

- `lib/` — core library, public API
- `gui/` — the `zap` binary (winit + softbuffer), consumes `lib`'s public API only

## Platforms

Linux (Wayland, X11; window focus via sway IPC under sway), macOS and
Windows. Keys and menus are read from `~/.config/zap/{keys,menus}`
(`$XDG_CONFIG_HOME/zap`, on Windows `%APPDATA%\zap`). On macOS Cmd works
as Ctrl. `PIPE`/`FILTER` need `sh` (on Windows e.g. from Git for Windows).

## Releases

Pushing a tag `v*` runs the tests and attaches archives for Linux
(x86_64, aarch64) and Windows (x86_64) to a GitHub release; macOS builds
from source (see INSTALL.md).

## Dev shell

```sh
nix develop
```

## Build & test

```sh
cargo build
cargo test
just doc   # cargo doc --open
```

## License

GPL-3.0-only, see [LICENSE](./LICENSE); trademark term and notices in
[NOTICE](./NOTICE). The bundled Spleen font is BSD-2, see
[LICENSE.spleen](./LICENSE.spleen).
