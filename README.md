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
- **Tapered Evaluation (`evaluation.rs` & `eval_v2.rs`)**
  - `Evaluator` trait boundary (`ClassicalEvaluator`) cleanly separating search from static evaluation
  - 24-phase midgame/endgame interpolation with a 256 KB `PawnTable` cache
  - Texel-tuned `EvalV2` (`304` linear `(mg, eg)` features: material, symmetric PSTs, pawn structure, passed/blockaded pawns, rook-behind-passer, piece threats, bishop pair/bad bishop, outposts, pawn/king safety, and piece mobility curves)
  - Drawish endgame scaling (`EvalScaleV2`: `K+R+P vs K+R`, single-flank rook endings, OCB + Rook, `K+minor+P vs K+minor`, minor + `<=2P` vs Rook, `hmc >= 40` decay), conversion mop-up (`ConversionTerms`), and verified color-flipped mirror symmetry
- **Search**
  - Iterative deepening with Principal Variation Search (PVS), aspiration windows, mate-distance pruning, in-tree repetition/50-move draws, and triangular PV tracking
  - 4-entry cache-line-bucketed Transposition Table (`Lemire` indexing) with depth/age replacement, ply-adjusted mate scores, `Hash` (`1..256` MB, default `64` MB), and `Clear Hash`
  - Quiescence search with stand-pat, delta pruning, `SEE >= 0` capture filtering, depth-0 TT probing, and full check evasions
  - Static Exchange Evaluation (`SEE`) with sliding-piece x-ray battery discovery and O(1) trivial-capture fast paths
  - Staged move ordering: TT move, `SEE >= 0` MVV-LVA captures, promotions, 2 killers per ply, countermoves, 96 KB continuation history + quiet malus (`HistoryPlus`), and `SEE < 0` captures
  - Static-eval-guarded Null-Move Pruning with dynamic `R` and verification (`NmpGuard`), Reverse Futility Pruning (`improving` aware), Quiet Futility Pruning, Late Move Pruning, main-search non-PV SEE pruning (`depth <= 7`, `SeePruning`), logarithmic LMR (`OnceLock` table), check extensions, Internal Iterative Reductions, advancing passed-pawn guards (`ProgressSearch`), and Singular Extensions (with isolated excluded-move TT probing)
  - Phase-aware `AdaptiveTime` management (`movetime`, `wtime/btime/winc/binc/movestogo`, `depth`, `nodes`, `infinite`, `Move Overhead`) with widened low-time panic buffer (`180 ms` threshold) and ~2048-node atomic `stop` polling
- **UCI Protocol & CLI**
  - Asynchronous search thread so `isready` and `stop` respond without waiting for search completion
  - `uci`, `isready`, `ucinewgame`, `position`, `go`, `stop`, `quit`, `setoption name Hash|Clear Hash|Move Overhead|...`, and debug `d`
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
+---------+----------+  +---------+----------+    +----+----+----+-----+
          |
