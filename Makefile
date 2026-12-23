.PHONY: dev build run test check

dev:
	cargo run

# make build ver=1.2.3
build:
	HB_VERSION=$(ver) cargo build --release --locked

run: build
	./target/release/hb

test:
	cargo test --locked

check:
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings
	cargo test --locked
