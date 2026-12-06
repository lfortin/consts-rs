# Context for working on consts-rs

This file is for a person or an agent changing the workspace. The user-facing contract is the root [README](README.md) and the README in each crate. Those describe the commands. This file describes the goal and the constraints that keep a change compatible with them.

## Goal

`consts-rs` prints a chosen number of significant digits of a mathematical constant. Each constant is a small command-line tool. Where more than one algorithm exists, every algorithm prints the same digits, so they can be compared. A long run can be stopped and continued from a JSON file of the working integers, and a later run can ask for more digits when the algorithm allows it.

The tools are libraries as well as binaries. Computation lives in `format_*` and `format_*_with_algo`. The binary only parses arguments and prints the result or `error: …`.

## Workspace

Rust edition 2024, so the toolchain must be 1.85 or newer. The workspace members are:

| Crate | Binary | Default algorithm | Other algorithms |
| --- | --- | --- | --- |
| `pi-digits` | `pi` | Chudnovsky | binary split, Machin |
| `e-digits` | `e` | binary split | Taylor, continued fraction |
| `golden-digits` | `golden` | Newton | integer square root, continued fraction |
| `sqrt2-digits` | `sqrt2` | Newton | continued fraction |
| `sqrt3-digits` | `sqrt3` | Newton | continued fraction |
| `cbrt2-digits` | `cbrt2` | Newton | Halley |
| `checkpoint` | none | shared resume and integer codecs | |

`checkpoint` is not a tool. The digit crates depend on it.

Big integers are `num-bigint`. One multiplication or division runs on one core. Release builds are the ones that matter for timing. Tests and `cargo clippy` can stay on the dev profile.

## Digit contract

- The request is a significant-digit count from 1 to `1_000_000_000` (`MAX_DIGITS` in each crate).
- One digit is the leading digit with no decimal point. Larger counts put the point after that digit.
- The last digit is rounded half up.
- Each computation keeps 20 guard digits (`GUARD_DIGITS`). The working scale is `digits - 1 + 20`.
- Algorithms for the same constant must agree with `format_*` at every count the tests cover. Resume must agree with `format_*_with_algo`.
- A new constant follows the same shape: a library crate, a `[[bin]]`, a README, and the table in the root README.

## Where to change things

- `*/src/lib.rs` holds the fresh algorithms and the rounding that turns a scaled integer into text.
- `*/src/resume.rs` holds the checkpoint types, the extend loop, and the fast path that reprints saved text.
- `*/src/main.rs` is the clap CLI. `--algo` (`-a`) selects the algorithm. `--resumable` takes no path. The file is `{binary}-{algo}.json` in the current directory.
- `checkpoint/src/lib.rs` holds atomic JSON, the doubling schedule, the hex and decimal integer codecs, and the shared square-root lift.

New Rust files keep the LGPL-3.0-or-later header used by the existing sources. The license is LGPL-3.0-or-later.

## Resume

`--resumable` persists the working integers and continues from that file. It does not read digits from stdin. Without the flag, the file is ignored.

These choices are part of the contract:

- A later run may ask for more digits, except `pi --algo machin` and `e --algo taylor`. Those terms are fixed at one scale. A different count is an error and must not change the file.
- The same count, or a shorter one, reprints saved text. Machin and Taylor accept only the same count. A file that already holds more digits than the request is not rewritten down.
- JSON uses `deny_unknown_fields`. Version is 1, with `tool` and `algo`. Counters are numbers. Big integers are strings: `0x` plus lowercase hex, or `-0x` when negative. Older decimal strings still load. Unprefixed hex is not accepted, because `"10"` would be ambiguous.
- The schedule is `0 → 1 → 2 → 4 → 8 → …`, then the exact final index when that index is not a power of two. `checkpoint::next_doubling` implements it.
- A checkpoint is written only at the end of a finished block. There is no timer and no signal handler. A crash or kill does not flush. The next run repeats the work since the last successful rename.
- The write is atomic: `*.json.tmp`, `sync_all`, then rename. A leftover `*.json.tmp` is never loaded. The finished file stays after a successful print.
- Two processes must not share one file. There is no lock.
- The computation is exactly the requested digit count. Do not add extra "runway" digits so that a slightly larger request is only a string read.

On a resumable run the code reprints saved text when the file already covers the request, otherwise it extends the series or the root and writes the checkpoint again, then records `digits` and `text`. `cached_output` and `store_output` do that without parsing the series integers. `store_output` splices `digits` and `text` into the existing file.

Root algorithms also store `seed`, the unrounded fixed-point digits including the 20 guard digits. A seed built only from the rounded text is about 20 digits short, and the lift then does a second full-size step. `display_and_seed` builds the rounded text and the seed from one decimal conversion. Do not add a second conversion of the same integer.

`isqrt_from_seed` doubles a known correct-digit count and stops once `correct >= scale`, then adjusts by at most a few units. The step cap is 64. If that adjustment cannot finish, it falls back to `n.sqrt()`.

Checkpoint JSON files in the repository root, if any are present, are data from real runs. Do not delete or overwrite them to make a benchmark.

## Checks

From the workspace root:

```bash
cargo test --offline --workspace --lib
cargo clippy --offline --workspace --all-targets -- -D warnings
```

Clippy is workspace-wide and denies the `clippy::all` group. Edition 2024 allows `if cond && let Some(...)`.

Time a change with a release binary. Compare a fresh run of the target digit count with a resume from a file that already exists. Creating the shorter file is a separate cost. A binary-split series is geometric: the last block is about half the work, so resume skips the prefix and still pays for the last merge and the final division.