+---------v----------+
|     eval_v2.rs     |
| (Texel 304 feats & |
|  trace accumulator)|
+--------------------+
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
  id name Aether 0.3.0
  id author Aether Contributors
  option name Hash type spin default 64 min 1 max 256
  option name Clear Hash type button
  option name Move Overhead type spin default 30 min 0 max 1000
  option name ConversionTerms type check default true
  option name ProgressSearch type check default true
  option name AdaptiveTime type check default true
  option name NmpGuard type check default true
  option name HistoryPlus type check default true
  option name SeePruning type check default true
  option name EvalScaleV2 type check default true
  option name EvalV2 type check default true
  uciok
  ```
  - `Hash`: transposition table size in MB (`1..256`, default `64`).
  - `Clear Hash`: immediately wipes all transposition table entries and resets table generation age.
  - `Move Overhead`: safety margin in milliseconds (`0..1000`, default `30`) reserved from remaining clock time on each search to cover IPC/thread scheduling latency.
  - `ConversionTerms`: enables endgame conversion evaluation terms (`K+B+N` bishop-color corner mop-up, bare-king/pawnless mop-up, and pawn-only rule-of-the-square + king-ahead bonuses; default `true`).
  - `ProgressSearch`: enables endgame-gated (`raw_game_phase <= 10`) ordering bonus (`+1,500`) and LMR reduction (`-1`) for 6th/7th-rank quiet pawn advances (default `true`).
  - `AdaptiveTime`: enables game-phase time pacing and tightened low-time panic buffering (`default true`).
  - `NmpGuard`: enables static-eval-guarded null-move pruning with dynamic `R` and verification search (`default true`).
  - `HistoryPlus`: enables 96 KB continuation history and quiet move malus (`default true`).
  - `SeePruning`: enables main-search SEE pruning for non-PV nodes at `depth <= 7` (`default true`).
  - `EvalScaleV2`: enables drawish endgame scaling (`K+R+P vs K+R`, single-flank `KR`, minor vs Rook, halfmove-clock decay), blockaded passer penalties, and rook-behind-passer terms (`default true`).
  - `EvalV2`: enables Texel-tuned `EvalV2` weights, threats, mobility, and king-safety terms (`default true`; set `EvalV2=false` / `EvalScaleV2=false` plus search toggles `false` for `v0.2.0` ablation).
- `isready` — responds `readyok` immediately (even during `go infinite`)
- `ucinewgame` — clears transposition table, killers, countermoves, pawn cache, and history heuristics
- `setoption name Hash value <MB>` — resizes the transposition table (`1..256` MB)
- `setoption name Clear Hash` — clears the transposition table immediately
- `setoption name Move Overhead value <ms>` — sets the time-control safety buffer (`0..1000` ms)
- `setoption name ConversionTerms value <true|false>` — toggles endgame conversion evaluation terms
- `setoption name ProgressSearch value <true|false>` — toggles endgame advanced pawn push ordering and LMR adjustment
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

### v0.3.0 Gauntlet & Head-to-Head Verification (`vs. v0.2.0`, `K2 0.99`, `Lux 5.0`, `Stockfish`)

- **Internal Clocked Verification (`v0.3.0` pre-bump build `6f09e87` vs. `v0.2.0` [`ac10e85`], internal `uci_arena` runner, `Hash=16` MB, `1` thread, paired openings, no adjudication):**
  - **`tc:2500+30` (`120` paired openings = `240` games):** **`+147 =55 -38`** (**`72.71%`**, Wilson 95% CI `[66.75%, 77.95%]`; Elo diff **`+170.2`**, 95% CI `[+121.0, +219.4]`; White `+80 =26 -14`, Black `+67 =29 -24`; `185` checkmates, `38` repetitions, `10` fifty-move draws, `7` insufficient material, **`0` forfeits**).
  - **2027-WCETC Simulation (`tc:9000+100`, `50` paired openings = `100` games):** **`+57 =25 -18`** (**`69.50%`**, Wilson 95% CI `[59.89%, 77.66%]`; Elo diff **`+143.1`**, 95% CI `[+69.7, +216.5]`; White `+28 =12 -10`, Black `+29 =13 -8`; `75` checkmates, `15` repetitions, `5` fifty-move draws, `3` insufficient material, `1` stalemate, `1` max-plies cap, **`0` forfeits**).
- **External `120+0.1` Cute Chess Gauntlet (`120` games across `2026-12-25` [`40` games] and `2026-12-26` [`80` games], `aether-0.3.0-stage3-windows-x86_64` [`6f09e87`, identical search/eval to `v0.3.0`]):**
  - **Conditions:** `120+0.1`, `1` thread per engine, `Hash=64` MB (`Move Overhead=30` ms), `concurrency=4`, pondering off, no adjudication, `4–12` `{book}` plies (`29` distinct `[Opening]` names, `75` distinct 8-ply lines), Windows 11, Intel Core i5-11400H, 8 GB RAM, **`0` forfeits or crashes**.

| Opponent | Rating reference | Games | W | D | L | Score | Elo Diff |
|---|---|---:|---:|---:|---:|---:|---:|
| **`aether-0.2.0`** | Previous Aether release (`ac10e85`) | 30 | 16 | 8 | 6 | **66.7%** | **+120.4** |
| **`K2 0.99` (`k2_099`)** | CCRL 40/15: `2713` (as supplied) | 30 | 12 | 11 | 7 | **58.3%** | **+58.5** |
| **`Lux 5.0` (`an`)** | CCRL 40/15: `2814` (as supplied) | 30 | 15 | 3 | 12 | **55.0%** | **+34.9** |
| **`Stockfish`** | not a rating (`UCI_LimitStrength`) | 30 | 18 | 4 | 8 | **66.7%** | **+120.4** |
| **Combined (`v0.3.0 Stage 3`)** | — | **120** | **61** | **26** | **33** | **61.7%** | — |

  - **Match Breakdown (`120` games):** `61.67%` (Wilson 95% CI `[52.73%, 69.88%]`); White `+34 =10 -16` (`65.0%`), Black `+27 =16 -17` (`58.3%`); `94` checkmates (`51` White, `43` Black), `11` threefold repetitions, `8` fifty-move draws, `6` insufficient material, `1` stalemate, **`0` forfeits or crashes**; median Aether depth `15` (`0.61s`/move).
  - **Anchored Estimate (`v0.3.0`):** *My own estimate, anchored to CCRL 40/15 ratings as supplied (`K2 0.99 = 2713 +/-11`, `Lux 5.0 = 2814 +/-16`), not a CCRL rating (`Stockfish` excluded):* **`2811`** (`2811.1`), `10,000`-rep stratified bootstrap 95% interval **`2734` to `2893`** (`2733.9`–`2893.1`; `Lux 5.0` alone **`2849`**, `K2 0.99` alone **`2771`**) over `60` anchor games (`30` per anchor).
  - **Caveats:** `30` games per anchor (`40` + `80` across two sessions), `120+0.1` blitz TC and laptop `concurrency=4` differ from CCRL 40/15 conditions, `K2 0.99` is 32-bit while `Lux 5.0` is 64-bit, and supplied anchor error bars are not propagated — rough estimate only, **not** a CCRL rating.
  - **Release PGN asset (`v0.3.0`):** `aether-0.3.0-anchor-gauntlet-120p0.1-120games.pgn` (`SHA-256: 98E159F48C4F17DD15C1C5E6C73A36791B49317AB0C6FEC78AB90535D3DFDAED`).

### v0.1.0 Anchor Gauntlet (`123` games, `120+0.1`)

- **Build & Hardware:** `Aether 0.1.0` (`target/release/aether.exe`, commit `d47f953` / `v0.1.0` release binary, `SHA-256: 9ca2f67ab74b35709ecfeadf31e851cb1e55cfbba5cfa3926b2edd989997c40c`; no source code changes between `d47f953` and the two gauntlet sessions), `1` thread, `Hash=64` MB (`Move Overhead=30` ms default), Windows 11, Intel Core i5-11400H, 8 GB RAM.
- **Runner & Settings:** **Cute Chess `1.5.1`** (`1.5.1` recorded for `2026-12-21`; PGN tags do not record GUI version), time control `120+0.1` (`2` minutes + `0.1`s increment), `123` games across two sessions (`60` on `2026-12-21` [`20` per opponent] and `63` on `2026-12-22` [`21` per opponent: `11` White, `10` Black]), `Hash=64` MB per engine, `1` thread per engine, pondering off, no adjudication, `concurrency=4` (confirmed from `[GameStartTime]`/`[GameEndTime]` overlaps in both sessions), `0` `{book}` plies (no opening suite loaded).
- **Opponents:** `K2 0.99` (`k2_099.exe`, 32-bit x86, `Hash=64`, `Randomness=true`), `Lux 5.0` (`an.exe` / `an` in PGN, 64-bit x64, `Threads=1`, `Hash=64`), and `Stockfish` (`stockfish-windows-x86-64-universal.exe` — `Stockfish 19`, `Threads=1`, `Hash=64`, `Move Overhead=30`, `UCI_LimitStrength=true`, `UCI_Elo=2650` on `2026-12-21`, and `UCI_Elo=2650` [unconfirmed in PGN] on `2026-12-22`).

| Session | Opponent | Rating reference | Games | W | D | L | Score |
|---|---|---|---:|---:|---:|---:|---:|
| `2026-12-21` | `K2 0.99` (`k2_099`) | CCRL 40/15: `2713` (as supplied) | 20 | 12 | 2 | 6 | 65.0% |
| `2026-12-21` | `Lux 5.0` (`an`) | CCRL 40/15: `2814` (as supplied) | 20 | 3 | 5 | 12 | 27.5% |
| `2026-12-21` | `Stockfish 19` | not a rating (`UCI_LimitStrength`, `UCI_Elo 2650`) | 20 | 12 | 2 | 6 | 65.0% |
| `2026-12-21` | **Session Subtotal** | — | **60** | **27** | **9** | **24** | **52.5%** |
| `2026-12-22` | `K2 0.99` (`k2_099`) | CCRL 40/15: `2713` (as supplied) | 21 | 4 | 4 | 13 | 28.6% |
| `2026-12-22` | `Lux 5.0` (`an`) | CCRL 40/15: `2814` (as supplied) | 21 | 2 | 6 | 13 | 23.8% |
| `2026-12-22` | `Stockfish 19` | not a rating (`UCI_LimitStrength`, `UCI_Elo 2650` assumed) | 21 | 16 | 1 | 4 | 78.6% |
| `2026-12-22` | **Session Subtotal** | — | **63** | **22** | **11** | **30** | **43.7%** |
| **Combined** | `K2 0.99` (`k2_099`) | CCRL 40/15: `2713` (as supplied) | **41** | **16** | **6** | **19** | **46.3%** |
| **Combined** | `Lux 5.0` (`an`) | CCRL 40/15: `2814` (as supplied) | **41** | **5** | **11** | **25** | **25.6%** |
| **Combined (Anchors)** | **`K2 0.99` + `Lux 5.0` only** | **Anchored subset (`82` games)** | **82** | **21** | **17** | **44** | **36.0%** |
| **Combined** | `Stockfish 19` | not a rating (`UCI_LimitStrength`, `UCI_Elo 2650` assumed on Dec 22) | **41** | **28** | **3** | **10** | **72.0%** |
| **Combined (All)** | **All opponents** | — | **123** | **49** | **20** | **54** | **48.0%** |

- **Match breakdown (`123` games):** `+25 =10 -28` as White (`47.6%`, `63` games), `+24 =10 -26` as Black (`48.3%`, `60` games); `103` checkmates (`52` Black mates, `51` White mates), `11` threefold-repetition draws, `5` fifty-move-rule draws, `4` insufficient-material draws, `0` stalemates, **`0` forfeits or crashes** in either session (`2026-12-21`: `51` mates, `6` repetition, `2` insufficient material, `1` fifty-move; `2026-12-22`: `52` mates, `5` repetition, `4` fifty-move, `2` insufficient material). Across `9,981` Aether searched moves, search depth was `min = 1`, `median = 15`, `max = 127`.
- **Release PGN asset:** Attached to `v0.1.0` as `aether-0.1.0-anchor-gauntlet-120p0.1-123games.pgn` (`SHA-256: EDDB36185020506AC64B9D24587F636EA08EF9EF921AE41B02B7918B10336373`).
- **Excluded runs:** Earlier non-anchor runs — including the earlier `5+10` (`300+10`) Stockfish run (`UCI_Elo=2300`) and earlier `59+0.1` and `120+0.1` gauntlets with different opponents whose PGNs are no longer available — are excluded from the table above and the rating estimate.

### Anchored Estimate (My Own Estimate, Anchored to CCRL 40/15 Ratings as Supplied, Not a CCRL Rating)

- **Method & Anchors:** Fitted `R` so that `sum of 1 / (1 + 10^((R_opp - R)/400))` equals Aether's points (win = `1`, draw = `0.5`) over the **`82`** combined anchor games (`K2 0.99 = 2713 +/-11` CCRL 40/15 as supplied, where Aether scored `19.0/41`; `Lux 5.0 64-bit = 2814 +/-16` CCRL 40/15 as supplied, where Aether scored `10.5/41`). `Stockfish` with `UCI_LimitStrength` is excluded and never treated as an anchor. Confidence intervals are 2.5%–97.5% percentiles from stratified bootstrap resampling with replacement within each opponent (`10,000` replicates, fixed seeds).
- **Combined (`82` anchor games):** **`2661`** (`2661.30`), bootstrap 95% interval **`2591` to `2729`** (`2591.25`–`2728.77` under fixed seeds `0`, `42`, `2026`; across `3,000`–`5,000` replicates bounds vary around `2586–2591` to `2724–2729`).
- **Combined single-anchor split:** `K2 0.99` alone (`41` games) gives **`2688`** (`2687.53`); `Lux 5.0` alone (`41` games) gives **`2629`** (`2628.76`).
- **Dec 22 session alone (`42` anchor games: `21` vs K2, `21` vs Lux):** **`2580`** (`2580.01`), bootstrap 95% interval **`2464` to `2677`** (`2463.52`–`2677.40` across `10,000` replicates; `K2 0.99` alone `2554` [`2553.82`], `Lux 5.0` alone `2612` [`2611.94`]).
- **Replaces earlier single-session estimate:** This combined `82`-game estimate explicitly replaces the earlier `40`-game (`2026-12-21`) estimate, which has been removed so only the corrected combined and `2026-12-22` figures remain.
- **Caveats:** Only `20` to `21` games per anchor per session (`41` per anchor combined); my time control (`120+0.1`), hardware (Intel Core i5-11400H laptop, 8 GB RAM), `concurrency=4`, and unbooked initial-position games (`0` book plies) differ from CCRL 40/15 conditions; `K2 0.99` is 32-bit x86 while `Lux 5.0` is 64-bit x64; and supplied anchor rating error bars (`+/-11` and `+/-16`) are not propagated into the bootstrap bounds — making this a rough estimate only, **not** a CCRL rating.

### Known issues / follow-ups

- **High-eval draws and losses verified from the 123-game PGN (endgame conversion & tactical drops where Aether's own search score was clearly ahead):**
  - *Draws (`>= +3.79` peak eval):* **Game 10** (`+3.79/14` at ply `148` vs `K2 0.99`, 50-move draw at ply `363`), **Game 13** (`+3.98/17` at ply `113` vs `Lux 5.0`, 3-fold repetition at ply `142`), **Game 17** (`+4.31/11` at ply `179` vs `Stockfish`, insufficient material at ply `379`), **Game 67** (`+6.67/8` at ply `181` vs `Stockfish`, 3-fold repetition at ply `210`), **Game 100** (`+3.95/16` at ply `115` vs `K2 0.99`, 50-move draw at ply `262`). *(Additional draws peaked at `+2.16`–`+2.41` in Games `8`, `37`, `64`, and `117`.)*
  - *Losses (`>= +2.80` peak eval before being mated):* **Game 1** (`+2.88/14` at ply `71` vs `Lux 5.0`, mated at ply `120`), **Game 5** (`+2.86/18` at ply `29` vs `Stockfish`, mated at ply `164`), **Game 6** (`+2.81/13` at ply `54` vs `Stockfish`, mated at ply `205`), **Game 32** (`+3.03/14` at ply `58` vs `Lux 5.0`, mated at ply `135`), **Game 53** (`+2.88/15` at ply `35` vs `Stockfish`, mated at ply `146`), **Game 56** (`+2.93/13` at ply `68` vs `Lux 5.0`, mated at ply `135`), **Game 66** (`+2.80/15` at ply `55` vs `K2 0.99`, mated at ply `120`), **Game 71** (`+3.32/16` at ply `37` vs `Lux 5.0`, mated at ply `176`), **Game 82** (`+2.80/15` at ply `91` vs `K2 0.99`, mated at ply `152`), **Game 99** (`+5.19/14` at ply `81` vs `Lux 5.0`, mated at ply `162`), **Game 103** (`+2.82/14` at ply `59` vs `Stockfish`, mated at ply `184`), **Game 107** (`+2.92/13` at ply `39` vs `Lux 5.0`, mated at ply `154`).
  - *Opening variety & small opening file:* All `123` games ran from the starting position (`0` book plies), producing **`28` distinct exact `[Opening]` names** (`27` case-insensitively: `"Queen's gambit declined"` x2 and `"Queen's Gambit declined"` x1) and **`69` distinct first-8-ply lines**; the most repeated first-8-ply lines (`9` times each) were `1. e4 d5 2. exd5 Nf6 3. Bb5+ Bd7 4. Bc4 c6` and `1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Bxc6 dxc6`. The repository's bundled [`openings.pgn`](openings.pgn) contains only `20` opening lines, so a much larger neutral opening suite is recommended for future runs.

### v0.2.0 Conversion Verification (vs. v0.1.0)

`v0.2.0` targets endgame conversion without distorting middlegame search (`ConversionTerms` and endgame-gated `ProgressSearch`, each behind a UCI `check` option defaulting to `true`).

- **Conversion EPD Suite ([`tests/conversion/winning.epd`](tests/conversion/winning.epd), `42` positions, `50,000` nodes/move vs. `v0.1.0`, internal `uci_arena` runner):**
  - `Aether 0.2.0`: **`38` wins, `4` draws, `0` losses** (`90.5%` win rate), up from **`26` wins, `15` draws, `1` loss** (`v0.1.0` baseline).
  - **Baseline regression check:** **`26/26`** (`0` regressions on all `26` positions `v0.1.0` already won).
  - Category breakdown (`v0.1.0 -> v0.2.0`): `KQ vs K` (`5/5 -> 5/5`), `KR vs K` (`6/6 -> 6/6`), `KRR vs KR` (`5/5 -> 5/5`), `KQ vs KR` (`3/6 -> 6/6`), `KP vs K` (`4/7 -> 6/7`), `KBN vs K` (`0/6 -> 6/6`), `Diagnostic` (`3/7 -> 5/7`).
- **120-Game Paired Verification Match (`Aether 0.2.0` vs. `Aether 0.1.0`, internal `uci_arena` runner):**
  - Conditions: `60` openings with colors reversed (`120` games), `nodes=60000`, `Hash=64` MB, `1` thread, no pondering, no adjudication.
  - Result (`Aether 0.2.0` POV): **`+35 =57 -28`** (**`52.92%`**, Wilson 95% CI: **`[44.03%, 61.62%]`**; Elo diff **`+20.3`**, Wilson Elo 95% CI: **`[-41.7, +82.2]`**, normal-approx `+/- 45.3` / `[-24.7, +65.9]`). **Inconclusive for overall Elo gain** (95% CI spans `50%` / `0` Elo).
  - Terminations: `63` checkmates (`44` White mates, `19` Black mates), `57` draws (`40` threefold repetition, `12` insufficient material, `4` fifty-move rule, `1` max-plies), `0` stalemates, **`0` forfeits, crashes, or illegal moves**.
- **Release PGN asset (`v0.2.0`):** `aether-0.2.0-vs-0.1.0-nodes60k-120games.pgn` (`SHA-256: 947846E372895C04536149731AB06B90C6DE0FBE4F5B192E8A7B93103BDCB783`).
- **Release Scope:** `v0.2.0` delivers a measured endgame-conversion improvement (`38/42` vs. `26/42` on `winning.epd`, `0` baseline regressions), while general-play strength vs. `v0.1.0` remains within statistical noise (`+35 =57 -28` at `nodes=60000`; an unbooked `85`-game `120+0.1` Cute Chess run in `new.pgn` with `0` book plies and `70/85` games repeating one `C65` Ruy Lopez line scored `+13 =54 -18` [`47.06%`] with `0` forfeits/crashes).

### Reproducing the Gauntlet via `cutechess-cli`

Example `cutechess-cli` command for `120+0.1` (`1` thread, `Hash=64`, `-games 2 -repeat -recover`, using a larger external opening suite; `cutechess-cli` is not present on `PATH` in this workspace, so flags below reflect standard `cutechess-cli 1.5.1` UCI options verified earlier):

```bash
cutechess-cli \
  -tournament gauntlet -concurrency 2 -recover \
  -engine name=Aether_0.1.0 cmd=./target/release/aether.exe proto=uci option.Hash=64 \
  -engine name=K2_0.99 cmd=/path/to/k2_099.exe proto=uci option.Hash=64 \
  -engine name=Lux_5.0 cmd=/path/to/an.exe proto=uci option.Threads=1 option.Hash=64 \
  -engine name=Stockfish_19 cmd=/path/to/stockfish.exe proto=uci option.Threads=1 option.Hash=64 option.UCI_LimitStrength=true option.UCI_Elo=2650 \
  -each tc=120+0.1 \
  -games 2 -rounds 20 \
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

