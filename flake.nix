{
  description = "zap";
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-25.11";
    rust-overlay.url = "github:oxalica/rust-overlay";
  };
  outputs = { nixpkgs, rust-overlay, ... }:
    let
      pkgs = import nixpkgs {
        system = "x86_64-linux";
        overlays = [ rust-overlay.overlays.default ];
      };
      rust = pkgs.rust-bin.stable.latest.default.override {
        extensions = [ "rust-src" "rust-analyzer" ];
      };
      runtimeLibs = with pkgs; [
        wayland
        libxkbcommon
        xorg.libX11
        xorg.libXcursor
        xorg.libXi
        xorg.libXrandr
      ];
      runtimePath = pkgs.lib.makeLibraryPath runtimeLibs;
    in {
      packages.x86_64-linux.default = pkgs.rustPlatform.buildRustPackage {
        pname = "zap";
        version = "0.1.0";
        src = ./.;
        cargoLock = {
          lockFile = ./Cargo.lock;
          outputHashes."wimp-0.1.0" = pkgs.lib.fakeHash;
        };
        postFixup = ''
          patchelf --add-rpath ${runtimePath} $out/bin/zap
        '';
      };
      devShells.x86_64-linux.default = pkgs.mkShell {
        packages = [ rust pkgs.just pkgs.cargo-nextest ];
        LD_LIBRARY_PATH = runtimePath;
      };
    };
}
