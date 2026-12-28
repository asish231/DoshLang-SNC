# Space-Filling Curve (SFC) Layouts: Morton & Hilbert

**Applies to:** `snc 0.3.1` (SFC Slice-1 + SFC Slice-2)

SNlang provides two Elastic-Lane-backed, zero-GC space-filling-curve collections designed for cache-local 2D tensor traversal and sub-linear 2D spatial range queries:

| Layout | Curve | Primary Use Case | Storage |
| :--- | :--- | :--- | :--- |
| **`morton`** | Z-order (bit-interleaved) | Dense 2D grids & cache-oblivious tensor iteration | Single contiguous lane reservation (`data[interleave(i, j)]`) |
| **`hilbert`** | 2D Hilbert curve (order $k \in [1, 31]$) | Sparse 2D maps & spatial box-range queries | Sorted parallel SoA columns (`keys`, `xs`, `ys`, `vals`) on the lane |

---

## 1. Hardware Feature Dispatch (`BMI2` vs Software)

Morton bit-interleaving (`sn_morton_index`, `sn_morton_x`, `sn_morton_y`) dispatches once per process:

- **x86-64 with BMI2:** Uses hardware `PDEP`/`PEXT` instructions (`sfc_path() == 1`).
- **Software fallback (AArch64 / non-BMI2 x86-64):** Uses branchless shift-or bit-spreading (`sfc_path() == 0`).
- **Testing knob:** Set `SN_SFC_FORCE_PATH=sw` to force the software path on BMI2 CPUs, or `SN_SFC_FORCE_PATH=bmi2` (which aborts cleanly with `[E-SFC-PATH]` on CPUs without BMI2).

---

## 2. Morton Grids (Square & Slice-2 Non-Square Padded)

### Square Power-of-Two Grids (Slice-1)

Exact bijection onto the code space with zero padding (`d1 == d2 == 2^a`):

- `morton_new(d1, d2)` — zero-initialized `d1 × d2` Morton grid (refuses non-square or non-power-of-two dims with `[E-SFC]`).
- `morton_from_lex(src_list, d1, d2)` — blocked $8 \times 8$ dyadic-tile reshuffle from row-major `list<int>`.
- `morton_get(m, i, j)` / `morton_set(m, i, j, v)` — bounds-checked `(i, j)` access (`[E-SFC]` on OOB).
- `morton_len(m)` — total code-space capacity (`d1 * d2` for square grids).
- `morton_scan_get(m, k)` — stride-1 sequential walk in curve order $k \in [0, \text{len})$.
- `morton_to_bytes(m)` / `morton_from_bytes(blob, d1, d2)` — zero-fixup, position-independent binary serialization.

### Non-Square / Padded Morton Grids (Slice-2)

For arbitrary rectangular dimensions $(d_1, d_2)$ where $d_1, d_2 > 0$:

- `morton_new_padded(d1, d2)` — computes $\text{pad\_side} = \text{next\_pow2}(\max(d_1, d_2))$ and reserves $\text{pad\_side}^2$ curve-order cells on the Elastic Lane while enforcing exact logical bounds $0 \le i < d_1,\ 0 \le j < d_2$ on `morton_get` / `morton_set`.
- `morton_from_lex_padded(src_list, d1, d2)` — validates `src_list.len == d1 * d2` and reshuffles into the padded curve space using $8 \times 8$ dyadic tiles.
- `morton_from_bytes_padded(blob, d1, d2)` — deserializes a `morton_to_bytes` blob after verifying `(d1, d2, pad_side^2)` against the header.
- `morton_logical_len(m)` — returns the exact logical cell count $d_1 \cdot d_2$ (distinct from `morton_len(m) == pad_side^2`).

```sn
let mp = morton_new_padded(5, 11)
// morton_len(mp) == 256 (16x16 code space), morton_logical_len(mp) == 55
morton_set(mp, 4, 10, 410)
let blob = morton_to_bytes(mp)
let mp2 = morton_from_bytes_padded(blob, 5, 11)
```

---

## 3. Hilbert Maps, Out-of-Order Rebuild-Epoch, and Lawder–King $\Theta(k)$ `BIGMIN`

### Core Operations & Strict Sorted-Lane Inserts (Slice-1)

- `hilbert_new(k)` — creates a 2D Hilbert map over $[0, 2^k) \times [0, 2^k)$ ($k \in [1, 31]$).
- `hilbert_code(x, y, k)`, `hilbert_dx(c, k)`, `hilbert_dy(c, k)` — Butz/Skilling $\Theta(k)$ encode/decode.
- `hilbert_insert(h, x, y, v)` — strict ascending-key append. Refuses out-of-order keys with `[E-SFC-ORDER]` and duplicates with `[E-SFC-DUP]`.
- `hilbert_get(h, x, y)` / `hilbert_has(h, x, y)` — $O(\log n)$ binary search directly over the sorted `keys` column (no auxiliary hash table; `[E-SFC-KEYX]` if absent on `get`).
- `hilbert_len(h)`, `hilbert_entry_key/x/y/val(h, idx)` — indexed entry inspection.

