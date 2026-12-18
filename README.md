# Aether Chess Engine

**Aether** is a complete, UCI-compatible chess engine written from scratch in pure Rust (standard library only, `#![forbid(unsafe_code)]`, zero external crate dependencies).

---

## Features

- **Board & Move Generation**
  - 64-bit little-endian rank-file bitboards (`A1 = 0 .. H8 = 63`) paired with a 64-square mailbox
  - Fancy magic bitboards initialized deterministically at startup using a fixed-seed SplitMix64 PRNG in `OnceLock`
  - Fully legal move generation (castling rules, pins, double check, promotions, en passant including horizontal/diagonal discovered checks)
  - Validated 6-field FEN parsing and serialization without panicking on malformed input
  - Compact 16-bit `Move` encoding and stack-allocated `MoveList`
- **Hashing & Draw Rules**
  - Compile-time deterministic Zobrist hashing updated incrementally in `make_move` / `unmake_move` and `make_null_move`
  - Threefold repetition within the reversible move window, fifty-move rule, and insufficient material (`K vs K`, `K+minor vs K`, same-colored bishops)
- **Tapered Evaluation**
  - 24-phase midgame/endgame interpolation
  - Piece-square tables, pawn structure (doubled, isolated, backward), rank-scaled passed pawns, bishop pair, safe piece mobility, king safety (pawn shield, open files, multi-attacker danger), center control, rooks on open/semi-open files & 7th rank, knight outposts
  - Verified color-flipped mirror symmetry
- **Search**
  - Iterative deepening with Principal Variation Search (PVS) and triangular PV tracking
  - 4-entry cache-line-bucketed Transposition Table with depth/age replacement, ply-adjusted mate scores, and configurable `Hash` size (1–4096 MB)
  - Quiescence search (captures, promotions, full check evasions)
  - Move ordering: TT move, MVV-LVA captures, promotions, 2 killers per ply, and aging history heuristic
  - Null-move pruning, Late Move Reductions (LMR), aspiration windows, and check extensions
  - Responsive time control (`movetime`, `wtime/btime/winc/binc/movestogo`, `depth`, `nodes`, `infinite`) with ~2048-node atomic `stop` polling
- **UCI Protocol & CLI**
  - Asynchronous search thread so `isready` and `stop` respond without waiting for search completion
  - `uci`, `isready`, `ucinewgame`, `position`, `go`, `stop`, `quit`, `setoption name Hash value <MB>`, and debug `d`
  - Built-in CLI `perft`, `divide`, and deterministic `bench`

---

## Architecture

```
                         +--------------------+
                         |      main.rs       |
                         | (uci/bench/perft)  |
                         +---------+----------+
                                   |
                         +---------v----------+
                         |       uci.rs       |
                         | (stdin/stdout loop |
                         |  + worker thread)  |
                         +---------+----------+
                                   |
          +------------------------+------------------------+
          |                                                 |
+---------v----------+                            +---------v----------+
|     search.rs      |--------------------------->|  transposition.rs  |
| (PVS, QS, LMR/NMP, |                            | (4-slot bucket TT, |
|  killers, history) |                            |  depth/age, mates) |
+---------+----------+                            +--------------------+
          |
          +-----------------------+-------------------------+
          |                       |                         |
+---------v----------+  +---------v----------+    +---------v----------+
|   evaluation.rs    |  |     movegen.rs     |    |      board.rs      |
| (tapered MG/EG,    |  | (legal, pseudo,    |--->| (bitboards, FEN,   |
|  pawns, king, mob) |  |  tactical, perft)  |    |  make/unmake, draw)|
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
          | (u64 ops, magics)  |                       | (const Zobrist keys|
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

# Deterministic 10-position benchmark (default depth 6)
./target/release/aether bench
./target/release/aether bench 6

# Perft & perft divide
./target/release/aether perft 6
./target/release/aether perft 5 "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1"
./target/release/aether divide 3
```

---

## UCI Usage & GUI Setup

### Supported UCI Commands

- `uci` — prints `id name`, `id author`, `Hash` spin option (`1..4096` MB, default `16`), and `uciok`
- `isready` — responds `readyok` immediately (even during `go infinite`)
- `ucinewgame` — clears transposition table, killers, and history heuristics
- `setoption name Hash value <MB>` — resizes the transposition table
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

### Visual Guide: Bot Testing & Elo Calibration in Cute Chess GUI

Use **Cute Chess** alongside Stockfish's calibrated `UCI_Elo` limiter and the bundled [`openings.pgn`](openings.pgn) suite to measure Aether's Elo visually without scripts.

