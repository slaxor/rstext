# SPDX-License-Identifier: GPL-3.0-only
test:
    cargo test --workspace

build:
    cargo build --workspace --release

doc:
    cargo doc --workspace --no-deps --open

fmt:
    cargo fmt --all

lint:
    cargo clippy --workspace --all-targets -- -D warnings

fix:
    cargo clippy --workspace --all-targets --fix --allow-dirty
    cargo fmt --all

run *args:
    cargo run -p rstext-gui -- {{ args }}

snapshot out="snapshot.ppm" file="lib/src/gap.rs" scale="1":
    cargo run -p rstext --example snapshot -- {{ out }} {{ file }} {{ scale }}

# Sets the version in Cargo.toml and Cargo.lock and refreshes outputHashes.json.
bump version='patch':
    bash "$(just wimp-dir)/scripts/version.sh" bump {{ version }}

# Bumps, commits, tags, pushes branch and tag.
release version='patch': lint test
    bash "$(just wimp-dir)/scripts/version.sh" release {{ version }}

# Refreshes outputHashes.json, the Nix hashes of the git dependencies in Cargo.lock.
hashes:
    bash "$(just wimp-dir)/scripts/version.sh" hashes

# Moves wimp to its newest commit.
wimp:
    cargo update --package wimp
    bash "$(just wimp-dir)/scripts/version.sh" hashes

# Builds the browser version into target/web.
web:
    bash "$(just wimp-dir)/scripts/web.sh" rstext-gui rstext

# wimp's checkout, where the scripts are that wimp's applications share.
[private]
wimp-dir:
    @cargo metadata --format-version 1 --locked | jq -r '.packages[] | select(.name == "wimp") | .manifest_path | rtrimstr("/Cargo.toml")'
