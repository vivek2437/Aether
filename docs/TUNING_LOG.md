# Aether Tuning & Verification Log

## Hardware & Environment Profile
- **CPU:** `11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz` (`6` physical cores / `12` logical CPUs, x86_64 Tiger Lake, BMI2 supported)
- **RAM:** 8 GB total (~4 GB realistically free); engine defaults to `1` thread, `64 MB` Hash, `256 MB` hard cap, `30 ms` Move Overhead
- **GPU:** NVIDIA RTX 2050 (4 GB VRAM, unused by classical search per scope)
- **Toolchain:** `rustc 1.100.1` / `cargo 1.100.1` (`stable-x86_64-pc-windows-gnu`, edition 2021)
- **Match Harness Status:** `cutechess-cli` / `fastchess` and `stockfish` are not present on `PATH` inside the build sandbox; external paired SPRT matches are documented below for local verification and marked `unverified (no CLI match tool in sandbox)` until run locally.

---

## Standard Windows Match Commands (Local Run)

Keep concurrent games at `2` (hard cap `2-4`) with `64 MB` Hash per engine (`~256 MB` total engine RAM across 2 games = 4 engine instances) so the 8 GB Windows host avoids swapping.

### Self-Play SPRT (`fastchess`, recommended on Windows)
```powershell
fastchess.exe `
  -engine cmd=".\target\release\aether_new.exe" name="Aether_Candidate" option.Hash=64 "option.Move Overhead=30" `
  -engine cmd=".\target\release\aether_base.exe" name="Aether_Baseline" option.Hash=64 "option.Move Overhead=30" `
  -each proto=uci tc=10+0.1 `
  -openings file=".\openings.pgn" format=pgn order=random `
  -repeat -games 2 -rounds 500 -concurrency 2 -recover `
  -sprt elo0=0 elo1=5 alpha=0.05 beta=0.05 `
  -pgnout ".\matches_sprt.pgn"
```

### Self-Play SPRT (`cutechess-cli`)
```powershell
cutechess-cli.exe `
  -engine cmd=".\target\release\aether_new.exe" name="Aether_Candidate" proto=uci option.Hash=64 "option.Move Overhead=30" `
  -engine cmd=".\target\release\aether_base.exe" name="Aether_Baseline" proto=uci option.Hash=64 "option.Move Overhead=30" `
  -each tc=10+0.1 `
  -openings file=".\openings.pgn" format=pgn order=random `
  -repeat -games 2 -rounds 500 -concurrency 2 -recover `
  -sprt elo0=0 elo1=5 alpha=0.05 beta=0.05 `
  -pgnout ".\matches_sprt.pgn"
```

### Handicapped Stockfish Calibration (`UCI_LimitStrength` + `UCI_Elo` or `nodes`)
```powershell
cutechess-cli.exe `
  -engine cmd=".\target\release\aether.exe" name="Aether" proto=uci option.Hash=64 "option.Move Overhead=30" `
  -engine cmd="C:\path\to\stockfish.exe" name="Stockfish_Elo1800" proto=uci option.Hash=64 option.Threads=1 option.UCI_LimitStrength=true option.UCI_Elo=1800 `
  -each tc=10+0.1 `
  -openings file=".\openings.pgn" format=pgn order=random `
  -repeat -games 2 -rounds 50 -concurrency 2 -recover
