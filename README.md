# Aether Chess Engine

**Aether** is a complete, UCI-compatible chess engine written from scratch in pure Rust (standard library only, `#![forbid(unsafe_code)]`, zero external crate dependencies).

**Status:** Unrated. Not yet submitted to rating lists. Match results below are relative to other engines, not a rating.

---

## Features

- **Board & Move Generation**
  - 64-bit little-endian rank-file bitboards (`A1 = 0 .. H8 = 63`) paired with a 64-square mailbox
  - Fancy magic bitboards initialized deterministically at startup using a fixed-seed SplitMix64 PRNG in `OnceLock`
  - Incremental PSQT scores, game phase, and pawn-structure Zobrist key updated in `make_move` / `unmake_move`
  - Fully legal move generation (castling rules, pins, double check, promotions, en passant including horizontal/diagonal discovered checks)
  - Validated 6-field FEN parsing and serialization without panicking on malformed input
  - Compact 16-bit `Move` encoding and stack-allocated `MoveList`
- **Hashing & Draw Rules**
  - Compile-time deterministic full and pawn-only Zobrist keys updated incrementally in `make_move` / `unmake_move` and `make_null_move`
  - Threefold repetition within the reversible move window, fifty-move rule, and insufficient material (`K vs K`, `K+minor vs K`, same-colored bishops)
- **Tapered Evaluation**
  - `Evaluator` trait boundary (`ClassicalEvaluator`) cleanly separating search from static evaluation
  - 24-phase midgame/endgame interpolation with a 256 KB `PawnTable` cache
  - Piece-square tables, pawn structure (doubled, isolated, backward), rank-scaled passed pawns, bishop pair, safe piece mobility, king safety (pawn shield, open files, multi-attacker danger), center control, rooks on open/semi-open files & 7th rank, knight outposts, endgame king activity & mop-up, and drawish-ending scaling (`K+N+N`, opposite-colored bishops, minor pawnless endgames)
  - Verified color-flipped mirror symmetry
- **Search**
  - Iterative deepening with Principal Variation Search (PVS), aspiration windows, mate-distance pruning, in-tree repetition/50-move draws, and triangular PV tracking
  - 4-entry cache-line-bucketed Transposition Table (`Lemire` indexing) with depth/age replacement, ply-adjusted mate scores, `Hash` (`1..256` MB, default `64` MB), and `Clear Hash`
  - Quiescence search with stand-pat, delta pruning, `SEE >= 0` capture filtering, depth-0 TT probing, and full check evasions
  - Static Exchange Evaluation (`SEE`) with sliding-piece x-ray battery discovery and O(1) trivial-capture fast paths
  - Staged move ordering: TT move, `SEE >= 0` MVV-LVA captures, promotions, 2 killers per ply, countermoves, gravity/aging history heuristic, and `SEE < 0` captures
  - Null-move pruning (non-pawn zugzwang guard), Reverse Futility Pruning (`improving` aware), Quiet Futility Pruning, Late Move Pruning, logarithmic LMR (`OnceLock` table), check extensions, Internal Iterative Reductions, advancing passed-pawn guards, and Singular Extensions (with isolated excluded-move TT probing)
  - Responsive time control (`movetime`, `wtime/btime/winc/binc/movestogo`, `depth`, `nodes`, `infinite`, `Move Overhead`) with ~2048-node atomic `stop` polling
- **UCI Protocol & CLI**
  - Asynchronous search thread so `isready` and `stop` respond without waiting for search completion
  - `uci`, `isready`, `ucinewgame`, `position`, `go`, `stop`, `quit`, `setoption name Hash|Clear Hash|Move Overhead`, and debug `d`
  - Built-in CLI `perft`, `divide`, deterministic 18-position `bench`, and `epd <file> <movetime_ms>` tactical runner

---

## Architecture

