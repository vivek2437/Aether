# Contributing to Aether

Contributions, bug reports, strength improvements, and documentation updates are very welcome!

---

## Development Setup

1. Install stable Rust (`edition 2021`) via [rustup](https://rustup.rs/).
2. Fork and clone the repository:
   ```bash
   git clone https://github.com/vivek2437/Aether.git
   cd Aether
   ```
3. Build and run the verification suite:
   ```bash
   cargo build --release
   cargo clippy --all-targets -- -D warnings
   cargo test
   ```

---

## Project Standards

- **Pure Rust, Zero External Crates:** Keep the engine binary `std`-only with zero runtime dependencies.
- **Safety First:** `#![forbid(unsafe_code)]` is enforced crate-wide.
- **Modular Structure:** Keep source files clean, single-purpose, and under ~600 lines.
- **No Placeholders:** Do not submit `todo!()`, `unimplemented!()`, or untested stubs.
- **Correctness Gates:** Every PR must pass:
  - `cargo clippy --all-targets -- -D warnings` (zero warnings)
  - `cargo test` (unit, move generation, Zobrist/draw, search, and UCI suites)
  - `cargo test --release --test perft -- --ignored` if move generation or `Board` was touched

---

## Testing Search & Evaluation Changes (SPRT)

Changes to search pruning, move ordering, or evaluation weights must demonstrate either:
- Deterministic node reduction (`./target/release/aether bench 6`) or puzzle improvement, **or**
- Positive Elo in a multi-game match against the previous `main` binary via `cutechess-cli` / `fastchess` using [`openings.pgn`](openings.pgn):

```bash
fastchess \
  -engine cmd=./target/release/aether_pr name=PR option.Hash=64 \
  -engine cmd=./target/release/aether_base name=Base option.Hash=64 \
  -each tc=5+0.05 \
  -rounds 100 -games 2 -repeat -recover \
  -openings file=openings.pgn format=pgn order=random \
  -sprt elo0=0 elo1=10 alpha=0.05 beta=0.05
```

---

## Pull Request Checklist

1. Create a descriptive branch (`git checkout -b feat/see-pruning` or `fix/uci-parse`).
2. Add or update unit/integration tests covering your changes.
3. Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`.
4. Include `bench 6` node counts and any match/SPRT results in your PR description.