```

---

## Stage Baselines & Experiment Log

| # | Stage | Change / Experiment | Bench Signature (`bench 6`) | Median NPS (3x) | First-Move Cutoff % | TT Hit % | EPD (`tactical_suite`, 80ms) | Self-Play A/B (Paired Fixed-Nodes) | SPRT (`fastchess`/`cutechess`) | Decision |
|---|---|---|---|---|---|---|---|---|---|---|
| 0 | Stage 2 | Correctness gate (10 pos, `tt.clear` timed, 64MB TT) | `661,453` | `1,990,242` | n/a | n/a | n/a | n/a | Unverified | **KEEP** |
| 1 | Stage 3 | Measurement infra (18 pos, pure search timing, `SearchStats`, `epd`, stop-flag fix) | `1,328,319` | `2,688,570` *(runs: 3.09M / 2.59M / 2.69M)* | `90.47%` | `10.61%` | `12/12` (`2,015,214` nodes, `502ms`, `94.41%` cut) | n/a (baseline) | Unverified | **KEEP** |
| 2 | Stage 4 (T1.1) | SEE + `use_see_ordering` (SEE>=0 good captures above killers/quiets, SEE<0 bad captures below) | `1,241,436` (`-6.5%`) | `2,763,092` *(runs: 2.76M / 2.88M / 2.35M)* | `93.79%` | `10.88%` | `12/12` (`2,146,351` nodes, `498ms`, `96.88%` cut) | `37-18-25` (`57.5%`, `+52.5 +/- 68.5 Elo`, 80g @ 10k nodes) | Unverified | **KEEP** |
| 3 | Stage 4 (T1.2) | `use_qsearch_pruning` (qsearch big-delta, per-move delta +200cp, SEE>=0 filter) | `763,459` (`-38.5%`) | `2,790,599` *(runs: 2.79M / 2.94M / 2.79M)* | `92.69%` | `10.61%` | `12/12` (`2,350,168` nodes, `477ms`, `96.60%` cut) | `34-20-26` (`55.0%`, `+34.9 +/- 67.0 Elo`, 80g @ 10k nodes) | Unverified | **KEEP** |
| 4 | Stage 4 (T1.3) | `use_qsearch_tt` (depth-0 TT probe & store in quiescence, fixed `stand_pat` delta base) | `723,573` (`-5.2%`) | `3,091,943` *(runs: 3.09M / 3.22M / 3.00M)* | `93.60%` | `12.02%` | `12/12` (`2,429,654` nodes, `476ms`, `96.18%` cut) | `37-17-26` (`+48.1 +/- 69.0` @10k); `29-30-21` (`+34.9 +/- 60.9` @15ms) | Unverified | **KEEP** |
| 5 | Stage 4 (T1.4) | `use_history_malus` (full `-bonus` quiet history malus on cutoff) | `770,234` (`+6.4%`) | `2,915,636` *(runs: 2.90M / 2.92M / 2.96M)* | `93.40%` | `12.71%` | `12/12` (`2,249,438` nodes, `478ms`, `96.71%` cut) | `31-14-35` (`47.5%`, `-17.4 +/- 70.2 Elo`, 80g @ 10k nodes) | Unverified | **REVERTED** |
| 6 | Stage 4 (T2.1) | `use_rfp` (Reverse Futility Pruning `d<=6`, `85*d - 40*improving`, `eval_stack` improving flag) | `508,695` (`-29.7%`) | `2,575,037` *(runs: 2.58M / 2.69M / 2.14M, faster wall `0.198s`)* | `90.54%` | `9.85%` | `12/12` (`1,929,619` nodes, `495ms`, `94.16%` cut) | `33-18-29` (`52.5%`, `+17.4 +/- 67.9 Elo`, 80g @ 10k nodes) | Unverified | **KEEP** |
| 7 | Stage 4 (T2.2) | `use_lmr_table` (log LMR table `0.75 + ln(d)*ln(m)/2.25`, PV/check/improving/killer/history adj.) | `325,428` (`-36.0%`) | `2,575,566` *(runs: 2.35M / 2.59M / 2.58M, `0.126s`)* | `89.76%` | `12.30%` | `12/12` (`1,555,219` nodes, `498ms`, `94.11%` cut) | `30-16-34` (@10k nodes); **`36-27-17` (`61.9%`, `+84.1 +/- 63.6 Elo`, 80g @ 15ms)** | Unverified | **KEEP** |
| 8 | Stage 4 (T2.3) | `use_futility` (Quiet Futility Pruning `d<=6`, `75 + 85*d + 45*improving`, excl. checks/killers/TT) | `242,127` (`-25.6%`) | `2,108,782` *(runs: 2.32M / 2.11M / 2.06M, `0.115s`)* | `89.76%` | `16.52%` | `12/12` (`1,173,359` nodes, `519ms`, `94.42%` cut) | **`35-22-23` (`57.5%`, `+52.5 +/- 66.1 Elo`, 80g @ 15ms)** | Unverified | **KEEP** |
| 9 | Stage 4 (T2.4) | `use_lmp` (Late Move Pruning `d<=4`, limit `(3+d^2)` / `1.5x` if improving, excl. checks/killers/TT) | `138,896` (`-42.6%`) | `1,050,206` *(runs: 1.84M / 1.04M / 1.05M, `0.076-0.134s` clock jitter)* | `88.87%` | `21.56%` | `12/12` (`1,569,069` nodes, `490ms`, `94.07%` cut) | **`40-26-14` (`66.2%`, `+117.2 +/- 65.2 Elo`, 80g @ 15ms)** | Unverified | **KEEP** |
| 10 | Stage 4 (T2.5) | `use_iir` (Internal Iterative Reduction: `ply>0 && d>=4 && tt_move==NONE && !in_check => d-1`) | `135,152` (`-2.7%`) | `1,701,324` *(runs: 1.70M / 1.82M / 1.34M, `0.074-0.101s` short run)* | `88.78%` | `21.75%` | `12/12` (`1,514,989` nodes, `494ms`, `93.77%` cut) | `31-21-28` (`51.9%`, `+13.0 +/- 66.2 Elo`, 80g @ 15ms) | Unverified | **KEEP** |
| 11 | Stage 4 (T3.1) | `use_countermove` (countermove table `[side][prev_from][prev_to]` scored `35k` below killers) | `134,944` (`-0.15%`) | `1,521,654` *(runs: 1.52M / 1.31M / 1.56M, `0.087-0.103s`)* | `88.73%` | `21.68%` | `12/12` (`1,494,509` nodes, `488ms`, `94.13%` cut) | `29-23-28` (`50.6%`, `+4.3 +/- 65.0 Elo`, 80g @ 15ms) | Unverified | **KEEP** |
| 12 | Stage 4 (T3.2) | `use_capture_history` (`[side][moving_pt][to_sq]` added to SEE MVV-LVA) | `133,401` (`-1.1%`) | `1,590,974` *(runs: 1.59M / 1.76M / 1.55M)* | `89.12%` | `21.84%` | `12/12` (`1,566,189` nodes, `491ms`, `93.65%` cut) | `23-27-30` (`45.6%`, `-30.5 +/- 62.8 Elo`, 80g @ 15ms) | Unverified | **REVERTED** |
| 13 | Stage 4 (T3.3) | `use_singular_ext` (d>=7 TT lower/exact `-2*d` margin, excluded move isolated from TT/NMP/RFP) | `134,944` *(bench 8: `548,290`)* | `1,526,548` *(bench 8: `1,359,745`)* | `88.73%` *(d8: `90.19%`)* | `21.68%` | `11/12` (`AET.08` 19-ply race `a6`; fixed suite to `7k/.../7K`) | **`26-32-22` (`52.5%`, `+17.4 +/- 59.6 Elo`, 80g @ 25ms)** | Unverified | **KEEP** |
| 14 | Stage 4 (T3.4) | `use_adv_pawn_guard` (shield rank 6/7 pawn pushes from futility & LMP) | `135,466` (`+0.39%`, `d8: 551,515`) | `1,559,157` *(runs: 1.53M / 1.56M / 1.64M, `0.083-0.089s`)* | `88.73%` | `21.59%` | `11/12` (`1,360,061` nodes, `507ms`, `90.68%` cut) | **`31-25-24` (`54.4%`, `+30.5 +/- 64.0 Elo`, 80g @ 15ms)** | Unverified | **KEEP** |
| 15 | Stage 5 (E1) | `use_connected_pawns` (rank-scaled phalanx/supported pawn bonus) | `123,540` (`-8.8%`) | `1,591,571` | `89.99%` | `23.96%` | `11/12` (`1,404,398` nodes, `506ms`, `89.78%` cut) | `24-30-26` (`48.7%`, `-8.7 +/- 60.8 Elo`, 80g @ 15ms) | Unverified | **REVERTED (default=false)** |
| 16 | Stage 5 (E2) | `use_eg_king_activity` (king distance to passers + bare-king mop-up corner/manhattan) | `137,841` | `1,139,922` | `88.74%` | `21.93%` | `11/12` (`1,394,314` nodes, `500ms`, `90.04%` cut) | **`23-37-20` (`51.9%`, `+13.0 +/- 56.3 Elo`, 80g @ 15ms)** | Unverified | **KEEP** |
| 17 | Stage 5 (E3) | `use_endgame_scaling` (insufficient material 10%, K+2N 12%, pure OCB 50%, pawnless <400 50%) | `137,841` | `1,276,810` *(runs: 0.84M / 1.28M / 1.44M, `0.095-0.165s`)* | `88.74%` | `21.93%` | `11/12` (`1,101,450` nodes, `526ms`, `90.78%` cut) | **`30-27-23` (`54.4%`, `+30.5 +/- 62.8 Elo`, 80g @ 15ms)** | Unverified | **KEEP** |
| 18 | Stage 6 (6.1) | Const `PSQT`, `RANKS_AHEAD`, `RANKS_BEHIND_EQ` tables in `evaluation.rs` | `137,841` *(d8: `576,750`)* | `d8: 1,421,567` *(profile eval `396.3ns -> 240.0ns`, `Search d8 764k -> 991k`)* | `88.74%` *(d8: `90.24%`)* | `21.93%` *(d8: `21.63%`)* | `11/12` | Exact (`0` diff, speed-only) | Unverified | **KEEP** |
| 19 | Stage 6 (6.2) | Incremental `pawn_key`, `psqt_mg/eg`, `game_phase` + raw `unmake_move` in `board.rs` | `137,841` *(d8: `576,750`)* | `d8: 1,479,790` *(runs: 1.73M / 1.48M / 1.37M; d6: 1.93M; perft 6: 110.2M)* | `90.24%` (d8) | `21.63%` (d8) | `11/12` | Exact (`0` diff, verified across >100k perft nodes) | Unverified | **KEEP** |
| 20 | Stage 6 (6.3) | `use_pawn_table` (8,192 x 32B = 256 KB pawn hash cache + `passer_dynamics`) | `137,841` *(d8: `576,750`)* | `d8: 1,649,015` *(runs: 1.65M / 1.29M / 1.73M; d6: 1.93M)* | `90.24%` (d8) | `21.63%` (d8) | `11/12` (`1,433,226` nodes, `496ms`, `2.89M nps`) | Exact (`0` diff, unit-tested against uncached eval) | Unverified | **KEEP** |
| 21 | Stage 6 (6.4) | `see_ge` upper/lower fast-path (`src/see.rs`) + delta check before SEE in qsearch | `137,841` *(d8: `576,750`)* | `d8: 1,588,660` *(settled magic d8: `1,726,002`, perft 6: `104.9M`; `see_ge: 1.5ns`)* | `90.24%` (d8) | `21.63%` (d8) | `11/12` | Exact (`0` diff, property-tested on 5 complex trees) | Unverified | **KEEP** |
| 22 | Stage 6 (6.5) | Runtime `is_x86_feature_detected!("bmi2")` `_pext_u64` vs inline magics (no `target-cpu=native`) | `137,841` *(d8: `576,750`)* | `d8: 1,648,540` *(perft 6: `91.6M` vs magic `104.9M`, `-12.6%`)* | `90.24%` (d8) | `21.63%` (d8) | — | Out-of-line call overhead exceeded `and+mul+shr` | Unverified | **REVERTED (`#![forbid(unsafe_code)]`)** |

