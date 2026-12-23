# honey-badger-rs

A Rust port of [Honey Badger](https://github.com/honey-badger-io/honey-badger), a simple and fast
key/value database server that speaks RESP3. It stores data with
[badger-rs](https://github.com/honey-badger-io/badger-rs).

The port is in progress and cannot serve requests yet: see [PLAN.md](PLAN.md). It supports Linux
and macOS.

## Development

```sh
make build ver=1.2.3   # builds target/release/hb
make check             # formatting, clippy, tests
```

### Local badger-rs

The build uses a fixed revision of badger-rs from GitHub. To use a local checkout instead, create
`.cargo/config.toml` (ignored by git):

```toml
[patch."https://github.com/honey-badger-io/badger-rs"]
badger = { path = "/path/to/badger-rust/crates/badger" }
```

The next build then changes `Cargo.lock`; do not commit that change (CI would reject it).
