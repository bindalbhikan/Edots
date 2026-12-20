# Ultron in Rust

Ultron's move from Python to Rust (owner, 14 Dec 2026; production from 20 Dec 2026). A bot runs on Rust when
`scripts/github/engine.conf` says so and its whole Rust run (`ultron run <bot>`) has matched Python in rehearsals on real runs;
every other bot still runs `python run.py <bot>`. How a bot moves, the switch and the way back:
[docs/production.md](docs/production.md).

Why Rust: the owner's rewrite tech decision of 12 Dec 2026 (Rust over Go, one workspace, Polars). What the bots spend their time on
today: [docs/phase-0.md](docs/phase-0.md).

## Layout

One Cargo workspace (`rust/Cargo.toml`), Rust 1.97.0 pinned in `rust-toolchain.toml`.

| Crate | What is in it | Status |
|---|---|---|
| `ultron-core` | `config` (agent.toml / `.env`, same keys as Python), `paths`, `retry`, `http` (safe-retry rule), `gauth` + `drive` (Drive files and folders, md5 check before every upload try), `telegram` (HTML send with plain fallback, `split_html`, files), `xlsx` (rust_xlsxwriter write, calamine read, Polars frame) | ✅ ported, tested |
| `ultron-portals` | `omsguru`: login, order list (7-day pieces, 2,500 cap), order pages, search, warehouses, channels, failed / unmanaged listings, inventory push and exports | ✅ ported, matches Python on the saved pages |
| `ultron-agent` | `sql`: the agent's SQL guard (one SELECT / WITH, named tables only) | ✅ ported, matches Python on 35 queries |
| `ultron-workings` | the workings, one by one: `ajio_tat` rules (status, TAT, merge, tickets, reports); `shadow_kit` and the stock, ERP, AJIO and batch workings in shadow | 🔧 AJIO TAT in shadow next to Python ([docs/ajio-tat.md](docs/ajio-tat.md)); the others per bot in [docs/shadows.md](docs/shadows.md) |
| `ultron-myntra` | the Myntra workings in shadow next to Python: bundle reader, cell-by-cell compare, Python number formats, one module per working | 🔧 per working in [docs/myntra.md](docs/myntra.md) |
| `ultron-sales` | the Flipkart, sale and business report workings in shadow next to Python: generic bundle compare, Python number formats, one module per bot | 🔧 morning, Flipkart TAT, business report (payment recon, P&L), portal sale, daily sale, work schedule, Flipkart listing file, Flipkart calculator, Flipkart Final TP update; per bot in [docs/shadows.md](docs/shadows.md) |
| `ultron-cli` | the `ultron` binary: same bot names as `run.py`; `ultron run <bot>` runs a bot whole (docs/production.md); a bot not ported yet exits 2 and says to use Python | 🔧 tools (`check-sql`, `omsguru-page`, `read-xlsx`) `ajio-tat --shadow`, `myntra --shadow`, `shadow <bot>` |

## Rules carried over (bug report 12 Dec 2026)

- **Only a safe request is retried after a timeout.** GET / HEAD / OPTIONS (or a call the code marks safe,
  like a token refresh) are retried on timeouts, dropped connections, 5xx and 429. A request that changes
  something (an inventory push, a Telegram send) is sent again only when it never reached the server
  (`ultron_core::http`). Python resends a Telegram message after a timeout; Rust does not, on purpose.
- **The agent's SQL tool reads only named tables** (`ultron_agent::sql`).
- No login, cookie, token, customer data or Drive / chat id in this folder: fixtures are made-up pages.

## Build and test

```
cd rust
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --bin ultron     # target/release/ultron
```

## Same answers as Python

`rust/fixtures/omsguru/` holds made-up OMSGuru pages. `rust/tools/golden.py` runs the **real Python code** on
them (and on the Telegram / sheet-name / SQL cases) and writes `rust/fixtures/golden/*.json`; the Rust tests
read those files and must give the same answer. The OMSGuru client test serves the pages from a local server,
so login, paging and retries are checked end to end.

After a change to the Python side, regenerate and commit the goldens from the repo root:

```
python rust/tools/golden.py
```

CI (`Dev - Rust checks`, `.github/workflows/rust.yml`) runs fmt, clippy and the tests, and regenerates the
goldens from Python and fails if they changed without a commit.

## Release build

`Dev - Rust release` (`.github/workflows/rust-release.yml`) runs only when something under `rust/` changes on
main (or by hand): it tests, builds `ultron` for Linux and Windows and puts both zips on a GitHub pre-release
`rust-<commit>`. Bot runs never compile Rust; when a bot moves, its workflow downloads that prebuilt binary.

## Next

1. First working in Rust, side by side with Python: AJIO TAT 🔧 runs in shadow after every 6 PM run
   ([docs/ajio-tat.md](docs/ajio-tat.md)); its parallel OMSGuru searches (336 searches ≈ 82 s one by one in Python)
   are the opt-in live part. The owner decides the switch once the shadow runs match.
2. Portal clients one at a time (AJIO seller, Flipkart, Myntra), each checked on saved pages first.
3. A bot moves to Rust only after its dry runs match Python; its workflow then downloads the release binary.
