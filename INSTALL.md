# Installing zap

Every release on <https://github.com/slaxor/zap/releases> carries:

| System | File | Install with |
| --- | --- | --- |
| Debian, Ubuntu | `zap_<version>_amd64.deb` (or `arm64`) | `sudo apt install ./zap_<version>_amd64.deb` |
| Fedora, openSUSE | `zap-<version>-1.x86_64.rpm` (or `aarch64`) | `sudo dnf install ./zap-<version>-1.x86_64.rpm` |
| Arch | `zap-<version>-1-x86_64.pkg.tar.zst` (or `aarch64`) | `sudo pacman -U ./zap-<version>-1-x86_64.pkg.tar.zst` |
| macOS 11+ | `zap-<version>-macos.dmg` (Intel and Apple silicon) | open it, drag zap to Applications |
| Windows | `zap-<version>-windows-x64-setup.exe` | run it |
| anything else | `zap-v<version>-<target>.tar.gz` / `.zip` | unpack, run `zap` |

`SHA256SUMS` lists the checksums: `sha256sum --check --ignore-missing SHA256SUMS`.

The macOS app is not notarised. The first time, open it with right-click,
Open, or clear the quarantine flag:

```sh
xattr -dr com.apple.quarantine /Applications/zap.app
```

The Windows installer is not signed either, so SmartScreen asks once
("More info", "Run anyway").

## Nix

Run it without installing:

```sh
nix run github:slaxor/zap
```

Install it into your profile:

```sh
nix profile install github:slaxor/zap
```

Or take it into a NixOS or Home Manager flake:

```nix
{
  inputs.zap.url = "github:slaxor/zap";

  # NixOS
  environment.systemPackages = [ inputs.zap.packages.x86_64-linux.default ];
  # Home Manager
  home.packages = [ inputs.zap.packages.x86_64-linux.default ];
}
```