```
                         +--------------------+
                         |      main.rs       |
                         | (uci/bench/perft/  |
                         |        epd)        |
                         +---------+----------+
                                   |
                         +---------v----------+     +--------------------+
                         |       uci.rs       |     |       epd.rs       |
                         | (stdin/stdout loop |     |  (SAN + EPD suite  |
                         |  + worker thread)  |     |      runner)       |
                         +---------+----------+     +---------+----------+
                                   |                          |
          +------------------------+--------------------------+
          |                                                   |
+---------v----------+    +--------------------+    +---------v----------+
|     search.rs      |--->|  transposition.rs  |    |      see.rs        |
| (PVS, QS, LMR, RFP,|    | (4-slot bucket TT, |<---| (Static Exchange   |
|  SE, killers/hist) |    |  depth/age, mates) |    |  Eval w/ x-rays)   |
+---------+----------+    +--------------------+    +--------------------+
          |
          +-----------------------+-------------------------+
          |                       |                         |
+---------v----------+  +---------v----------+    +---------v----------+
|   evaluation.rs    |  |     movegen.rs     |    |      board.rs      |
| (Evaluator trait,  |  | (legal, pseudo,    |--->| (bitboards, FEN,   |
|  PawnTable, MG/EG) |  |  tactical, perft)  |    |  make/unmake, draw)|
+--------------------+  +---------+----------+    +----+----+----+-----+
                                  |                    |    |    |
                         +--------v--------------------v+   |    |
                         |           move.rs            |   |    |
                         |  (16-bit Move + MoveList)    |   |    |
                         +------------------------------+   |    |
                                                            |    |
                    +---------------------------------------+    |
                    |                                            |
          +---------v----------+                       +---------v----------+
          |    bitboard.rs     |                       |     zobrist.rs     |
          | (u64 ops, magics)  |                       | (full + pawn keys) |
          +---------+----------+                       +---------+----------+
                    |                                            |
                    +--------------------+-----------------------+
                                         |
                               +---------v----------+
                               |    constants.rs    |
                               | (Square, Piece,    |
                               |  Castling, limits) |
                               +--------------------+
```

---

## Build & Run

Requirements: stable Rust (`edition 2021`). No external dependencies.

```bash
# Optimized release build (opt-level = 3, lto = "fat", codegen-units = 1, panic = "abort")
cargo build --release
```

Run modes:

```bash
# Interactive UCI mode (default)
./target/release/aether

# Deterministic 18-position benchmark (default depth 6)
./target/release/aether bench
./target/release/aether bench 6
./target/release/aether bench 8

# Tactical EPD suite evaluation
./target/release/aether epd tests/fixtures/tactical_suite.epd 80

# Perft & perft divide
./target/release/aether perft 6
./target/release/aether perft 5 "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1"
./target/release/aether divide 3
```

---

## UCI Usage & GUI Setup

### Supported UCI Commands

- `uci` — prints engine identity and options, then `uciok`:
  ```text
  id name Aether 0.1.0
  id author Aether Contributors
  option name Hash type spin default 64 min 1 max 256
  option name Clear Hash type button
  option name Move Overhead type spin default 30 min 0 max 1000
  uciok
  ```
  - `Hash`: transposition table size in MB (`1..256`, default `64`).
  - `Clear Hash`: immediately wipes all transposition table entries and resets table generation age.
  - `Move Overhead`: safety margin in milliseconds (`0..1000`, default `30`) reserved from remaining clock time on each search to cover IPC/thread scheduling latency.
- `isready` — responds `readyok` immediately (even during `go infinite`)
- `ucinewgame` — clears transposition table, killers, countermoves, pawn cache, and history heuristics
- `setoption name Hash value <MB>` — resizes the transposition table (`1..256` MB)
- `setoption name Clear Hash` — clears the transposition table immediately
- `setoption name Move Overhead value <ms>` — sets the time-control safety buffer (`0..1000` ms)
- `position startpos [moves ...]` / `position fen <fen> [moves ...]`
- `go [depth <n>] [movetime <ms>] [wtime <ms>] [btime <ms>] [winc <ms>] [binc <ms>] [movestogo <n>] [nodes <n>] [infinite]`
- `stop` — halts the active search thread and emits `bestmove`
- `d` — prints an ASCII diagram, FEN, and Zobrist key (debug helper)
- `quit` — terminates search and exits cleanly

### Connecting to Chess GUIs

Point any UCI-compatible GUI to the compiled release binary (`target/release/aether.exe` on Windows or `target/release/aether` on Linux/macOS):