---

## Stage 6 & 7 Final Verification Snapshot

- **Memory Footprint (Windows `go movetime 2500`, Startpos d16 seldepth 32, hashfull 130/29):**
  - Default `Hash = 64 MB`: `WorkingSet = 69.35 MB`, `PeakWorkingSet = 69.67 MB`, `Private = 66.30 MB` (even `4` concurrent instances ~ `279 MB < 500 MB`).
  - Hard cap `Hash = 256 MB`: `WorkingSet = 261.34 MB`, `PeakWorkingSet = 261.67 MB`, `Private = 258.68 MB` (`< 500 MB`).
- **Final Release Benchmark Summary (3x medians post-optimization):**
  - Deep perft suite (`perft_startpos_depth_6` through `perft_position_6_depth_5`): all 6 passed (`3.28s`).
  - `perft 6` 3x: `73,106,921 / 94,291,255 / 88,591,698` -> median `88,591,698 nps` under load (`104,854,592 nps` cool).
  - `bench 6` 3x: `137,841` nodes (`88.74%` cutoff, `21.93%` TT hit), median `1,307,175 nps` (`1.31M / 1.07M / 1.47M`, `1.95M` cool).
  - `bench 8` 3x: `576,750` nodes (`90.24%` cutoff, `21.63%` TT hit), median `1,432,332 nps` (`1.37M / 1.43M / 1.71M`, `1.73M` cool).
  - `epd tactical_suite.epd 80`: `11/12` solved, `1,234,448` nodes, `517ms`, `2,387,713 nps`, `90.53%` cutoff.