```mermaid
flowchart TD
    A["1. Build Release Binary (cargo build --release)"] --> B["2. Tools > Settings > Engines > +"]
    B --> C["Add Aether (Command: target/release/aether.exe, uci, Hash: 64)"]
    B --> D["Add Stockfish (Protocol: uci, Threads: 1, Hash: 64)"]
    D --> E["Stockfish Advanced: UCI_LimitStrength = on, UCI_Elo = 1600"]
    C --> F["3. Tournament > New (Round-robin, 20+ games, openings.pgn, Repeat)"]
    E --> F
    F --> G["Time Control: Tournament Mode, Moves = 0, Time = 10 Seconds, Inc = 0.10s"]
    G --> H["4. View > Tournament Results (Read Score % and Elo difference)"]
    H --> I{"Score between 35% and 65%?"}
    I -- "Yes" --> J["Estimated Elo = Stockfish UCI_Elo + Elo difference"]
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
   *(Click the **wrench icon -> Advanced** to set `Hash = 64`. For Stockfish, also set `Threads = 1`, check `UCI_LimitStrength`, and set `UCI_Elo = 1600`.)*

2. **Configure Time Control (`Tournament -> New -> Time Control`):**
   ```text
   Mode:       (o) Tournament       [NOT Infinite!]
   Moves:      0
   Time:       10.00   [Seconds]    [Change Minutes -> Seconds!]
   Increment:  0.10 sec
   ```

3. **Configure Games & Opening Variety (`Tournament -> New`):**
   - **Tournament type**: `Round-robin`, **Games per encounter**: `20` (or `40`)
   - **Opening suite**: `openings.pgn` (20 balanced ECO openings), **Repeat openings**: enabled so each engine plays White and Black

4. **Read Your Live Results (`View -> Tournament Results`):**
   - Cute Chess computes `Score % = (Wins + 0.5 * Draws) / Games` and **Elo difference** automatically:
     | Score vs. `SF_1600` | Approx. Elo Difference | Estimated Aether Elo |
     |---:|---:|---:|
     | `24%` | `-200` | `~1400` |
     | `36%` | `-100` | `~1500` |
     | `50%` | `0` | `~1600` |
     | `64%` | `+100` | `~1700` |
     | `76%` | `+200` | `~1800` |
   - To end a live human/bot game tab early in Cute Chess, close the game tab (`x` or `File -> Close`).

### Tournament Testing with `cutechess-cli` / `fastchess`

Example self-play or sparring match using `cutechess-cli`:

```bash
cutechess-cli \
  -engine name=Aether_1 cmd=./target/release/aether proto=uci option.Hash=64 \
  -engine name=Opponent cmd=/path/to/opponent proto=uci option.Hash=64 \
  -each tc=10+0.1 \
  -games 100 -repeat -recover \
  -openings file=openings.pgn format=pgn order=random \
  -pgnout results.pgn
```

Example using `fastchess`:

```bash
fastchess \
  -engine cmd=./target/release/aether name=Aether_1 option.Hash=64 \
  -engine cmd=/path/to/opponent name=Opponent option.Hash=64 \
  -each tc=10+0.1 \
  -rounds 50 -games 2 -repeat -recover \
  -openings file=openings.pgn format=pgn order=random
```

---

## Testing & Benchmarks

```bash
# Lint with Clippy
cargo clippy --all-targets -- -D warnings

# Standard test suite (unit tests, move generation, Zobrist/draws, shallow perft, search, UCI)
cargo test

# Deep reference perft tests (11M - 193M nodes each; marked #[ignore] to keep debug `cargo test` fast)
cargo test --release --test perft -- --ignored
```

### Verified Reference Results (Release Build)

- **Startpos `perft 6`**: `119,060,324` nodes in `0.972s` (`122,496,875 nps`)
- **All 6 reference perft positions** (`Startpos` d6 = `119,060,324`, `Kiwipete` d5 = `193,690,690`, `Position 3` d6 = `11,030,083`, `Position 4` d5 = `15,833,292`, `Position 5` d5 = `89,941,194`, `Position 6` d5 = `164,075,551`) match exactly.
- **`aether bench 6`**: `661,453` deterministic total nodes in `0.270s` (`2,453,537 nps`).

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

## Roadmap

Planned high-impact strength and feature upgrades:

- [ ] Static Exchange Evaluation (SEE) for quiescence pruning and capture ordering
- [ ] Reverse Futility Pruning, Futility Pruning, Late Move Pruning, and logarithmic LMR
- [ ] Automated Texel tuning for tapered evaluation weights
- [ ] Smart time management (PV stability & fail-low time extensions)
- [ ] Lazy SMP multi-threaded search (`Threads` UCI option)
- [ ] Polyglot (`.bin`) opening book and Syzygy endgame tablebase support
- [ ] NNUE evaluation network

---

## Contributing

Contributions are welcome! Please read [CONTRIBUTING.md](CONTRIBUTING.md) for code guidelines, verification commands, and SPRT match testing requirements before opening a pull request.

---

## License

Licensed under the [MIT License](LICENSE).