- **Arena**: `Engines -> Install New Engine...` -> select the `aether` binary -> protocol `UCI`.
- **Cute Chess**: `Tools -> Settings -> Engines -> +` -> select `aether.exe`, Protocol `UCI`.
- **Lucas Chess**: `Tools -> Engines -> External engines -> New` -> browse to `aether`, Alias `Aether`.
- **Scid / Scid vs. PC**: `Tools -> Analysis Engines -> New` -> Command = path to `aether`, Protocol `UCI`.

### Visual Guide: Relative Strength Checks in Cute Chess GUI

Use **Cute Chess** alongside Stockfish's `UCI_LimitStrength` option and [`openings.pgn`](openings.pgn) as a **quick check of relative strength against a handicapped Stockfish**.

> **Important:** **Aether is unrated.** `UCI_Elo` is Stockfish's own approximate internal handicap calibration, not a formal rating list—true Elo requires multi-engine gauntlets across a large opening suite or independent testing on lists like CCRL.

```mermaid
flowchart TD
    A["1. Build Release Binary (cargo build --release)"] --> B["2. Tools > Settings > Engines > +"]
    B --> C["Add Aether (Command: target/release/aether.exe, uci, Hash: 64)"]
    B --> D["Add Stockfish (Protocol: uci, Threads: 1, Hash: 64)"]
    D --> E["Stockfish Advanced: UCI_LimitStrength = on, UCI_Elo = 1600"]
    C --> F["3. Tournament > New (Round-robin, 1 thread, paired openings)"]
    E --> F
    F --> G["Time Control: Tournament Mode, Moves = 0, Time = 5 Minutes, Inc = 10.00s"]
    G --> H["4. View > Tournament Results (Read Score % and Relative Diff)"]
    H --> I{"Score between 35% and 65%?"}
    I -- "Yes" --> J["Shows relative strength at this handicapped SF UCI_Elo (not an official rating)"]
    I -- "Score > 65%" --> K["Raise Stockfish UCI_Elo (+200) and re-test"]
    I -- "Score < 35%" --> L["Lower Stockfish UCI_Elo (-200) and re-test"]
```

1. **Add Engines (`Tools -> Settings -> Engines -> +` bottom-left):**
   ```text
   Name:              Aether
   Command:           <path-to-repo>/target/release/aether.exe
   Working Directory: <path-to-repo>/target/release
   Protocol:          uci
   ```
   *(Click the **wrench icon -> Advanced** to set `Hash = 64`. For Stockfish, also set `Threads = 1`, `Hash = 64`, check `UCI_LimitStrength`, and set `UCI_Elo = 1600`.)*

2. **Configure Time Control (`Tournament -> New -> Time Control`):**
   ```text
   Mode:       (o) Tournament       [NOT Infinite!]
   Moves:      0
   Time:       5.00   [Minutes]
   Increment:  10.00 sec
   ```

3. **Configure Games & Opening Variety (`Tournament -> New`):**
   - **Tournament type**: `Round-robin`, **Games per encounter**: `2` (with **Repeat openings** and **Swap sides** enabled)
   - **Opening suite**: [`openings.pgn`](openings.pgn) contains 20 balanced openings for quick smoke tests; for serious 100+ game runs, use a larger neutral opening book/suite.

4. **Read Relative Match Scores (`View -> Tournament Results`):**
   - Cute Chess reports `Score % = (Wins + 0.5 * Draws) / Games` and the relative score difference against the chosen `UCI_Elo` handicap:
     | Score vs. Handicapped SF | Relative Difference | Interpretation |
     |---:|---:|---|
     | `~24%` | `~ -200` | Substantially weaker than this SF handicap |
     | `~36%` | `~ -100` | Slightly weaker than this SF handicap |
     | `~50%` | `~ 0` | Roughly even against this SF handicap |
     | `~64%` | `~ +100` | Slightly stronger than this SF handicap |
     | `~76%` | `~ +200` | Substantially stronger than this SF handicap |
   - To end a live human/bot game tab early in Cute Chess, close the game tab (`x` or `File -> Close`).

### Tournament Testing with `cutechess-cli` / `fastchess`

Recommended settings: single thread (`Threads=1`), `Hash=64` MB, `tc=300+10` (5 minutes + 10s increment), paired openings with colors reversed (`-repeat -games 2`). [`openings.pgn`](openings.pgn) works for quick verification; substitute a larger opening suite for serious 100+ game tests.

