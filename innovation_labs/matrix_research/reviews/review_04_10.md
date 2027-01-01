# Adversarial Mathematical & Systems Peer Review: Wave-1 Matrix Research Papers 04 & 10

**Reviewer Role:** Adversarial Mathematical & Systems Peer Reviewer  
**Reviewed Papers:**
1. `04_strassen_winograd_alphatensor_hybrid.md` — *Frontier 04: Asymptotically Fast Bilinear Tensor-Rank Schemes + Recursive Morton-Z Layout & `region` Elastic Lanes*
2. `10_bare_metal_microkernel_sfc_register_blocking.md` — *Frontier 10: Hardware-Optimal Core Microkernels — Hong-Kung I/O Complexity Lower Bound, GotoBLAS Register Blocking, Morton-Z Cache-Oblivious Tiling, and Bare-Metal Assembly/SIMD*

**Audit Environment (Directly Verified via `lscpu` & `sysfs`):**
- CPU: `Intel(R) Xeon(R) Platinum 8481C` (Sapphire Rapids, Family 6 Model 143, 2 vCPUs online, 1 thread/core, KVM hypervisor)
- Caches: L1d = `48 KiB` (12-way, 64 B line), L1i = `32 KiB` (8-way, 64 B line), L2 = `2048 KiB` (16-way, 64 B line), L3 = `107520 KiB` (`105 MiB`, 15-way, 64 B line)
- Reference Specs (Intel Xeon Platinum 8481C, Sapphire Rapids-SP): 2× 512-bit FMA units/core, 2.0 GHz base / 3.8 GHz max single-core turbo
- Date of Review: `2027-01-01`

---

## Executive Summary of Verdicts

| Paper | Verdict | Core Strengths | Critical Blocking Flaws |
| :--- | :---: | :--- | :--- |
| **Paper 04** (`strassen_winograd_alphatensor_hybrid.md`) | **CONDITIONAL PASS** | Exact bilinear algebra, verified Theorem 1 recurrence & closed form, exact Sec 2.2 & Sec 2.5 in-place schedule, honest $\mathbb{F}_2$ rank-47 vs. $\mathbb{R}$ rank-49 distinction, exact $\Lambda=12/18$ stability constants. | **Weak baseline fallacy:** FP64 `TiledGEMM` baseline ran at `12.96 GFLOP/s` (`1325.5 ms` at $N=2048$) — **5.4×–6.0× slower** than Paper 10's AVX-512 microkernel. Claimed `N_0 < 256` crossover collapses to **`N_0 ≈ 644–1,654`** (optimized pack) or **`2,895–4,162`** (Paper 04's `1.81 GB/s` pack). Benchmarked `0.969 N^2` arena exceeds proven `0.656 N^2` ($k=3$) by **+47.6%**. |
| **Paper 10** (`bare_metal_microkernel_sfc_register_blocking.md`) | **CONDITIONAL PASS** | Sound Hong-Kung / Loomis-Whitney proof structure, exact AM-GM register tile AI derivation (including `AVX2 8.73` vs `AVX-512 17.45`), impressive `156.44 GFLOP/s` FP32 single-core throughput (64%–98% of peak depending on turbo bin). | **Proof editing artifacts & factor-of-2 mismatch** in Theorem 1 (`(wait: ...)` left in prose; statement vs. proof line 58). **L1d occupancy contradiction:** AVX-512 `A+B` strips = `44 KiB / 48 KiB` (**91.7%**), violating the paper's own `≤ 50%` rule. **Missing FP64 benchmarks** and incomplete `max_err = 0.00e+00` caveat (only proves identical $k$-order rounding vs. `naive_ijk`, not exactness vs. FP64). |

---

## 1. Paper 04 Adversarial Audit (`04_strassen_winograd_alphatensor_hybrid.md`)

### 1.1 Proof Verification

#### A. Operation Count Recurrence & Closed Form (Theorem 1) — **PASS**
Independently verified by symbolic expansion and numerical recursion in Python:
- Recurrence: $T(N) = 7 T(N/2) + 15(N/2)^2$.
- Closed form:
  $$T(N) = 7^k T(N_0) + 15 \sum_{i=0}^{k-1} 7^i \left(\frac{N}{2^{i+1}}\right)^2 = 7^k T(N_0) + 5 N^2 \left[\left(\frac{7}{4}\right)^k - 1\right].$$
