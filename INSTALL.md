# Installing rstext

Every release on <https://git.int.m11s.de/slaxor/rstext/releases> carries:

| System | File | Install with |
| --- | --- | --- |
| Debian, Ubuntu | `zap_<version>_amd64.deb` (or `arm64`) | `sudo apt install ./zap_<version>_amd64.deb` |
| Fedora, openSUSE | `rstext-<version>-1.x86_64.rpm` (or `aarch64`) | `sudo dnf install ./rstext-<version>-1.x86_64.rpm` |
| Arch | `rstext-<version>-1-x86_64.pkg.tar.zst` (or `aarch64`) | `sudo pacman -U ./rstext-<version>-1-x86_64.pkg.tar.zst` |
| Windows | `rstext-<version>-windows-x64-setup.exe` | run it |
| anything else | `rstext-v<version>-<target>.tar.gz` / `.zip` | unpack, run `rstext` |

`SHA256SUMS` lists the checksums: `sha256sum --check --ignore-missing SHA256SUMS`.

The Windows installer is not signed, so SmartScreen asks once ("More
info", "Run anyway").

There is no ready-made macOS build. With Rust installed
(<https://rustup.rs>):

```sh
cargo install --locked --git https://git.int.m11s.de/slaxor/rstext rstext-gui
```

## Nix

Run it without installing:

```sh
nix run git+https://git.int.m11s.de/slaxor/rstext
```

Install it into your profile:

```sh
nix profile install git+https://git.int.m11s.de/slaxor/rstext
```

Or take it into a NixOS or Home Manager flake:

```nix
{
  inputs.rstext.url = "git+https://git.int.m11s.de/slaxor/rstext";

  # NixOS
  environment.systemPackages = [ inputs.rstext.packages.x86_64-linux.default ];
  # Home Manager
  home.packages = [ inputs.rstext.packages.x86_64-linux.default ];
}
```

## In the browser

<https://rstext.m11s.de/> runs the version of the latest release.
Its files stay in the browser (local storage, a few MB) under `/home`:

- **in:** the upload field above the window, or drop files on the page
- **out:** Save and Save selection also download the file

`PIPE` and `FILTER` need a shell, which the browser does not have. The
clipboard is private to the page, and the browser keeps some keys for
itself (Ctrl-W, Ctrl-T, Ctrl-N).

Build it locally with `just web` (in `nix develop`) and serve `target/web`
with any static web server, e.g. `python3 -m http.server --directory
target/web`.