Example using `cutechess-cli`:

```bash
cutechess-cli \
  -engine name=Aether_0.1.0 cmd=./target/release/aether proto=uci option.Hash=64 \
  -engine name=Opponent cmd=/path/to/opponent proto=uci option.Hash=64 option.Threads=1 \
  -each tc=300+10 \
  -games 2 -rounds 50 -repeat -recover \
  -openings file=openings.pgn format=pgn order=random \
  -pgnout results.pgn
```

Example using `fastchess`:

```bash
fastchess \
  -engine cmd=./target/release/aether name=Aether_0.1.0 option.Hash=64 \
  -engine cmd=/path/to/opponent name=Opponent option.Hash=64 option.Threads=1 \
  -each tc=300+10 \
  -rounds 50 -games 2 -repeat -recover \
  -openings file=openings.pgn format=pgn order=random \
  -pgnout results.pgn
```

---

## Match Results (unrated)

- **Build & Hardware:** `Aether 0.1.0` (`target/release/aether.exe`, commit `d47f953` / `v0.1.0` release binary, `SHA-256: 9ca2f67ab74b35709ecfeadf31e851cb1e55cfbba5cfa3926b2edd989997c40c`), single-threaded, `Hash=64` MB (`Move Overhead=30` ms default), Windows 11, Intel Core i5-11400H, 8 GB RAM (plugged in, High Performance power plan).
- **Runner & Settings:** **Cute Chess `1.5.1`**, time control `120+0.1` (`2` minutes + `0.1`s increment), `60` games (`20` per opponent, paired alternating White/Black), `Hash=64` MB per engine, `1` thread per engine, pondering off, no adjudication, no engine opening books, `concurrency=4` (confirmed from `cutechess.ini` and game timestamps). No opening suite was loaded (`0` `{book}` plies; engines started from the initial position each game, yielding `20` distinct ECO `[Opening]` labels and `39` distinct first-8-ply lines).
- **Opponents:** `K2 0.99` (`k2_099.exe`, `id name K2 v.0.99`, 32-bit x86, `Hash=64`, `Randomness=true`), `Lux 5.0` (`an.exe` / `an` in PGN, `id name Lux 5.0`, 64-bit x64, `Threads=1`, `Hash=64`), and `Stockfish 19` (`stockfish-windows-x86-64-universal.exe`, `Threads=1`, `Hash=64`, `Move Overhead=30`, `UCI_LimitStrength=true`, `UCI_Elo=2650`).

| Opponent | Rating reference | Games | W | D | L | Score |
|---|---|---:|---:|---:|---:|---:|
| `K2 v.0.99` | CCRL 40/15: `2713` (as supplied) | 20 | 12 | 2 | 6 | 65.0% |
| `Lux 5.0` (`an` in PGN) | CCRL 40/15: `2814` (as supplied) | 20 | 3 | 5 | 12 | 27.5% |
| `Stockfish 19` | not a rating (`UCI_LimitStrength`, `UCI_Elo 2650`) | 20 | 12 | 2 | 6 | 65.0% |
| **Overall** | — | **60** | **27** | **9** | **24** | **52.5%** |

- **Match breakdown (`aether_gauntlet.pgn`):** `+12 =4 -14` as White (`46.7%`), `+15 =5 -10` as Black (`58.3%`); `51` checkmates (`22` White mates, `29` Black mates), `6` threefold-repetition draws, `2` insufficient-material draws, `1` fifty-move-rule draw, `0` stalemates, **`0` forfeits or crashes**. Aether's median search depth was **`15`** across `4,785` searched moves (`min = 1`, `max = 127`).
- **Release PGN asset:** To be attached to `v0.1.0` as `aether-0.1.0-anchor-gauntlet-120p0.1-60games.pgn` (`SHA-256: E6362497E0719C2FA4BCD20162B07662D6CB9CEE826A211B4E5CA9D4DEED4017`).
- **Earlier runs (PGNs not retained on release, not independently verifiable):** Excluded from the table and rating estimate above (e.g., an earlier reported 50-game run against Stockfish 19 at `UCI_Elo=2300` at `300+10`, reported as `+44 =3 -3` / `91.0%` with 8 time forfeits — kept out of verified release metrics).

### Anchored Estimate (Author's Own Estimate, Not a CCRL Rating)