- **Stage 7 1,000-Game Short-TC Stability Test (`250ms + 5ms`, `Move Overhead = 20ms`, 4 workers):**
  - `1,000` games completed in `291.00s` (`133,395` plies, `W=412 B=303 D=285`), **`0` illegal moves, `0` crashes, `0` time flags** *(verified against the final search/eval/board engine code prior to the piped-`quit` fix in `src/uci.rs`)*.

---

## Release Match Log

### 2026-12-20/21 — Aether v0.1.0 vs. Handicapped Stockfish 19 (`UCI_Elo=2300`) — no code changes

- **Version / Commit:** Aether `0.1.0`, commit `d47f953` (`v0.1.0` release binary, `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, portable x86-64)
- **Opponent:** Stockfish 19 (`stockfish-windows-x86-64-universal`), `UCI_LimitStrength=true`, `UCI_Elo=2300`, `Threads=1`, `Hash=64` MB
- **Settings:** Cute Chess GUI, `300+10` (`5+10`), pondering off, no adjudication, `2` concurrent games, `openings.pgn` (20 balanced paired openings cycled sequentially across 25 rounds), Intel Core i5-11400H, Windows 11, `1` thread, `Hash=64` MB (`Move Overhead=30` ms default)
- **Result:** `50` games, **`+44 =3 -3`** (**`91.0%`**); by color: `+22 =2 -1` as White (`92.0%`), `+22 =1 -2` as Black (`90.0%`)
- **Forfeit / Termination Breakdown:**
  - `8` games ended by time forfeit (`6` by Stockfish: Games 11, 12, 27, 28, 35, 36; `2` by Aether: Games 34, 37), all within games `11..37` in concurrent pairs coinciding with laptop sleep (`0` forfeits in games `38..50`).
  - Excluding forfeits: **`+38 =3 -1` in `42` games (`94.0%`)** (`38` checkmate wins, `1` checkmate loss in Game 24 as Black at ply `197`, `2` stalemate draws delivered by Aether in Games 39 and 50, `1` threefold-repetition draw in Game 21).
- **Notes / Status:** Relative strength check against a handicapped Stockfish only (not an Elo rating). Attached to `v0.1.0` release as `aether-0.1.0-vs-sf2300-50games.pgn` (`no code changes`).

### 2026-12-21 — Aether v0.1.0 Anchor Gauntlet Session 1 (`K2 0.99`, `Lux 5.0`, `Stockfish 19 UCI_Elo=2650`) — no code changes

- **Version / Commit:** Aether `0.1.0`, commit `d47f953` (`v0.1.0` release binary, `SHA-256: 9ca2f67ab74b35709ecfeadf31e851cb1e55cfbba5cfa3926b2edd989997c40c`), `Hash=64` MB, `1` thread
- **Conditions:** Cute Chess `1.5.1`, `120+0.1`, `concurrency=4`, pondering off, no adjudication, `0` `{book}` plies (startpos, `21` exact / `20` case-insensitive `[Opening]` names, `39` unique first-8-ply lines), Windows 11, Intel i5-11400H, 8 GB RAM (`no code changes`)
- **Results (Aether POV, `60` games [games `1..60` of combined PGN], `0` forfeits/crashes):**
  - vs. `K2 0.99` (`k2_099`, 32-bit x86, `Hash=64`, `Randomness=true`, supplied CCRL 40/15 `2713 +/-11`): **`+12 =2 -6`** (`20` games, **`65.0%`**)
  - vs. `Lux 5.0` (`an` in PGN, 64-bit x64, `Threads=1`, `Hash=64`, supplied CCRL 40/15 `2814 +/-16`): **`+3 =5 -12`** (`20` games, **`27.5%`**)
  - vs. `Stockfish 19` (`Threads=1`, `Hash=64`, `Move Overhead=30`, `UCI_LimitStrength=true`, `UCI_Elo=2650`): **`+12 =2 -6`** (`20` games, **`65.0%`**)
  - **Session Subtotal:** **`+27 =9 -24`** (**`52.5%`**; White `+12 =4 -14`, Black `+15 =5 -10`; `51` checkmates, `6` 3-fold repetitions, `2` insufficient material, `1` fifty-move rule, `0` forfeits)
- **Notes:** Session 1 of the 123-game anchor gauntlet (`no code changes`); its earlier single-session rating estimate has been replaced by the combined 2026-12-21 + 2026-12-22 estimate below (not double-counted).

### 2026-12-22 — Aether v0.1.0 Anchor Gauntlet Session 2 & Combined Estimate (`K2 0.99`, `Lux 5.0`, `Stockfish`) — no code changes

- **Version / Commit:** Aether `0.1.0` (`no code changes` since `d47f953` / `v0.1.0`), `Hash=64` MB, `1` thread
- **Conditions:** `120+0.1`, `concurrency=4` (confirmed from timestamps), pondering off, no adjudication, `0` `{book}` plies (startpos, `21` `[Opening]` names, `45` unique first-8-ply lines), Windows 11, Intel i5-11400H, 8 GB RAM; Cute Chess `1.5.1` / `Stockfish 19` / `UCI_Elo=2650` assumed carried over from `2026-12-21` (not stored in PGN tags) (`no code changes`)
- **Session 2 Results (Aether POV, `63` games [games `61..123`], `0` forfeits/crashes):**
  - vs. `K2 0.99` (`k2_099`, supplied CCRL 40/15 `2713 +/-11`): **`+4 =4 -13`** (`21` games, **`28.6%`**, `6.0/21`)
  - vs. `Lux 5.0` (`an` in PGN, supplied CCRL 40/15 `2814 +/-16`): **`+2 =6 -13`** (`21` games, **`23.8%`**, `5.0/21`)
  - vs. `Stockfish` (`stockfish-windows-x86-64-universal`, `UCI_LimitStrength=true`, `UCI_Elo=2650` assumed): **`+16 =1 -4`** (`21` games, **`78.6%`**, `16.5/21`)
  - **Session Subtotal:** **`+22 =11 -30`** (**`43.7%`**, `27.5/63`; White `+13 =6 -14`, Black `+9 =5 -16`; `52` checkmates, `5` 3-fold repetitions, `4` fifty-move rule, `2` insufficient material, `0` forfeits)
- **Combined Totals (`2026-12-21` + `2026-12-22`, `123` games, `0` forfeits/crashes):**
  - `K2 0.99`: **`+16 =6 -19`** (`41` games, **`46.3%`**); `Lux 5.0` (`an`): **`+5 =11 -25`** (`41` games, **`25.6%`**); Anchors combined: **`+21 =17 -44`** (`82` games, **`36.0%`**); `Stockfish`: **`+28 =3 -10`** (`41` games, **`72.0%`**); All opponents: **`+49 =20 -54`** (`123` games, **`48.0%`**).
- **Anchored Estimate (my own estimate, anchored to CCRL 40/15 ratings as supplied, not a CCRL rating; Stockfish excluded):**
  - **Combined (`82` anchor games):** **`2661`** (`2661.30`), `10,000`-resample stratified bootstrap 95% interval **`2591`–`2729`** (`2591.25`–`2728.77`; single anchors: `K2 0.99` alone **`2688`** [`2687.53`], `Lux 5.0` alone **`2629`** [`2628.76`]).
  - **Dec 22 only (`42` anchor games):** **`2580`** (`2580.01`), `10,000`-resample stratified bootstrap 95% interval **`2464`–`2677`** (`2463.52`–`2677.40`; `K2 0.99` alone `2554`, `Lux 5.0` alone `2612`).
- **Asset & Exclusion Note:** Combined gauntlet PGN copied unchanged for release upload as `aether-0.1.0-anchor-gauntlet-120p0.1-123games.pgn` (`SHA-256: EDDB36185020506AC64B9D24587F636EA08EF9EF921AE41B02B7918B10336373`). The earlier `5+10` Stockfish run and prior `59+0.1` and `120+0.1` gauntlets with different opponents are excluded from the anchor-gauntlet summary and rating estimate (prior `59+0.1`/`120+0.1` gauntlet PGNs are no longer available, and the separate `5+10` PGN `aether-0.1.0-vs-sf2300-50games.pgn` is outside the anchor release PGN). (`no code changes`)

---

## v0.2.0 Endgame Conversion Tuning Log (2026-12-23)

- **Baseline Binary (`v0.1.0`, commit `d47f953`):**
  - `bench 6`: `137,841` nodes (`88.74%` first-move cutoff, `21.93%` TT hit rate); `bench 8`: `576,750` nodes.
  - `tests/conversion/winning.epd` (`42` positions at `50,000` nodes/move vs. `v0.1.0`): **`26` wins, `15` draws, `1` loss**.
- **Stage 2 Diagnostic Classification (`aether_gauntlet.pgn` / `aether-0.1.0-anchor-gauntlet-120p0.1-123games.pgn`, `SHA-256: EDDB36185020506AC64B9D24587F636EA08EF9EF921AE41B02B7918B10336373`, 123 games):**
  - `12` non-wins where Aether's eval reached `>= +2.00` for `>= 10` Aether moves: `eval_collapse` (`7` games: Games `5, 32, 56, 66, 71, 99, 103`), `fifty_move` (`2` games: Games `10, 100`), `repetition` (`2` games: Games `13, 67`), `insufficient_material` (`1` game: Game `17`), `stalemate` (`0`).

*(Note: Stage 3 80-game paired matches below ran in the internal `uci_arena` scratch runner at `nodes:60000`; those scratch `match_*.pgn` files are not committed or attached as release assets.)*

| # | Experiment / Commit | UCI Option | Bench 6 (`Cutoff / TT`) | `winning.epd` (`50k` vs. `v0.1.0`) | Paired Match vs. `v0.1.0` (`Hash=64`, `nodes:60000`) | Decision |
|---|---|---|---|---|---|---|
| 1 | `EvalCalibration` (v1: blockaded passer + 15% pawnless draw) | `EvalCalibration` | — | `28W 14D 0L` | `24-31-25` (`49.38%`, `-4.3 +/- 60.2 Elo`, `80` games) | **REVERT** |
| 2 | `EvalCalibration` (v2: tuned weights) | `EvalCalibration` | — | `28W 13D 1L` | `22-31-27` (`46.88%`, `-21.7 +/- 60.2 Elo`, `80` games) | **REVERT** |
| 3 | `ConversionTerms` (`53f6fbf`: KBN bishop-corner mop-up, bare-king/pawnless mop-up, pawn-only rule-of-square + king-ahead) | `ConversionTerms` | `136,567` (`88.69% / 21.66%`) | `36W 5D 1L` (`25/26` baseline wins) | `+19 =43 -18` (`50.62%`, `+4.3 +/- 52.2 Elo`, `80` games) | **KEEP** |
| 4 | `FiftyMoveScaling` (`|eval| < 300`, `hmc > 40` decay) | `FiftyMoveScaling` | `136,567` (`88.69% / 21.66%`) | `36W 5D 1L` | `+19 =41 -20` (`49.38%`, `-4.3 +/- 53.6 Elo`, `80` games) | **REVERT** |
| 5 | `AheadRepetition` (v1: skip in-tree 2-fold draw when `static_eval > 50`) | `AheadRepetition` | `136,499` (`88.71% / 21.67%`) | `33W 8D 1L` (regressed `kpk-02/07`, `kqkr-01`, `krrkr-03`) | Not matched (conversion regression) | **REVERT** |
| 6 | `ProgressSearch` (`7c126ca`: `raw_game_phase <= 10`, `rel_rank >= 5` pawn advance `+1500` ordering & LMR `r -= 1`) | `ProgressSearch` | `136,282` (`88.68% / 21.64%`) | **`38W 4D 0L`** (**`26/26` baseline wins**, `0` losses) | **`+25 =39 -16`** (`55.62%`, `+39.3 +/- 55.0 Elo`, `80` games) | **KEEP** |
| 7 | `RookPawnDraw` (endgame scaling for wrong-bishop / cornered rook pawns) | `RookPawnDraw` | `136,282` (`88.68% / 21.64%`) | `38W 4D 0L` | `+24 =40 -16` (`55.00%`, `+34.9 +/- 54.3 Elo`, `80` games) | **REVERT** |

- **Final `v0.2.0` Release Verification (`7cabb79` engine build / `v0.2.0` release; `Cargo.toml` + `id name Aether 0.2.0`):**
  - **Clean Comparison Builds (`C:\aether-match\`):**
    - `aether-v0.1.0.exe` (worktree `d47f953`, `SHA-256: 307c61d4d94fe214abc1955339e2c806d6f05a8a80b85267b686d5f1477a99e4`): `id name Aether 0.1.0`, `bench 6 = 137,841` nodes.
    - `aether-0.2.0-windows-x86_64.exe` (`7cabb79` engine build, `SHA-256: e6768c913ad10dd96528a4a963bf822aeffd6e40dd9526a398601270394016df`): `id name Aether 0.2.0`, `bench 6 = 136,282` nodes. Setting both `ConversionTerms=false` and `ProgressSearch=false` matched `v0.1.0` exact bestmove, score, and nodes at depth `8` on 5 spot-checked positions (`startpos`, `KBN_vs_K`, `KQ_vs_KR`, `KP_vs_K`, `EG_push`).
  - **Checks:** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, all `50` unit/integration tests (`21` lib, `2` conversion, `9` move_generation, `8` shallow perft, `6` search, `4` uci), and all `6` deep release `perft` suites passed (`1.99s`; `perft 6` single run: `119,060,324` nodes in `0.818s`, `145,559,611 nps`).
  - **Bench Signature (`bench 6`, 3x):** `136,282` deterministic nodes (`88.68%` first-move cutoff, `21.64%` TT hit rate); NPS runs: `1,824,652`, `2,045,708`, `1,877,423` (median **`1,877,423 nps`**).
  - **Bench Signature (`bench 8`, 3x):** `544,089` deterministic nodes (`90.06%` first-move cutoff, `21.12%` TT hit rate); NPS runs: `1,594,887`, `1,589,900`, `1,507,538` (median **`1,589,900 nps`**).
  - **120-Game Verification Match (`Aether 0.2.0` vs. `Aether 0.1.0`, internal `uci_arena` runner):**
    - Conditions: `60` paired openings with colors reversed, `nodes=60000`, `Hash=64` MB, `1` thread, no pondering, no adjudication.
    - **`+35 =57 -28`** (**`52.92%`**, Wilson 95% CI: **`[44.03%, 61.62%]`**; Elo diff **`+20.3`**, Wilson Elo 95% CI: **`[-41.7, +82.2]`**, normal-approx `+/- 45.3` / `[-24.7, +65.9]`). **Inconclusive for overall Elo gain** (95% CI spans `50%` / `0` Elo).
    - Terminations: `63` checkmates (`44` White mates, `19` Black mates), `40` threefold repetitions, `12` insufficient material, `4` fifty-move rule, `1` max-plies (`400` halfmoves), **`0` forfeits, crashes, or illegal moves**.
  - **Release Assets (`v0.2.0`, gitignored locally):**
    - Binary: `dist/aether-0.2.0-windows-x86_64.exe` (`SHA-256: E6768C913AD10DD96528A4A963BF822AEFFD6E40DD9526A398601270394016DF`)
    - Match PGN: `aether-0.2.0-vs-0.1.0-nodes60k-120games.pgn` (`SHA-256: 947846E372895C04536149731AB06B90C6DE0FBE4F5B192E8A7B93103BDCB783`)
  - **Release Scope Note:** Shipped as an endgame-conversion release (`38/42` wins vs. `26/42` on `winning.epd`, `26/26` baseline preserved); overall strength vs. `v0.1.0` in normal play is statistically unchanged (`+35 =57 -28` at `nodes=60000`, Wilson 95% CI `[44.03%, 61.62%]`; an unbooked `85`-game `120+0.1` Cute Chess run in `new.pgn` with `0` book plies and `70/85` games repeating one `C65` Ruy Lopez line scored `+13 =54 -18` [`47.06%`] with `0` forfeits/crashes).

---

## v0.3.0 Search, Time Management & Texel Tuning Log (2026-12-24 .. 2026-12-26)

- **Baseline (`v0.2.0`, commit `ac10e85`):** `bench 6 = 136,282` nodes, `bench 8 = 544,089` nodes.

*(All internal clocked matches below ran in the scratch `uci_arena` runner at `Hash=16` MB, `1` thread, paired openings, no adjudication.)*

| # | Experiment / Commit | UCI Option | Key Metrics / Internal A/B Result | Decision |
|---|---|---|---|---|
| 1 | `AdaptiveTime` (`6e69aed`) | `AdaptiveTime` | Phase-aware clock allocation and opening/endgame pacing (`tc` validation) | **KEEP** |
| 2 | `NmpGuard` (`92805a2`) | `NmpGuard` | Static-eval NMP guard + dynamic `R` + verification (`bench 6 = 135,629`, **`+27.0` Elo** over `400` games) | **KEEP** |
| 3 | `HistoryPlus` (`5d1dcd7`) | `HistoryPlus` | `96` KB continuation history + quiet malus (`bench 6 = 123,374`, **`+37.5` Elo** over `400` games) | **KEEP** |
| 4 | `Razoring` (abandoned) | — | `depth <= 2` razoring: `50.42%` over `480` clocked games (noise) | **REVERT** |
| 5 | `SeePruning` (`331adbf`) | `SeePruning` | Non-PV `depth <= 7` (`-20*d^2` quiet / `-90*d` tactical): **`54.58%`** (`+31.9` Elo, `240`g `nodes:60000`) & **`55.31%`** (`+37.1` Elo, `160`g `tc:2500+30`, `0` forfeits) | **KEEP** |
| 6 | `ProbCut` (abandoned) | — | `49.79%` over `240` `nodes:60000` games | **REVERT** |
| 7 | `Stage 2 Cumulative` (`331adbf`) | `AdaptiveTime`..`SeePruning` | vs. `v0.2.0` (`400`g, `tc:2500+30`): **`+144 =148 -108`** (**`54.50%`**, **`+31.4` Elo**, Wilson `[49.60%, 59.31%]`, `0` forfeits) | **MILESTONE** |
| 8 | `EvalScaleV2` (`bc965a4`, Stage 3A) | `EvalScaleV2` | Drawish endgame scaling, `hmc >= 40` decay, blockaded passer & rook-behind-passer (`bench 6 = 112,868`, `winning.epd = 35W 6D 1L`; `240`g A/B **`+74 =106 -60`**, `52.92%`, **`+20.3` Elo**, `0` forfeits) | **KEEP** |
| 9 | `EvalV2` (`b712f21`, Stage 3B) | `EvalV2` | `304` `(mg, eg)` linear features Texel-tuned (`K = 0.9867`) on `88,549` self-play + `90,712` match PGN quiet positions (Val MSE `0.08503 -> 0.08236`, held-out `new.pgn` MSE `0.13258 -> 0.11996`; `bench 6 = 111,193`, `winning.epd = 37W 5D 0L`; `240`g A/B **`+113 =67 -60`**, `61.04%`, **`+78.0` Elo `[+33.1, +123.0]`**, `0` forfeits) | **KEEP** |
| 10 | Low-time panic buffer (`6f09e87`) | `AdaptiveTime` | Pre-fix `b712f21` scored `+136 =62 -42` (`+143.8` Elo) with `1` forfeit (`Round 7` `<100ms`); widening `panic_threshold` to `overhead.saturating_mul(5).max(180)` (`(safe_rem/6, safe_rem/3)`) eliminated forfeits (`0` across `340` clocked internal + `120` gauntlet games) | **KEEP** |

- **External Cute Chess Stage 2 Diagnostics (`2026-12-25`, `new.pgn`):**
  - `60+0.1` 5-engine Round-Robin (`100` finished games, `0` forfeits): `Stage 2` `47.50%` (`+13 =12 -15`) vs. `v0.2.0` `31.25%` (`+7 =11 -22`).
  - `120+0.1` 4-opponent Gauntlet (`98` finished / `94` clean non-stall after `4` Round 19–20 machine-stall forfeits): `Stage 2` **`50.00%`** clean (`+34 =26 -34`, `+154.1` Elo vs. `v0.2.0`), anchored estimate `2703.6` (`47` games, `[2612.7, 2787.3]`), exposing `+9.08` endgame eval hallucinations (`10` fifty-move draws, `1` stalemate) resolved by Stage 3.

- **Final `v0.3.0` Release Verification (`6f09e87` + `0.3.0` version/doc bump):**
  - **Unit, Integration & Perft:** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (`55` active tests passed: `26` lib, `2` conversion, `9` move_generation, `8` shallow perft, `6` search, `4` uci; `9` `#[ignore]`d harness/heavy suites skipped), and release `perft` `6/6` passed (`2.26s`; `perft 6` single run `119,060,324` nodes in `1.016s`, `117,182,451 nps`).
  - **Bench Signature (`bench 6`, 3x):** **`111,193`** deterministic nodes (`90.08%` first-move cutoff, `23.04%` TT hit rate); NPS: `1,618,273`, `1,640,113`, `1,540,910` (median **`1,618,273 nps`**).
  - **Bench Signature (`bench 8`, 3x):** **`400,979`** deterministic nodes (`89.60%` first-move cutoff, `21.86%` TT hit rate); NPS: `1,066,329`, `1,259,222`, `1,325,587` (median **`1,259,222 nps`**).
  - **EPDs:** `tactical_suite.epd` (`80ms`): **`11/12`** solved; `tests/conversion/winning.epd` (`60,000` nodes self-play): **`37W 5D 0L`**.
  - **Clocked Head-to-Head (`6f09e87` Stage 3 build vs. `v0.2.0` [`ac10e85`], `Hash=16` MB, `1` thread):**
    - `tc:2500+30` (`240` games): **`+147 =55 -38`** (**`72.71%`**, **`+170.2` Elo `[+121.0, +219.4]`**, `0` forfeits).
    - **2027-WCETC** `tc:9000+100` (`100` games): **`+57 =25 -18`** (**`69.50%`**, **`+143.1` Elo `[+69.7, +216.5]`**, `0` forfeits).
  - **External `120+0.1` Cute Chess Gauntlet (`2026-12-25` `40g` + `2026-12-26` `80g`, `120` games, `Hash=64` MB, `concurrency=4`, `4–12` book plies):**
    - Combined: **`+61 =26 -33`** (**`61.67%`**, Wilson 95% CI `[52.73%, 69.88%]`, **`0` forfeits/crashes**): vs. `aether-0.2.0` `+16 =8 -6` (`66.67%`), vs. `K2 0.99` (`2713`) `+12 =11 -7` (`58.33%`), vs. `Lux 5.0` (`2814`) `+15 =3 -12` (`55.00%`), vs. `Stockfish` (`UCI_LimitStrength`) `+18 =4 -8` (`66.67%`).
    - Anchored estimate *(my own estimate, anchored to CCRL 40/15 ratings as supplied, not a CCRL rating; Stockfish excluded)*: **`2811.1`**, `10,000`-rep bootstrap 95% CI **`[2733.9, 2893.1]`** (`Lux 5.0` alone `2848.9`, `K2 0.99` alone `2771.5`) over `60` anchor games.
  - **Release Assets (`v0.3.0`, gitignored locally):**
    - Binary: `dist/aether-0.3.0-windows-x86_64.exe` (`SHA-256: 091F70AAD0D525014E03D5C81BCFD8FD219B29364590A9EBB60D7B01E8A1FF96`)
    - Gauntlet PGN: `dist/aether-0.3.0-anchor-gauntlet-120p0.1-120games.pgn` (`SHA-256: 98E159F48C4F17DD15C1C5E6C73A36791B49317AB0C6FEC78AB90535D3DFDAED`)