# Conversion EPD validity check (tests/conversion/winning.epd & diagnostic.epd)
cargo test --test conversion

# 1,000-game short-TC self-play stability stress test (4 concurrent threads)
cargo test --release --test search stability_1000_short_tc_games -- --ignored --nocapture

# Paired internal A/B self-play match harness
cargo test --release --test ab_tuning -- --ignored --nocapture
```

### Verified Reference Results (Windows 11 Laptop, Intel Core i5-11400H, Single Thread)

All measurements below were run on the `cargo build --release` binary (portable x86-64, no `target-cpu=native`):

- **All 6 reference perft positions** (`Startpos` d6 = `119,060,324`, `Kiwipete` d5 = `193,690,690`, `Position 3` d6 = `11,030,083`, `Position 4` d5 = `15,833,292`, `Position 5` d5 = `89,941,194`, `Position 6` d5 = `164,075,551`) match exactly (all 6 passed in `2.26s` on `v0.3.0`).
- **`aether perft 6` (`v0.3.0`):** `119,060,324` nodes in `1.016s` (`117,182,451 nps`).
- **`aether bench` (`v0.3.0`, default depth 6, 18 positions, 3x runs):** **`111,193`** deterministic total nodes (`90.08%` first-move cutoff, `23.04%` TT hit rate); runs: `1,618,273` (`0.069s`), `1,640,113` (`0.068s`), `1,540,910` (`0.072s`) — median **`1,618,273 nps`**. (`bench 8` 3x: **`400,979`** nodes, `89.60%` cutoff, `21.86%` TT hit rate; runs: `1,066,329` [`0.376s`], `1,259,222` [`0.318s`], `1,325,587` [`0.302s`] — median **`1,259,222 nps`**.)
  - *Lineage:* `v0.1.0` (`137,841` nodes @ d6) → `v0.2.0` (`136,282` nodes @ d6 / `544,089` @ d8) → **`v0.3.0`** (`111,193` nodes @ d6 / `400,979` @ d8), driven by `NmpGuard`, `HistoryPlus`, `SeePruning`, `EvalScaleV2`, and `EvalV2`.
- **Tactical EPD ([`tests/fixtures/tactical_suite.epd`](tests/fixtures/tactical_suite.epd), 80ms/pos):** **`11/12`** solved (`91.45%` first-move cutoff, `58.83%` TT hit rate).
- **Conversion EPD ([`tests/conversion/winning.epd`](tests/conversion/winning.epd), 60,000 nodes self-play):** **`37W 5D 0L`** (`0` losses across `42` positions).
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