- Solving for `R` where the expected score `sum of 1 / (1 + 10^((R_opp - R)/400))` equals `18.5` over the `40` games against the two supplied anchors (`K2 v.0.99 = 2713` where Aether scored `13.0/20`, and `Lux 5.0 = 2814` where Aether scored `5.5/20`; `Stockfish 19` with `UCI_LimitStrength` is excluded and never treated as an anchor) gives **`2737`** (`2736.84`).
- **Single-anchor split:** `K2 v.0.99` alone gives **`2821`** (`2820.54`), while `Lux 5.0` alone gives **`2646`** (`2645.60`) — a `175`-point spread between the two anchors.
- **Bootstrap 95% interval (`4,000` stratified resamples with replacement):** **`2644` to `2826`** (`2643.94`–`2826.23` under fixed seeds `0`, `1`, `12345`, `2026`; `2634`–`2826` under seed `42`).
- **Caveats:** This is a rough personal estimate, **not** a CCRL rating. Each anchor sample is only `20` games; the time control (`120+0.1`), hardware, `concurrency=4`, and unbooked startpos openings (`0` book plies) differ from CCRL 40/15 conditions; `K2 v.0.99` is 32-bit x86 while `Lux 5.0` is 64-bit x64; and supplied anchor uncertainties (`+/-11` and `+/-16`) are not propagated into the bootstrap bounds.

### Known issues / follow-ups