- Base case $k = \log_2 N$, $N_0 = 1$, $T(1) = 1$:
  - $N=2$: recurrence = `22`, closed form $6\cdot 7^1 - 5\cdot 4 = 22$ (exact match).
  - $N=4$: recurrence = `214`, closed form $6\cdot 7^2 - 5\cdot 16 = 214$ (exact match).
  - $N=8$: recurrence = `1738`, closed form $6\cdot 7^3 - 5\cdot 64 = 1738$ (exact match).
  - $N=16$: recurrence = `13126`, closed form $6\cdot 7^4 - 5\cdot 256 = 13126$ (exact match).
- **Minor rounding check on FLOP Savings Table (Sec 2.3):** Exact savings with $T(N_0) = 2N_0^3$ at $k=2$ are `21.42%` ($N=256$), `22.43%` ($N=512$), `22.93%` ($N=1024$), `23.19%` ($N=2048$). Paper reports `21.41%, 22.42%, 22.93%, 23.18%` — off by `0.01%` (trivial rounding, non-blocking).

#### B. Strassen–Winograd Scheme (Sec 2.2) & In-Place Schedule (Sec 2.5) — **PASS**
Independently verified in Python/NumPy (`m=4`, random Gaussian `A, B`):
- Section 2.2 equations (`S1..S4`, `T1..T4`, `M1..M7`, `U1..U7`): `max_abs_err = 1.33e-15` (exact to FP64 machine epsilon).
- Section 2.5 8-step in-place schedule using only `X, Y` scratchpads: `max_abs_err = 1.33e-15` with zero premature overwrites of inputs or quadrants.

#### C. Brent / Higham / Bini–Lotti Stability Constants ($\Lambda = 12$ vs. $18$) — **PASS (with Precision Clarification)**
Computed $\Lambda = \max_{1 \le i \le 4} \sum_{r=1}^7 |W_{ir}| \cdot \|u_r\|_1 \cdot \|v_r\|_1$ directly from the factor matrices:
- **Original Strassen (18 adds):** Row sums for $(C_{11}, C_{12}, C_{21}, C_{22})$ are `[12, 4, 4, 12]` $\implies \Lambda = \mathbf{12}$ ($\log_2 12 = 3.5850$).
- **Strassen–Winograd (15 adds):** Row sums for $(C_{11}, C_{12}, C_{21}, C_{22})$ are `[2, 18, 18, 18]` $\implies \Lambda = \mathbf{18}$ ($\log_2 18 = 4.1699$).
  - Note: Paper line 164 attributes $\Lambda = 18$ specifically to $M_6 = S_2 T_2$ (`3×3 = 9`). More completely, **all three** rows $C_{12}, C_{21}, C_{22}$ tie at `18` simultaneously because `M_3` (`4×1=4`), `M_4` (`1×4=4`), `M_5` (`2×2=4`), and `M_7` (`2×2=4`) combine with `M_6` (`9`) and `M_1` (`1`).
- Stability envelope table (lines 166–172) verified exact:
  - FP64 ($u = 2^{-53}$): $k=1 \implies 12u = 1.33\times 10^{-15}$, $18u = 2.00\times 10^{-15}$; $k=3 \implies 12^3 u = 1.92\times 10^{-13}$, $18^3 u = 6.48\times 10^{-13}$.
  - FP32 ($u = 2^{-24}$): $k=1 \implies 12u = 7.15\times 10^{-7}$, $18u = 1.07\times 10^{-6}$; $k=3 \implies 12^3 u = 1.03\times 10^{-4}$, $18^3 u = 3.48\times 10^{-4}$.
  - FP16 ($u = 2^{-11}$): $k=3 \implies 12^3 u = 0.844$, $18^3 u = 2.848 > 1.0$ (**unsafe**, confirmed).
- **Adversarial Caveat:** The paper's empirical benchmark only tests *uniform random* $[-1, 1]$ matrices (condition number $\kappa \approx O(N)$). It does **not** empirically stress-test adversarial cancellation matrices ($\|A\|_\infty \|B\|_\infty \gg \|AB\|_\infty$) or non-uniform dynamic ranges where component-wise error fails catastrophically.