### Out-of-Order Inserts & Rebuild-Epoch Policy (Slice-2)

When points arrive in arbitrary spatial order or update existing coordinates:

- `hilbert_insert_unordered(h, x, y, v)` — bounds-checks $(x, y)$, encodes the Hilbert key, and appends without rejecting out-of-order or duplicate keys. Marks the map dirty (`hilbert_is_dirty(h) == true`) whenever a key is $\le$ the previous key.
- `hilbert_rebuild(h) -> int` — deterministic $O(n \log n)$ in-place heapsort by `(key, insertion_order)` followed by compaction and deduplication that **keeps the latest inserted value** for duplicate keys (retraction/update semantics). Clears `dirty`, invalidates any cached box range, increments `epoch`, and returns the new `epoch`. No-op ($O(1)$) if already clean.
- `hilbert_is_dirty(h) -> bool` — reports whether unordered inserts are awaiting rebuild.
- `hilbert_epoch(h) -> int` — monotonic counter incremented on every rebuild.
- **Auto-rebuild on read:** Calling `hilbert_get`, `hilbert_has`, `hilbert_box_first`, `hilbert_box_next`, or `hilbert_entry_*` on a dirty map automatically triggers `hilbert_rebuild(h)` first, so readers always observe a sorted, deduplicated index.

```sn
let h = hilbert_new(6) // 64x64 grid
hilbert_insert_unordered(h, 40, 40, 4040)
hilbert_insert_unordered(h, 12, 18, 1218)
hilbert_insert_unordered(h, 12, 18, 9999) // updates (12, 18) -> 9999
let ep = hilbert_rebuild(h)               // ep == 1, hilbert_len(h) == 2
```

### Lawder–King $\Theta(k)$ `BIGMIN` Box Queries (Slice-2)

`hilbert_box_first(h, x0, y0, x1, y1)` and `hilbert_box_next(h, x0, y0, x1, y1, idx)` iterate all entries inside the axis-aligned box $[x_0, x_1] \times [y_0, y_1]$ in Hilbert-code order:

1. **$\Theta(k)$ exact box range (`sn_hilbert_box_range`):** Uses greedy top-down descent over the 4-state Hilbert orientation automaton (`SN_HILB_QX`, `SN_HILB_QY`, `SN_HILB_NEXT`) to compute the exact `[kmin, kmax]` in $\Theta(k)$ steps instead of $\Theta(\text{perimeter} \cdot k)$.
2. **$\Theta(k)$ iterative `BIGMIN` (`sn_hilbert_bigmin`):** Whenever the iterator lands on an out-of-box point at `keys[idx]`, it computes the smallest Hilbert code $\ge \text{keys}[\text{idx}] + 1$ whose coordinate lies inside the query box in strictly $O(k)$ time with zero recursion.
3. **Galloping `lower_bound_from`:** Jumps directly from `idx + 1` to `next_k` in $O(\log \Delta)$, skipping entire out-of-box gaps between curve segments instead of scanning them linearly.

---

## 4. Runtime Error Codes

| Code | Meaning |
| :--- | :--- |
| `[E-SFC]` | Bounds violation, invalid order $k$, non-square/non-power-of-two dims on `morton_new`, or 256 MB lane budget exceeded |
| `[E-SFC-ORDER]` | Out-of-order key passed to strict `hilbert_insert` (use `hilbert_insert_unordered` + `hilbert_rebuild`) |
| `[E-SFC-DUP]` | Duplicate key passed to strict `hilbert_insert` |
| `[E-SFC-KEYX]` | Absent key passed to `hilbert_get` (probe with `hilbert_has` first) |
| `[E-SFC-PATH]` | `SN_SFC_FORCE_PATH=bmi2` requested on a CPU without BMI2 support |

---

## 5. Verification & Benchmarks

- **Tests:** `tests/systems/test_sfc.c` (compiled and verified with ASan + UBSan, `RC=0`), verifying `BIGMIN` exactness against brute-force scan, unordered insert/retraction/auto-rebuild, padded Morton round-trips, and all Slice-1 backstops.
- **Benchmark (`k=10`, 1024×1024 grid, 4,096 points, 5,000 box queries, bit-exact sum `40656553712`):**
  - **SNlang Hilbert `BIGMIN` (`snc -O 2`):** **10 ms**
  - **C SoA linear scan (`clang -O2`):** **16 ms** (SNlang **1.6× faster**)
  - **Rust `Vec` linear scan (`rustc -O`):** **17 ms** (SNlang **1.7× faster**)
