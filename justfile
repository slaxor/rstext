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
    cargo run -p zap-gui -- {{args}}

snapshot out="snapshot.ppm" file="lib/src/gap.rs" scale="1":
    cargo run -p zap --example snapshot -- {{out}} {{file}} {{scale}}
