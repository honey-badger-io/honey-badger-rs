.PHONY: dev build run test check

# CI passes --locked, so a stale Cargo.lock fails there but not locally.
cargoflags ?=

dev:
	cargo run $(cargoflags)

# make build ver=1.2.3
build:
	HB_VERSION=$(ver) cargo build --release $(cargoflags)

run: build
	./target/release/hb

test:
	cargo test $(cargoflags)

# Tests run with a version set, to check that it reaches the binary.
check:
	cargo fmt --check
	cargo clippy $(cargoflags) --all-targets -- -D warnings
	HB_VERSION=1.2.3-check cargo test $(cargoflags)