#### D. AlphaTensor $\mathbb{F}_2$ Rank-47 vs. $\mathbb{R}$ Rank-49 — **PASS**
Correctly distinguishes:
- **$\langle 4,4,4; 47 \rangle$** ($\omega = \log_4 47 \approx 2.7776$): **$\mathbb{F}_2$ only** (exact modular arithmetic).
- **$\langle 4,4,4; 49 \rangle$** ($\omega = \log_4 49 = \log_2 7 \approx 2.8074$): over $\mathbb{R}$ / general rings, matching Strassen$^2$.
No misleading claim is made that rank-47 applies to IEEE FP32/FP64.

#### E. Workspace Proof Gap ($\frac{2}{3}N^2$ Proven vs. `0.969 N^2` Benchmarked) — **MINOR/MODERATE DEFECT**
- Theorem 3 proves $W(N, k) = \frac{2}{3}N^2(1 - 4^{-k})$:
  - $k=1$: `0.500 N^2`
  - $k=2$: `0.625 N^2`
  - $k=3$: `0.65625 N^2`
- The benchmarked C implementation allocates an extra `4q` output guard whenever `acc == 1` (Steps 5 and 8), resulting in exact high-water marks:
  $$W_{\text{bench}}(N, k) = 0.500 N^2 + \sum_{i=1}^{k-1} \frac{6}{4^{i+1}} N^2 = \left(1 - \frac{1}{2 \cdot 4^{k-1}}\right) N^2$$
  - $k=1$: `0.500 N^2` (matches Theorem 3)
  - $k=2$: `0.875 N^2` (**+40.0%** above Theorem 3's `0.625 N^2`)
  - $k=3$: `0.96875 N^2` $\approx$ `0.969 N^2` (**+47.6%** above Theorem 3's `0.65625 N^2`)
- **Assessment:** To its credit, Section 2.5 honestly discloses this gap (lines 204–209). However, the paper's status header (`Proven & Empirically Verified`) overstates empirical confirmation of Theorem 3: the benchmark verified the **`acc == 1` guard variant** ($\to 1.0\,N^2$), not the strict $\frac{2}{3}N^2$ bound.

---

### 1.2 Baseline Fairness & True Crossover $N_0$ Audit (CRITICAL)

#### A. Paper 04's Baseline Throughput
From Table 4.2 ($2N^3$ FLOPs divided by wall time):

| $N$ | Total FLOPs ($2N^3$) | Baseline Time (ms) | Baseline Throughput (GFLOP/s) | SW-$k$=3 Effective GFLOP/s\* | Pack Time (ms) | Effective Pack BW (A+B) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 256 | `3.355e+07` | 2.01 | **16.69** | 21.09 | 0.53 | 1.98 GB/s |
| 512 | `2.684e+08` | 16.57 | **16.20** | 18.80 | 2.06 | 2.04 GB/s |
| 1024 | `2.147e+09` | 155.38 | **13.82** | 17.03 | 9.51 | 1.76 GB/s |
| 2048 | `1.718e+10` | 1325.50 | **12.96** | 16.61 | 37.01 | **1.81 GB/s** |

*\*Effective GFLOP/s computed as $T_{\text{SW}}(N, k) / \text{Time}_{\text{SW}}$.*

**Key Critique:** Paper 04's baseline FP64 `TiledGEMM` (`12.96 GFLOP/s` at $N=2048$) achieves only **16.2%** of a 2.5 GHz Sapphire Rapids core's FP64 peak (`80 GFLOP/s`), and is **5.4×–6.0× slower** than Paper 10's AVX-512 microkernel scaled to FP64 (`~70–78 GFLOP/s`). Consequently:
1. The claimed **`1.90×` speedup** at $N=2048, k=3$ (exceeding the theoretical `1.48×` limit from `32.5%` FLOP reduction) is a **confounded artifact**: `+28%` of that speedup comes from comparing Morton-Z L1d-resident leaf tiles against a poor row-major baseline suffering power-of-2 cache conflict misses — NOT from Strassen–Winograd itself.
2. Notice the **packing bandwidth is disastrous**: packing two $2048\times 2048$ FP64 matrices (`64 MiB`) took `37.01 ms`, which is only **`1.81 GB/s`** (~5%–10% of achievable DDR5/L3 copy bandwidth!).

#### B. True Crossover $N_0$ Against Paper 10's `70–78 GFLOP/s` AVX-512 FP64 Microkernel
For 1-level Strassen–Winograd ($k=1$):
$$T_{\text{base}}(N) = \frac{2N^3}{P_{\text{base}}}, \qquad T_{\text{SW}}(N, 1) = \frac{7}{8} \cdot \frac{2N^3}{P_{\text{base}}} + \frac{3.75\, N^2 \cdot B_{\text{add}}}{\text{BW}_{\text{add}}} + \frac{16\, N^2}{\text{BW}_{\text{pack}}},$$
where `3.75 N^2 = 15 (N/2)^2` quadrant additions require $B_{\text{add}} = 24\text{ B/FLOP}$ (2 reads + 1 write $\times$ 8 B FP64) and packing $A, B$ once requires `16 N^2` bytes. Setting $T_{\text{SW}} = T_{\text{base}}$ yields the exact analytical crossover:
$$N_{\text{cross}} = 4\, P_{\text{base}} \left( \frac{3.75\, B_{\text{add}}}{\text{BW}_{\text{add}}} + \frac{16}{\text{BW}_{\text{pack}}} \right).$$

| Base Kernel $P_{\text{base}}$ (FP64) | Addition BW ($\text{BW}_{\text{add}}$) | $N_{\text{cross}}$ (Paper 04 Pack `1.81 GB/s`) | $N_{\text{cross}}$ (Optimized Pack `20 GB/s`) | $N_{\text{cross}}$ (Pre-Packed Morton, Zero Pack) |
| :--- | :--- | ---: | ---: | ---: |
| Paper 04 Baseline (`12.96 GF/s`) | DRAM `20 GB/s` | — | — | `233` |
| **Paper 10 AVX-512 (`70 GF/s`)** | DRAM `20 GB/s` | **`3,735`** | **`1,484`** | **`1,260`** |
| **Paper 10 AVX-512 (`70 GF/s`)** | DRAM `35 GB/s` | **`3,195`** | **`944`** | **`720`** |
| **Paper 10 AVX-512 (`70 GF/s`)** | L3 `60 GB/s` | **`2,895`** | **`644`** | **`420`** |
| **Paper 10 AVX-512 (`78 GF/s`)** | DRAM `20 GB/s` | **`4,162`** | **`1,654`** | **`1,404`** |
| **Paper 10 AVX-512 (`78 GF/s`)** | DRAM `35 GB/s` | **`3,560`** | **`1,052`** | **`802`** |
| **Paper 10 AVX-512 (`78 GF/s`)** | L3 `60 GB/s` | **`3,226`** | **`718`** | **`468`** |

**Verdict on Crossover Claim:**
- At $P_{\text{base}} = 70\text{ GFLOP/s}$ and `35 GB/s` memory bandwidth, **$N=256$ is NOT faster** (`0.48 ms` classical vs. `0.59 ms` pre-Morton SW-$k$=1, or **`1.17 ms`** with Paper 04's pack — **2.4× slower**!).
- With Paper 04's unoptimized `1.81 GB/s` pack, Strassen–Winograd **loses to Paper 10's AVX-512 GEMM all the way past $N=2048$** (`262.5 ms` vs. `245.4 ms` at `70 GF/s`, `35 GB/s` add BW).
- **True Practical Crossover:** With an optimized `20 GB/s` SIMD packer and Paper 10's AVX-512 FP64 base microkernel, the real crossover is **`N_0 ≈ 768–1,536`** (not `256`!). If inputs are already in Morton-Z layout (eliminating pack overhead) and L3-resident (`105 MiB` on 8481C holds $N=2048$: $3 \times 32\text{ MiB} = 96\text{ MiB} < 105\text{ MiB}$), `N_0` drops to **`~420–802`**.

---

## 2. Paper 10 Adversarial Audit (`10_bare_metal_microkernel_sfc_register_blocking.md`)

### 2.1 Proof Verification

#### A. Hong-Kung / Loomis-Whitney I/O Lower Bound (Sec 2.1) — **MINOR/MODERATE EDITORIAL & CONSTANT DEFECTS**
The core proof strategy (Loomis-Whitney Cauchy-Schwarz + segmenting by $M_{\text{fast}}$ I/O transfers) is mathematically valid and yields the correct asymptotic bound $Q = \Omega(MNK / \sqrt{M_{\text{fast}}})$. However, **two unedited draft artifacts and a factor-of-2 mismatch** slipped into the final paper:
1. **Line 39 (Lemma 1):** Contains raw drafting prose: `"Wait — grouping cleanly along i first gives:"`.
2. **Lines 45 vs. 58 vs. 60 (Theorem 1 factor-of-2 inconsistency):**
   - Theorem statement (line 45): $Q \ge \frac{2MNK}{\sqrt{8 M_{\text{fast}}}} - 2 M_{\text{fast}}$
   - Proof line 58: $Q \ge \frac{MNK}{\sqrt{8 M_{\text{fast}}}} - M_{\text{fast}}$
   - Proof line 60: `Q_words >= 2MNK / (2 sqrt(M_fast)) (wait: in FMAs, MNK / (2 sqrt(2 M_fast)))`
   - *Fix required:* Standardize cleanly on $F_t \le (2M_{\text{fast}})^{3/2} = 2\sqrt{2}\,M_{\text{fast}}^{3/2}$ FMAs per segment of $M_{\text{fast}}$ I/Os, yielding $Q \ge \frac{MNK}{2\sqrt{2 M_{\text{fast}}}} - M_{\text{fast}}$ word transfers (i.e., `2MNK` FLOPs divided by $4\sqrt{2 M_{\text{fast}}}$ FLOPs/word). Remove the `(wait: ...)` note.

#### B. AM-GM Optimal Register Tile AI Proof (Sec 2.2) — **PASS**
Verified exact for every entry in Table 2.3:
- **x86-64 AVX2/FMA (`6×16`, $V=8$):** $R_{\text{acc}} = 12$. $\text{AI} = \frac{2\cdot 6\cdot 16}{6+16} = \frac{192}{22} = \mathbf{8.7273 \approx 8.73}$ FLOPs/elem (`2.18` FLOPs/B FP32). Paper's self-correction from `17.5` to `8.73` is exact.
- **x86-64 AVX-512F (`12×32`, $V=16$):** $R_{\text{acc}} = 24$. $\text{AI} = \frac{2\cdot 12\cdot 32}{12+32} = \frac{768}{44} = \mathbf{17.4545 \approx 17.45}$ FLOPs/elem (`4.36` FLOPs/B FP32). Exact.
- **x86-64 AVX-512F alt (`14×32`, $V=16$):** $R_{\text{acc}} = 28$. $\text{AI} = \frac{896}{46} = \mathbf{19.48}$ FLOPs/elem (`4.87` FLOPs/B FP32). Exact.
- **ARM64 NEON (`8×12`, $V=4$):** $R_{\text{acc}} = 24$. $\text{AI} = \frac{192}{20} = \mathbf{9.60}$ FLOPs/elem (`2.40` FLOPs/B FP32). Exact.
- **Cortex-M4/M7 & RV32IM (`4×4`, $V=1$):** $R_{\text{acc}} = 16$. $\text{AI} = \frac{32}{8} = \mathbf{4.00}$ FLOPs/elem (`1.00` FLOP/B FP32). Exact.

#### C. Analytical Cache Blocking ($M_c=192, K_c=256, N_c=512$) vs. Actual VM Cache Sizes — **MODERATE JUSTIFICATION DEFECT**
Cross-checked against actual `/sys/devices/system/cpu/cpu0/cache/` on this VM (`L1d = 48 KiB`, `L2 = 2048 KiB`, `L3 = 105 MiB`, FP32 `w = 4 B`):
- **L2 (`A_pack`):** $192 \times 256 \times 4 = \mathbf{192\text{ KiB}}$ vs. `2048 KiB` L2 (**9.4%**) — comfortable fit.
- **L3 (`B_pack`):** $256 \times 512 \times 4 = \mathbf{512\text{ KiB}}$ vs. `105 MiB` L3 (**0.48%**) — also fits trivially inside L2 (25%).
- **L1d (`A_strip` + `B_strip`):**
  - AVX2 (`6×256`, `16×256`): `6 KiB + 16 KiB = 22 KiB` vs. `48 KiB` L1d (**45.8%**) — satisfies the paper's `≤ 50%` rule.
  - **AVX-512 (`12×256`, `32×256`): `12 KiB + 32 KiB = 44 KiB` vs. `48 KiB` L1d (`91.7%`!)** — leaves only **`4 KiB (8.3%)`** for stack, loop state, prefetch buffers, and $C$ writebacks. Paper line 121 claims these *"fit together inside 48 KiB L1d without conflict!"*, which **directly contradicts** its own line 115 rule (*"reserve $\le \frac{1}{2}$ of each cache level"*). In reality, GotoBLAS keeps `A_strip` (`12 KiB`, 25% of L1d) L1-resident while `B_strip` streams sequentially out of L2 with hardware prefetch — the empirical kernel works well despite the imprecise L1d justification.

#### D. ARM64 / Apple AMX / Cortex-M / RISC-V Derivations — **MINOR TECHNICAL INACCURACY**
- **Apple AMX (`Sec 2.3`, line 98):** Listed as `"64-byte tiles | 32×32 FP32 / tile"`. Technically inaccurate: Apple's undocumented AMX register file holds 8× 64-byte `X` vectors, 8× 64-byte `Y` vectors, and 64 rows × 64 bytes (`4 KiB`) of `Z` accumulator state. A single FP32 outer product (`fma32`) updates a **`16×16` FP32 tile** (not `32×32` FP32); `32×32` applies to **FP16** (`fma16`). The table's AI (`16.00 = 512/32`) corresponds correctly to `16×16`.
- **RISC-V RVV 1.0 (`Sec 2.3`, line 100):** Valid architectural scaling (`LMUL=1` or `2`, `vsetvli`-agnostic).

---

### 2.2 Hardware Peak & `max_err = 0.00e+00` Audit (CRITICAL)

#### A. Proximity to Sapphire Rapids Single-Core Peak
Intel Xeon Platinum 8481C has **2× 512-bit FMA units per core**:
$$\text{Peak}_{\text{FP32}} = 2 \times 16 \text{ lanes} \times 2 \text{ ops/FMA} \times f = 64 \cdot f \text{ GFLOP/s}.$$
Paper 10's reported peak single-core FP32 throughput (`N=512`, Build 1) is **`156.44 GFLOP/s`** (recalculated from `1.716 ms`: `156.43 GFLOP/s`, exact):

| Assumed Effective Core Freq $f$ | Theoretical FP32 Peak ($64f$) | `156.44 GFLOP/s` % of Peak | Theoretical FP64 Peak ($32f$) |
| :--- | ---: | ---: | ---: |
| `2.0 GHz` (Base Clock) | 128.0 GFLOP/s | **122.2%** (proves turbo is active) | 64.0 GFLOP/s |
| `2.5 GHz` | 160.0 GFLOP/s | **97.8%** | 80.0 GFLOP/s |
| `2.7 GHz` | 172.8 GFLOP/s | **90.5%** | 86.4 GFLOP/s |
| `3.0 GHz` | 192.0 GFLOP/s | **81.5%** | 96.0 GFLOP/s |
| `3.4 GHz` | 217.6 GFLOP/s | **71.9%** | 108.8 GFLOP/s |
| `3.8 GHz` (Max Single-Core Turbo) | 243.2 GFLOP/s | **64.3%** | 121.6 GFLOP/s |

**Assessment:** The `156.44 GFLOP/s` figure is **completely physically plausible** (typical sustained AVX-512 single-core turbo on cloud Sapphire Rapids 8481C instances sits around `2.7–3.4 GHz`, making `156.44 GFLOP/s` a strong **72%–91% of sustained peak**). However, Paper 10 omits reporting the **measured CPU frequency** (e.g., via `APERF/MPERF` or `perf stat`) during the run, so exact % of hardware peak cannot be pinned down tighter than `[64.3%, 97.8%]`.

#### B. Is `max_err = 0.00e+00` Genuinely Exact?
**No — it is an artifact of identical sequential $k$-order accumulation and identical rounding against `naive_ijk`, NOT exactness against true arithmetic ($\mathbb{R}$) or FP64.**
- In Build 1 (`clang -O3 -march=native`, no `-ffast-math`), both `naive_ijk` and the packed AVX-512 microkernel accumulate along $k = 0, 1, \dots, K-1$ in strict order with identical IEEE rounding behavior, guaranteeing **bit-exact reproducibility vs. `naive_ijk`**.
- In Build 2 (`-ffast-math`), the compiler reassociates `naive_ijk` independently from the intrinsics microkernel, immediately exposing **`1.72e-05` to `7.44e-05`** absolute discrepancy — still relative to `naive_ijk`, not to an FP64 gold standard.
- Furthermore, Paper 10 does **not** report any FP64 benchmark, forcing Paper 04's crossover audit to extrapolate `~70–78 GFLOP/s` from `140–156 GFLOP/s / 2`.

---

## 3. Concrete Integration Guidelines for SNlang's Core GEMM Engine (`std.linalg` / `std.matrix`)

1. **Adopt Paper 10's Microkernel as the Mandatory Base Engine (Tier 0):**
   - Implement the GotoBLAS 5-loop nest with packed `region` Elastic Lane buffers (64-byte aligned) using `12×32` (AVX-512 FP32), `6×16` (AVX2 FP32), `8×12` (ARM64 NEON), and `4×4` (`--freestanding` Cortex-M/RISC-V).
   - Add an **explicit FP64 microkernel** (`12×16` or `8×16` AVX-512 ZMM, `6×8` AVX2 YMM) and benchmark it directly alongside FP32 on Sapphire Rapids.
   - Compile with strict IEEE (`-O3 -march=native`, **no `-ffast-math`**) since Paper 10 demonstrates strict IEEE is actually *faster* (`156.44` vs. `140.08 GFLOP/s`) and bit-reproducible.
2. **Gate Paper 04's Strassen–Winograd Behind a True Hardware-Calibrated Crossover (Tier 1):**
   - **Do NOT** set the default threshold to `N_0 = 256`.
   - Set default FP64 Strassen–Winograd dispatch to **`N >= 1024`** (with `k = 1` for $N \in [1024, 2048]$, `k = 2` for $N \in [2048, 4096]$, capped at `k <= 3`), and **only** after replacing Paper 04's `1.81 GB/s` Morton packer with a vectorized AVX-512 packer ($\ge 20\text{ GB/s}$).
   - For inputs already in Morton-Z format (e.g., chained multi-GEMM layers), permit lowering the threshold to **`N >= 512`**.
3. **Eliminate Paper 04's `acc == 1` Workspace Guard:**
   - Thread `alpha/beta` accumulation directly into the Paper 10 base microkernel so Strassen–Winograd achieves the proven $\frac{2}{3}N^2(1 - 4^{-k})$ scratchpad bound (`0.656 N^2` at $k=3$) rather than `0.969 N^2`.
4. **Enforce Numerical Safety Guards:**
   - Never invoke Strassen–Winograd for **FP16** without FP32 accumulation ($18^3 u > 1.0$).
   - Default to classical Paper 10 GEMM whenever the caller flags `ill_conditioned` / solver pivot operations (e.g., LU/Cholesky panel updates where component-wise error matters).
   - Restrict **AlphaTensor $\langle 4,4,4; 47 \rangle$** strictly to $\mathbb{F}_2$ / GF(2) / Boolean linear layers.
5. **Pre-Publication Edits Required on Both Papers:**
   - **Paper 04:** Add Paper 10's AVX-512 FP64 baseline to Table 4.2, update the claimed `N_0` crossover, replace the `1.81 GB/s` packer, and update the status line to note that the `0.969 N^2` benchmark verified the `acc == 1` guard variant.
   - **Paper 10:** Remove the unedited drafting notes (`Wait — ...` in Lemma 1, `(wait: ...)` in Theorem 1), reconcile the factor-of-2 mismatch in Theorem 1 (`MNK / (2 sqrt(2 M_fast))`), correct the L1d occupancy explanation (`44 KiB / 48 KiB` streams `B` from L2), fix Apple AMX tile wording (`16×16` FP32), and add measured CPU frequency + FP64 numbers.

---

## UNVERIFIED / GAPS:
- Paper 04's external references (`arXiv:2610.11823`, `arXiv:2508.01748`, `IPDPS24-Fast-and-Stable.pdf`, `STWV-Numerische-Mathematik-26.pdf`) were not fetched or independently verified in this review.
- Neither paper includes retained benchmark source files (`/tmp/bench_04_strassen.c` and `/tmp/bench_10_microkernel.c` were not present on disk); numerical checks relied on reported tables and independent Python/NumPy re-verification.
- Exact sustained AVX-512 turbo frequency of the GCP/KVM host during Paper 10's run was not logged, so peak utilization is bounded to **`64.3%–97.8%`** (`2.5–3.8 GHz`).
- Paper 10's actual FP64 throughput on Xeon Platinum 8481C was extrapolated as `70–78 GFLOP/s` (`~0.5×` of FP32 `140–156 GFLOP/s`); direct FP64 measurement is required before finalizing SNlang's production crossover threshold.
