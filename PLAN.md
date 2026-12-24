# Honey Badger in Rust: plan

A Rust implementation of [honey-badger](https://github.com/honey-badger-io/honey-badger), on Tokio and
[badger-rs](https://github.com/honey-badger-io/badger-rs).

**Status: on hold until badger-rs uses Tokio.** Phases 1 and 2 are done. Phase 2b (move to Tokio) starts
once badger-rs has [what we need](#what-we-wait-for).

**Goal:** a drop-in replacement for the Go `hb` binary *seen from outside*: same environment
variables, port, RESP replies and data directory (a `data/db0` written by the Go server opens as is).

**Not a goal:** the same structure inside. The Go code (at commit `ead9c04`) tells us what the server
does, not how to build it. Where Rust or Tokio has its own way, we use that.

## Decisions

| Topic | Decision |
|---|---|
| Runtime | Tokio, multi-threaded. One task per connection |
| Storage calls | Awaited, through an async API in badger-rs. We wait for that instead of wrapping today's blocking one: see [Tokio and badger-rs](#tokio-and-badger-rs) |
| Protocol | Our own `tokio_util::codec` decoder and encoder, as the limits below must be exact |
| Commands | Parsed into a `Command` enum before anything runs, so execution only sees valid input |
| Data type | `bytes::Bytes` for keys, values and arguments (they may be any bytes). Never `String` |
| Errors | `thiserror` enums. The type says whether an error ends the session or only fails one command |
| Shutdown | `CancellationToken` to signal, `TaskTracker` to wait |
| Logging | `tracing`, with one span per session. badger-rs logs through `log`, which `tracing-subscriber` also collects |
| Global state | None, so tests can run in parallel on port 0 |
| Layout | One package: a library plus the `hb` binary |
| Platforms | Linux and macOS only; other targets fail to compile. CI covers Linux; run `make check` on a Mac |
| Storage crate | `honey-badger-io/badger-rs`, pinned to a revision of `main`. `[patch]` selects a local checkout (see README) |
| Toolchain | Rust 1.100.0, edition 2024 |
| Dependencies | `badger`, `tokio`, `tokio-util`, `futures-util`, `bytes`, `thiserror`, `tracing`, `tracing-subscriber`, `socket2`, `rlimit`; dev: `redis`, `proptest`, `tempfile` |

`jiff`, `signal-hook` and our own logger go away.

## Architecture

```text
socket ─► RespDecoder ─► Request ─► Command ─► execute ─► Reply ─► RespEncoder ─► socket
          (framing,      (Vec of    (enum,     (session   (enum)
           limits)        Bytes)     checked)   + storage)
```

| Module | Holds |
|---|---|
| `main.rs` | Arguments, logging, open file limit, signals |
| `config.rs` | `Config`, with `Storage::{InMemory, OnDisk(PathBuf)}` instead of a flag and a path that only sometimes counts |
| `db.rs` | `Databases`, `Database`, `DbIndex` |
| `resp.rs` | `RespDecoder`, `RespEncoder`, `Request`, `Reply`, `ProtocolError` |
| `command.rs` | `enum Command`, `TryFrom<Request>`, `CommandError` |
| `session.rs` | State of one connection (id, name, database), its loop, and `execute` |
| `server.rs` | `Server::bind`, `local_addr`, `run(shutdown)` |

- **Invalid states do not compile.** `DbIndex` can only be made within `max_dbs`. `SET`'s TTL is an
  `Option<Duration>`, checked while parsing. `Databases::close(self)` takes ownership, so nothing can
  use it afterwards.
- **Opening databases.** One `tokio::sync::OnceCell` per index. Two sessions cannot open the same
  database twice, a slow open does not hold up other databases, and a failed one can be retried.
- **GC** is a task: `tokio::time::interval`, awaiting badger-rs's GC.
- **Panics** end only their own task. The server logs them; no `catch_unwind`. Keep `panic = "unwind"`.
- **Shutdown.**
  1. `SIGINT` or `SIGTERM` cancels the token. A second signal exits at once.
  2. The listener stops. Sessions stop reading, answer the commands already received, and flush.
  3. After 5 s, sessions still running (stuck writing, say) are aborted.
  4. Once all tasks have ended, `Databases::close` closes the databases.

## Tokio and badger-rs

Today badger-rs blocks in two places: a commit waits for the writer thread, and **starting any transaction,
even a read, waits for the commits in flight**. Usually that takes microseconds. When a memtable flush
stalls it takes much longer, and could block every Tokio worker, including timers and shutdown.

Measured on this Mac (8 cores): 50 tasks, in memory, 3-byte values, no network. The numbers are
operations per second, from three rounds each.

| How | Get | Set | 80% get, 20% set | Workers can block |
|---|---|---|---|---|
| `spawn_blocking` for each operation | 111,000-116,000 | 53,000-60,000 | 93,000-98,000 | no |
| `block_in_place` | 451,000-462,000 | 94,000-113,000 | 192,000-217,000 | no |
| Call directly | 653,000-663,000 | 138,000-141,000 | 282,000-307,000 | yes |
| Await the commit (needs a badger-rs change) | 652,000-657,000 | 167,000-175,000 | 297,000-311,000 | only on starting a transaction |
| One OS thread per connection (the old plan) | 482,000-486,000 | 87,000-133,000 | not measured | - |

The Await row is from a scratch copy of badger-rs where only the commit could be awaited. It is the
fastest for writes and about as fast as calling directly for the rest, so we wait for badger-rs instead
of building on `block_in_place` and replacing it later.

### What we wait for

The port continues once a revision of badger-rs on `main` can, without blocking a Tokio worker:

- start a transaction, including its wait for the commits in flight;
- commit, including when the write queue (1,000 entries) is full or a memtable flush stalls;
- open and close a database, and run value log GC.

Reads may still touch the disk directly: they are short, and usually served from memory. The on-disk
format must stay compatible with Go Badger.

## Behavior to keep

- Limits: 1M array elements, 512 MB per bulk string, 4096-byte header lines, and at most 64 KB
  reserved before data arrives.
- Protocol errors get a reply and end the session. Command errors keep the session going.
- Replies are flushed only once no complete command is left in the read buffer (pipelining).
- A missing key replies `_\r\n` (RESP3 null), even if the client never sent `HELLO 3`.
- `DEL` retries on a transaction conflict and counts only keys that existed.
- GC runs every 60 minutes with ratio 0.5, on on-disk databases only.
- Databases are in memory unless `HB_DB_IN_MEM=false`. Their directories have mode `0700`.
- `TCP_NODELAY` is set on every connection.
- The server listens on IPv4 and IPv6: a dual-stack `[::]` socket made with `socket2`, or `0.0.0.0` if
  the host has no IPv6.
- The open file limit is raised at startup, or macOS stops at 256 files.

**Left out, because nothing in the Go server uses it:** `Stats`, `Sync`, `DeleteByPrefix`, `Writer`,
and the file log sink.

## Fixes to Go behavior

We fix these instead of copying them. They are worth fixing in the Go server too:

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
  `Txn is too big`. We keep the higher limit.
- **Huge TTLs.** `SET k v EX 9223372036854775807` overflows in Go and the key expires at once.
  badger-rs keeps the key.
- **Command line.** `-version` and `-h` work as in Go, but `-version=true` and extra arguments are
  errors instead of being accepted.
- **Log format.** `tracing`'s format replaces Go's.
- **Panics.** A panic ends its session at once: replies not yet flushed are lost, where Go still sends them.

## Phases

Each phase ends with `make check` passing.

1. **Skeleton.** Done.
2. **Storage.** Done, with threads and a blocking API.

   **2b. Move to Tokio.** *On hold: needs [Tokio in badger-rs](#what-we-wait-for).* Rework what
   exists: `#[tokio::main]`, `tracing` instead of `logger.rs`, `Storage` in the config, and `db.rs`
   with an async API, `OnceCell`, `DbIndex`, a GC task and `close(self)`. Move the badger-rs pin to
   the revision with Tokio. *Done when* the storage tests pass on the async API, and a test shows
   that timers still fire while a storage call waits.
3. **Protocol.** Decoder, encoder, `Command` with all seven commands, and `execute`. *Done when* the
   cases of `commands_test.go` are covered, a `proptest` shows that a request decodes the same however
   its bytes are split, and `make fuzz` runs a `cargo-fuzz` target for the decoder.
4. **Server.** Listener, sessions, pipelining, shutdown, signals. *Done when* the cases of
   `server_test.go` are covered using the `redis` crate, plus pipelining, a panicking command,
   `SIGTERM`, and stopping while a client does not read its replies.
5. **Parity.** A script sends the same bytes to the Go and Rust servers and compares replies
   (ignoring `HELLO` field order and `id`), and each server opens a directory written by the other.
   *Done when* the only differences are the ones listed above.
6. **Performance.** `redis-benchmark` against both servers, then fix what it shows (see Risks).
7. **Release.** README, CLAUDE.md, Dockerfile and release workflow.

## Risks

**The port depends on badger-rs moving to Tokio.** Nothing here moves until then. If it takes too long,
`block_in_place` works with badger-rs as it is, and only the inside of `db.rs` would change later.

**badger-rs is slower, mostly for single-key writes.** One run of a quick test on this Mac: 50 threads, 200,000
operations, 3-byte values, no network.

| Operation | Go Badger | badger-rust |
|---|---|---|
| set, in memory | 317,000/s | 75,000/s |
| get, in memory | 1,263,000/s | 538,000/s |
| set, on disk | 396,000/s | 95,000/s |
| get, on disk | 653,000/s | 588,000/s |

The Go README reports about 258,000 `SET`/s through the whole server, so writes would be the
bottleneck. The cause is not known yet; it is inside badger-rs, not here. It does not block phases 2b
to 5.

**The pinned badger-rs lacks the corrupt-block fixes.** The pin is `58e1912`. The fixes are now on
`main` (PRs #4 and #5); phase 2b moves the pin past them. PR #6, about corrupt value log entries, is still open.

**Windows has no directory lock** in badger-rs, so two servers could open the same data. The Go
README says Windows works; supporting it here needs that lock first.