- **High-eval draws and losses to inspect (endgame conversion & tactical drops where Aether's peak search score exceeded `+2.8`):**
  - *Draws:* **Game 10** (`+3.79/14` at ply `148` vs `K2 v.0.99`, 50-move rule at ply `363`), **Game 13** (`+3.98/17` at ply `113` vs `Lux 5.0`, 3-fold repetition at ply `142`), **Game 17** (`+4.31/11` at ply `179` vs `Stockfish 19`, insufficient material at ply `379`).
  - *Losses:* **Game 1** (`+2.88/14` at ply `71` vs `Lux 5.0`, mated at ply `120`), **Game 5** (`+2.86/18` at ply `29` vs `Stockfish 19`, mated at ply `164`), **Game 32** (`+3.03/14` at ply `58` vs `Lux 5.0`, mated at ply `135`), **Game 56** (`+2.93/13` at ply `68` vs `Lux 5.0`, mated at ply `135`). *(Games 6 and 53 vs `Stockfish 19` also peaked at `+2.81/13` and `+2.88/15` before losing.)*
- **Opening variety & suite size:** The 60-game gauntlet ran with `0` book plies (`20` distinct ECO `[Opening]` names, `39` distinct first-8-ply lines; most repeated line `1. e4 c5 2. Nc3 Nc6 3. Nf3 e5 4. Bc4 Be7` appeared `6` times, and all `10` White games vs `Lux 5.0` opened `1. e4 d5`). The bundled [`openings.pgn`](openings.pgn) has only `20` lines — future gauntlets should use a much larger neutral opening suite.

### Reproducing the Gauntlet via `cutechess-cli`

The recorded run used the Cute Chess `1.5.1` GUI (`concurrency=4`, without an opening suite). For reproducible CLI gauntlets at `120+0.1`, use a larger external opening suite with `-openings ... -repeat` (verified valid in `cutechess-cli 1.5.1 --help`):

```bash
cutechess-cli \
  -tournament gauntlet -concurrency 2 -recover \
  -engine name=Aether_0.1.0 cmd=./target/release/aether.exe proto=uci option.Hash=64 \
  -engine name=K2_0.99 cmd=/path/to/k2_099.exe proto=uci option.Hash=64 \
  -engine name=Lux_5.0 cmd=/path/to/an.exe proto=uci option.Threads=1 option.Hash=64 \
  -engine name=Stockfish_19 cmd=/path/to/stockfish.exe proto=uci option.Threads=1 option.Hash=64 option.UCI_LimitStrength=true option.UCI_Elo=2650 \
  -each tc=120+0.1 \
  -games 2 -rounds 10 \
  -openings file=/path/to/larger_openings.pgn format=pgn order=random -repeat \
  -pgnout aether_gauntlet.pgn
```

---

## Testing & Benchmarks

```bash
# Check formatting and lint with Clippy
cargo fmt --check
cargo clippy --all-targets -- -D warnings

# Standard test suite (unit tests, move generation, Zobrist/draws, shallow perft, search, UCI)
cargo test

# Deep reference perft tests (11M - 193M nodes each; marked #[ignore] to keep debug `cargo test` fast)
cargo test --release --test perft -- --ignored

# 1,000-game short-TC self-play stability stress test (4 concurrent threads)
cargo test --release --test search stability_1000_short_tc_games -- --ignored --nocapture

# Paired internal A/B self-play match harness
cargo test --release --test ab_tuning -- --ignored --nocapture
```

### Verified Reference Results (Windows 11 Laptop, Intel Core i5-11400H, Single Thread)

All measurements below were run on the `cargo build --release` binary (portable x86-64, no `target-cpu=native`):

- **All 6 reference perft positions** (`Startpos` d6 = `119,060,324`, `Kiwipete` d5 = `193,690,690`, `Position 3` d6 = `11,030,083`, `Position 4` d5 = `15,833,292`, `Position 5` d5 = `89,941,194`, `Position 6` d5 = `164,075,551`) match exactly (all 6 passed in `2.53s`).
- **`aether perft 6` (3x runs):** `130,551,220` (`0.912s`), `117,155,031` (`1.016s`), `126,094,666` (`0.944s`) — median **`126,094,666 nps`**.
- **`aether bench` (default depth 6, 18 positions, 3x runs):** **`137,841`** deterministic total nodes (`88.74%` first-move cutoff, `21.93%` TT hit rate); runs: `2,447,426` (`0.056s`), `2,318,135` (`0.059s`), `1,863,091` (`0.074s`) — median **`2,318,135 nps`**.
- Full development history and ablation results are logged in [docs/TUNING_LOG.md](docs/TUNING_LOG.md).

---

## Algorithms Explained

1. **Bitboards (LERF)**: Each piece type and color is stored in a `u64` (`A1 = bit 0`, `H8 = bit 63`). Iterating set squares uses `trailing_zeros()` and Kernighan's `x &= x - 1` bit clear inside `Bitboard::pop_lsb`.
2. **Fancy Magic Bitboards**: On startup, `AttackTables::build()` uses a fixed-seed SplitMix64 PRNG and Carry-Rippler subset enumeration (`occ = (occ - mask) & mask`) to find compact collision-free magic multipliers for all 64 squares (`102,400` rook entries, `5,248` bishop entries) stored in `OnceLock` with zero `unsafe`.
3. **Make / Unmake**: `Board` mutates bitboards, a 64-square mailbox, and the incremental Zobrist key in place, pushing a compact `UndoInfo` snapshot (`captured_piece`, `castling`, `ep_square`, `halfmove_clock`, `zobrist_key`) onto an internal stack for O(1) reversal.
4. **Alpha-Beta & PVS**: Searches the first (PV) move with the full `(alpha, beta)` window and subsequent moves with a null window `(-alpha - 1, -alpha)`, re-searching at full width only on fail-high (`alpha < score < beta`).
5. **Transposition Table**: 4-entry buckets (`64` bytes per bucket) indexed by Lemire fast range reduction. Stores `Exact`, `Lower`, and `Upper` bounds with age/depth replacement and ply-adjusted mate scores so mate distances remain accurate across search depths.
6. **Killers & History Heuristic**: Tracks 2 quiet killer moves per ply that caused beta cutoffs, plus a side/from/to history table updated with a bounded gravity formula and halved at each root search.
7. **Quiescence Search**: Extends tactical captures and promotions past horizon depth `0` to prevent horizon blunders; when in check, standing pat is disabled and all legal evasions are searched.
8. **Tapered Evaluation**: Accumulates midgame and endgame scores separately alongside a 24-point material phase (`N=1, B=1, R=2, Q=4`), linearly interpolating `(mg * phase + eg * (24 - phase)) / 24` across material, PSTs, pawn structure, passed pawns, mobility, king safety, center control, and piece activity.

---

## Contributing

Contributions are welcome! Please read [CONTRIBUTING.md](CONTRIBUTING.md) for code guidelines, verification commands, and SPRT match testing requirements before opening a pull request.

---

## License

Licensed under the [MIT License](LICENSE).
