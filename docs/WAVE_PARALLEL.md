# Parallel Waves, Deterministic Lattice Folds, and Work-Stealing Nurseries

**Applies to:** `snc 0.3.1` (Wave Slice-1 + Wave Slice-2 + Lock-Free Work-Stealing Nursery)

SNlang provides deterministic, data-race-free structured parallelism through two complementary primitives:

1. **`wave (tid in lo..hi) { ... }`** — parallel multi-tile execution over frozen-snapshot **seam cells** (`lcell`), folding concurrent contributions at the wave join barrier $J(W)$ using algebraic lattice laws.
2. **`nursery { spawn { ... } }`** — structured task groups backed by a lock-free Chase–Lev work-stealing thread pool with $O(1)$ per-child Elastic Lane carving and reclamation at join.

---

## 1. Parallel Multi-Tile Syntax (`wave (tid in lo..hi)`)

A parallel wave executes `hi - lo` independent tiles across the work-stealing thread pool, binding an immutable tile index `tid: int` in $[lo, hi)$ for each tile:

```sn
ptr wmax  = lcell_new(0)  // kind 0: MAX lattice
ptr wgset = lcell_new(1)  // kind 1: GSET (grow-only set) lattice
ptr wlww  = lcell_new(2)  // kind 2: LWW (last-writer-wins) lattice

fn main() -> int {
    lcell_inflate(wmax, 50, 0)
    int per_tile = 100

    wave (tid in 0..16) {
        // Frozen-kappa snapshot: observes pre-wave state identically across all tiles
        int snap = read_W(wmax)
        int i = 0
        while (i < per_tile) {
            int v = tid * per_tile + i
            contrib(wmax, snap + v, 0)
            contrib(wgset, 1000 + v, 0)
            contrib(wlww, 200 + v, v % 17)
            i = i + 1
        }
    }

    // After J(W), read_J reads the deterministically folded value
    int best = read_J(wmax)
    int count = lcell_len(wgset)
    return 0
}
```

### Static Rules & Safety Guarantees

- **Range bounds:** `lo` and `hi` must typecheck to `int`. If `hi <= lo`, zero tiles run and the wave joins cleanly as a no-op.
- **Immutable `tid`:** The tile induction variable `tid` is bound as immutable `int` inside the wave body.
- **Captured outer locals (`E0812`):** Outer local variables referenced inside `wave (tid in lo..hi) { ... }` are captured **read-only** into a stack-allocated `%ctx` struct passed to the outlined tile function `@__sn_wave_tile_<fn>_<seq>(ptr %wave, ptr %ctx, i64 %raw_tid)`. Mutating any outer local inside a parallel tile is rejected at compile time with **`E0812`**.
- **Seam cell discipline (`E-R1`):**
  - Only module-scope `ptr` seam cells initialized with `lcell_new(...)` may be read with `read_W` or written with `contrib`.
  - `read_W(cell)` reads the **frozen pre-wave snapshot** ($\kappa$) captured before any tile begins. No tile can observe another tile's in-flight `contrib`—preventing order-dependent races by construction.
  - `contrib(cell, val, tag)` stages a contribution into thread-safe wave staging buffers.
  - `read_J(cell)` is statically gated on a preceding wave join $J(W)$ (outside a joined wave context, use `lcell_value(cell)`).

---

## 2. Algebraic Lattice Fold Laws

At the join barrier $J(W)$ (`sn_wave_join`), all staged contributions from all tiles are folded into the live seam cells. Because every supported lattice join $\sqcup$ is **associative, commutative, and idempotent (ACI)**, the final state after $J(W)$ is bit-identical regardless of thread scheduling, tile execution order, or worker count:

| Kind ID | Lattice | Join Operation $\sqcup$ | Notes |
| :---: | :--- | :--- | :--- |
| `0` | **MAX** | $\max(a, b)$ | Monotonic maximum over `int64_t` |
| `1` | **GSET** | $A \cup B$ | Grow-only integer set; frozen-$\kappa$ fast path avoids redundant hashing |
| `2` | **LWW** | Highest `(tag, val)` tie-broken deterministically | Last-writer-wins register keyed by `tag` |

---

## 3. Deterministic `(sender, seq)` K-Way Ordered Stream Merge

For workloads where parallel tiles emit ordered streams of records rather than scalar lattice joins, `compiler/runtime.c` provides a deterministic k-way merge stream API (declared in `compiler/src/llvm.rs` and verified under ASan + TSan in `tests/systems/test_wave.c`):

- `sn_wave_stream_new(int64_t num_senders) -> ptr` — allocates a per-sender partitioned stream buffer.
- `sn_wave_emit(ptr stream, int64_t sender, int64_t seq, int64_t val)` — appends `(sender, seq, val)` lock-free into sender `sender`'s partition.
- `sn_wave_stream_drain(ptr stream, int64_t *out_vals, int64_t cap) -> int64_t` — merges all sender partitions in canonical `(seq, sender)` ascending order into `out_vals`, producing an identical output sequence regardless of thread interleaving.
- `sn_wave_stream_free(ptr stream)` — releases stream buffers.
- `sn_wave_tile_range(int64_t tid, int64_t n_tiles, int64_t total, int64_t *out_lo, int64_t *out_hi)` — computes balanced contiguous `[lo, hi)` partitions for tile `tid`.

---

## 4. Lock-Free Work-Stealing Nursery & Elastic Lane Carving

Both `nursery { spawn { ... } }` and `sn_wave_run_tiles` execute on the runtime's persistent work-stealing thread pool (`compiler/runtime.c`):

- **Chase–Lev work-stealing deques** per worker thread + an unbounded mutex-protected injection queue for external submissions.
- **Cooperative `sn_nursery_wait`:** While waiting for child tasks to finish, the parent thread actively helps execute queued tasks instead of blocking idle, eliminating nested-nursery thread starvation and deadlocks.
- **TSan-clean final-task barrier:** All child memory writes synchronize-with the nursery join via atomic release/acquire semantics (`0` ThreadSanitizer warnings on `test_nursery_carve.c` and `test_wave.c`).
- **O(1) child lane carving:** Each nursery task receives a loaned Elastic Lane ($\nu$ lane) that is reclaimed in $O(1)$ at nursery join with zero GC pressure and runtime backstop enforcement against use-after-leave.

---

## 5. Verification & Benchmarks

Verified on Linux x86_64 (2 vCPU, `clang 19.1.7`, `rustc 1.97.1`):

- **Tests:** `tests/concurrency/test_wave_parallel_tiles.sn`, `tests/systems/test_wave.c` (ASan + TSan: 0 warnings), `tests/systems/test_nursery_carve.c` (ASan + TSan: 0 warnings).
- **Benchmarks (`snc -O 2` vs `clang -O2` vs `rustc -O`):**
  - **Parallel `wave (tid in 0..8)` × 500 rounds (4,000 tiles, 1k ops/tile):** SNlang **3 ms** vs C `pthread` **75 ms** (**25× faster**) vs Rust `std::thread::scope` **63 ms** (**21× faster**).
  - **Nursery + `spawn` (10,000 tasks):** SNlang **3–9 ms** vs C `pthread_create` **199.8 ms** (**22–66× faster**) vs Rust `std::thread::spawn` **277.2 ms** (**31–92× faster**).
  - **Frozen-$\kappa$ `wave_gset`:** **15 ns/op** (down from 72 ns/op), `wave_readw` **1 ns/op**, `wave_max` **2 ns/op**.
