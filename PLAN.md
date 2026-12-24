# Honey Badger → Rust port plan

Port of [honey-badger](https://github.com/honey-badger-io/honey-badger) at commit `ead9c04`
(about 1,440 lines of Go, plus 580 of tests) to Rust, on top of [badger-rs](https://github.com/honey-badger-io/badger-rs).

**Status:** phases 1 and 2 done; phase 3 (protocol) is next.

**Goal:** a drop-in replacement for the Go `hb` binary. Same environment variables, same port, same
RESP replies, and the same data directory: a `data/db0` written by the Go server opens as is.

## Decisions

| Topic | Decision |
|---|---|
| Storage | Git dependency on `honey-badger-io/badger-rs`, pinned to a revision of `main`. A local checkout can be used through `[patch]` (see README) |
| Platforms | The first release supports Linux and macOS only; other targets fail to compile |
| Concurrency | One OS thread per connection, no async runtime. badger-rust is blocking (each commit waits for its writer thread), so async would need a thread pool for every command |
| Layout | One package: a library plus the `hb` binary, so integration tests can start servers in-process |
| Global state | None. Go's package-level `dbs` map and `config.Get()` become `Arc<Databases>` and `Config` values passed in, so tests can run in parallel on port 0 |
| Data type | Keys, values and arguments are `Vec<u8>`, never `String` (they may be any bytes) |
| Toolchain | Rust 1.100.0, edition 2024, same as badger-rust |
| Dependencies | `badger`, `log`, `jiff` (local time in logs), `thiserror`, `signal-hook`, `socket2`, `rlimit`; dev: `redis`, `proptest`, `tempfile` |

## Module map

| Go | Rust | Notes |
|---|---|---|
| `main.go` | `src/main.rs` | `-version` and `--version`; version from `HB_VERSION` at build time, else `0.0.0` |
| `config/` | `src/config.rs` | Parsing takes a lookup function, so tests do not modify the process environment |
| `logger/` | `src/logger.rs` | Small `log::Log` implementation writing to stderr. badger-rust already logs through `log` |
| `db/database.go`, `db/context.go` | `src/db.rs` | `Databases` (open, GC, close) and `Database` (get, set, delete) |
| `resp/commands/commands.go` | `src/resp/parser.rs` | Generic over `BufRead` |
| `resp/common/` | `src/resp/reply.rs` | `Reply` enum written straight to the output buffer; error types |
| `resp/commands/cmd_*.go` | `src/resp/commands/*.rs` | One file per command; dispatch with `match` |
| `resp/session.go` | `src/resp/session.rs` | No `Session` interface: it only exists in Go to avoid an import cycle |
| `server/` | `src/server.rs` | `bind` and `run` are separate, so tests can read the chosen port |

**Not ported, because nothing in the server uses it:** `Stats`, `Sync`, `DeleteByPrefix`, `Writer`,
and the file log sink (no environment variable enables it).

## Behavior to keep

- Limits: 1M array elements, 512 MB per bulk string, 4096-byte header lines, and at most 64 KB
  reserved before data arrives.
- Protocol errors get a reply and end the session. Command errors keep the session going.
- Replies are flushed only when the read buffer is empty (pipelining).
- A missing key replies `_\r\n` (RESP3 null), even if the client never sent `HELLO 3`.
- `DEL` retries on a transaction conflict and counts only keys that existed.
- GC runs every 60 minutes with ratio 0.5, on on-disk databases only.
- Databases are in memory unless `HB_DB_IN_MEM=false`.
- Log sources: sessions log as `server`, GC and closing databases as `badger`. The logger derives the
  source from the module, so these need an explicit `target:`.

## Where Rust needs something Go gives for free

| Go | Rust |
|---|---|
| Raises the open file limit at startup | Raise it with `rlimit`, or macOS stops at 256 files |
| Sets `TCP_NODELAY` on every connection | Call `set_nodelay(true)` |
| `:port` listens on IPv4 and IPv6 | Bind a dual-stack `[::]` socket with `socket2`; fall back to `0.0.0.0` if the host has no IPv6 |
| A read deadline wakes blocked sessions | Set the stop flag, then `shutdown(Read)` on a cloned stream. Sessions check the flag before each read, since Linux may still return data after it. After 5 s, `shutdown(Write)` ends sessions stuck writing (not `Both`: on macOS that fails with `ENOTCONN` after `shutdown(Read)`) |
| Closing the listener wakes `Accept` | Set a stop flag, then connect to ourselves once |
| `recover()` per session | `catch_unwind`; keep `panic = "unwind"` in release builds |
| `signal.Stop` lets a second signal kill | `signal_hook::flag::register_conditional_default` |
| `db.Close()` through a shared pointer | `DB::close` takes ownership: close through `Arc::try_unwrap` once sessions and GC have been joined |

## Fixes to Go behavior

The port fixes these instead of copying them. They are worth fixing in the Go server too:

1. **Reply injection.** `CLIENT <x>` and `HELLO 3 <x>` echo the argument in an error line. An argument
   containing `\r\n` breaks the reply stream. Replace control characters before echoing.
2. **Port wraparound.** `HB_PORT=84486` is truncated to 16 bits and becomes 18950 by accident; other
   values become a wrong port. Fall back to the default and log a warning.
3. **HELLO version.** Go checks the version only when it is the sole argument, so `HELLO 2 SETNAME x`
   and `HELLO abc SETNAME x` are accepted and reply `proto: 3`. Check it in every case.
4. **GC noise.** "No cleanup needed" (`Error::NoRewrite`) is logged as a warning every hour. Log it as
   info, and keep warnings for every other GC error.

## Other differences from Go

- **Values of 1 MiB and more in memory.** Go Badger refuses values over 1 MiB in in-memory mode, and a
  value of exactly 1,048,576 bytes crashes the whole Go server (index out of range in `writeToLSM`).
  badger-rs accepts values up to about 9.6 MB, 15% of the memtable size; larger ones fail with
  `Txn is too big`. The port keeps the higher limit.
- **Huge TTLs.** `SET k v EX 9223372036854775807` overflows in Go and the key expires at once.
  badger-rs keeps the key.
- **Command line.** `-version` and `-h` work as in Go, but `-version=true` and extra arguments are
  errors instead of being accepted.

## Phases

Each phase ends with `cargo fmt --check`, `clippy -D warnings` and all tests passing.

1. **Skeleton.** Cargo package, toolchain files, Makefile (`build`, `dev`, `run`, `test`, `check`),
   config, logger, `-version`. *Done when* `hb -version` works and the config tests pass.
2. **Storage.** `Databases` and `Database`, GC thread, close. *Done when* the `db` tests are ported,
   including GC running while databases open, and TTL and reopen from disk are tested.
3. **Protocol.** Parser, replies, all seven commands. *Done when* `commands_test.go` is ported, with
   the round-trip fuzz test as a `proptest` and `FuzzParse` as a `cargo-fuzz` target (`make fuzz`).
4. **Server.** Sessions, pipelining, graceful shutdown, signals. *Done when* `server_test.go` is
   ported using the `redis` crate, plus tests for pipelining, a panicking command, `SIGTERM`,
   and stopping while a client does not read its replies.
5. **Parity.** A script sends the same bytes to the Go and Rust servers and compares replies
   (ignoring `HELLO` field order and `id`), and each server opens a directory written by the other.
   *Done when* the only differences are the ones listed above.
6. **Performance.** `redis-benchmark` against both servers, then fix what it shows (see Risks).
7. **Release.** README, CLAUDE.md, Dockerfile and release workflow. (CI runs `make check` since phase 1.)

## Risks

**badger-rs is slower, mostly for single-key writes.** One run of a quick test on this Mac: 50 threads, 200,000
operations, 3-byte values, no network.

| Operation | Go Badger | badger-rust |
|---|---|---|
| set, in memory | 317,000/s | 75,000/s |
| get, in memory | 1,263,000/s | 538,000/s |
| set, on disk | 396,000/s | 95,000/s |
| get, on disk | 653,000/s | 588,000/s |

The Go README reports about 258,000 `SET`/s through the whole server, so writes would be the
bottleneck. The cause is not known yet; it is inside badger-rs, not here. It does not block phases 1
to 5.

**The pinned badger-rs lacks the corrupt-block fixes.** The pin is `58e1912` (`main`). The two
compaction fixes in badger-rs PR #4 are not merged yet; move the pin once they are.

**Windows has no directory lock** in badger-rs, so two servers could open the same data. The Go
README says Windows works; supporting it here needs that lock first.
