# Adversarial Peer Review: Papers 01 & 05 (Monarch/Butterfly & FWHT/Fastfood)

> **Audited Papers:**
> 1. `innovation_labs/matrix_research/01_monarch_butterfly_structured_factors.md`
> 2. `innovation_labs/matrix_research/05_hadamard_walsh_fastfood_projections.md`
>
> **Reference VM Baselines (Paper 10, `clang -O3 -march=native`, strict IEEE, Xeon Platinum 8481C):**
> - `gotoblas_avx2_6x16`: **87.47 GFLOP/s** ($N=512$)
> - `gotoblas_avx512_12x32`: **156.44 GFLOP/s** ($N=512$)

---

## Executive Summary Table

| Paper | Verdict | Peak Claimed Speedup | Re-Normalized vs. AVX2 (`87.47 GF/s`) | Re-Normalized vs. AVX-512 (`156.44 GF/s`) | Theoretical Op Ratio | Critical Flaws Caught |
| :--- | :--- | ---: | ---: | ---: | ---: | :--- |
| **01: Monarch / Butterfly** | **CONDITIONAL PASS** *(Needs Specific Fix/Scope)* | `80.45×` ($B=1$, $N=4096$); `85.39×` ($B=16$, $N=4096$) | **`2.00×`** ($B=1$); **`2.86×`** ($B=16$) *(Sub-1× at $N=256$)* | **`1.12×`** ($B=1$); **`1.60×`** ($B=16$) *(Sub-1× at $N=256, 1024$)* | `8.0×` ($N=256$); `16.0×` ($N=1024$); `32.0×` ($N=4096$) | (1) DFT theorem missing permutation $P$ — raw $F_N$ blocks are full-rank, not rank-1; (2) Index mismatch in Thm 2.1 vs. Thm 3; (3) Indexing bug in `.sn` sketch (`x_ptr[i]` instead of `x_ptr[k*b+i]`); (4) Nonexistent `snc 0.3.1` builtins (`ptr_load_f32`/`ptr_store_f32`); (5) Weak `2.18–5.72 GF/s` dense baseline |
| **05: FWHT / Fastfood** | **CONDITIONAL PASS** *(Needs Specific Fix/Scope)* | `1992.3×` ($3\times$, $B=1$, $N=4096$); `1788.0×` ($3\times$, $B=32$, $N=4096$) | **`36.19×`** ($B=1$); **`33.45×`** ($B=32$) | **`20.23×`** ($B=1$); **`18.70×`** ($B=32$) | `21.3×` ($N=256$); `68.3×` ($N=1024$); `227.6×` ($N=4096$) | (1) Weak `1.6–2.2 GF/s` dense baseline inflates speedup by ~55×–98×; (2) Op count omits $kN$ diagonal multiplications; (3) Backward pass $2N\log_2 N$ requires caching $u$ (else $3N\log_2 N$); (4) Data race / `wave` capture violation on `h` in `.sn` sketch; (5) Nonexistent `snc 0.3.1` builtins + C-style param syntax; (6) Naive unclipped INT2 MSE regression (`0.24×–0.32×`, worse than unrotated) |

---

## Paper 01: Monarch / Butterfly Structured Factorized Linear Maps

### 1. Proof Verification
- **Theorem 1 (Parameter, FLOP, Bandwidth Complexity) — PASS:**
  - Parameters: $2 b^3 = 2 N\sqrt{N}$; compression ratio vs. $N^2$ is $\sqrt{N}/2$ (`8×` at $N=256$, `16×` at $N=1024$, `32×` at $N=4096$). Exact.
  - Forward FLOPs: two batched block-GEMMs of $b$ blocks each of size $(b \times b) \times (b \times B)$, totaling $2 B N\sqrt{N}$ FMAs ($4 B N\sqrt{N}$ FLOPs). Exact.
  - Arithmetic intensity: $\text{AI}_{\text{dense}} \to B/2$ ($B \ll N$), $\text{AI}_{\text{Monarch}} \to B/2$ ($B \ll \sqrt{N}$). Exact.
- **Theorem 2.1 ($N$-point DFT in $\mathcal{M}(N, 2)$) — FAIL (Missing Permutation & Index Mismatch):**
  - Lines 68–71 write $n = kb + i$, $m = lb + j$, expand $\exp(-2\pi i (lb+j)(kb+i)/N) = F_b[l,i] \cdot D[j,i] \cdot F_b[j,k]$, and claim the raw $N$-point DFT $F_N$ lies exactly in $\mathcal{M}(N, 2) = \{P B_1 P^\top B_2\}$.
  - **Counterexample (verified numerically at $b=4, N=16$):** Under Theorem 3's indexing $M_{lb+j, kb+i} = B_1[j,l,k] B_2[k,j,i]$, the reshaped blocks $\widetilde{W}^{(j,k)}_{l,i} = F_{lb+j, kb+i}$ of raw $F_N$ have **rank 4 (full rank)**, NOT rank 1.
  - **Fix:** Only the **digit-transposed** DFT $F_N P$ (setting $n = ib + k, m = lb + j$) has exact rank-1 blocks, yielding $\max|M - F_N P| = 8.16 \times 10^{-15}$ vs. $\max|M - F_N| = 2.0$. Line 71 also indexes $B_2^{(i)}$ by inner index $i$ instead of outer block index $k$.
- **Theorem 2.2 (1D Circular Convolution) — MINOR FLAW:**
  - For complex $F_N$, $F_N^{-1} = \frac{1}{N} F_N^H$ (conjugate transpose, not real transpose $F_N^\top$), and both factors inherit the missing permutation $P$ from Theorem 2.1.
- **Theorem 2.3 (Walsh-Hadamard $H_N$) — PASS:** Verified numerically at $b=4, N=16$: $\max|H_N - P (I_b \otimes H_b) P^\top (I_b \otimes H_b)| = 0.0$.
- **Theorem 3 (Closed-Form Projection via Rank-1 SVD) — PASS (minor complex caveat):** Elementwise expansion cleanly partitions $W$ into $b^2$ disjoint $b \times b$ blocks; complex matrices require conjugation $v_1^H$.
- **Theorem 4 (Backward Pass & Complexity) — PASS:** Exact backward cost $4 B N\sqrt{N}$ FMAs ($8 B N\sqrt{N}$ FLOPs), giving fwd+bwd ratio $\sqrt{N}/2$.

### 2. Baseline Fairness Audit (Paper 10 Baselines: AVX2 `87.47 GF/s`, AVX-512 `156.44 GF/s`)

| Batch | $N$ | Paper 01 Monarch (ms) | Monarch GF/s | Paper 01 Dense (ms / GF/s) | Claimed Speedup | Fair Dense AVX2 (ms) | **Fair Speedup vs. AVX2** | Fair Dense AVX-512 (ms) | **Fair Speedup vs. AVX-512** | Theoretical FLOP Ratio |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `1` | 256 | `0.005` | `9.52` | `0.081` (`4.88`) | `15.62×` | `0.0045` | **`0.90×`** *(slower)* | `0.0025` | **`0.50×`** *(slower)* | `8.0×` |
| `1` | 1024 | `0.049` | `8.10` | `1.737` (`3.62`) | `35.78×` | `0.0719` | **`1.47×`** | `0.0402` | **`0.82×`** *(slower)* | `16.0×` |
| `1` | 4096 | `0.574` | `5.48` | `46.216` (`2.18`) | `80.45×` | `1.1508` | **`2.00×`** | `0.6435` | **`1.12×`** | `32.0×` |
| `16` | 256 | `0.094` | `8.35` | `1.101` (`5.72`) | `11.69×` | `0.0719` | **`0.77×`** *(slower)* | `0.0402` | **`0.43×`** *(slower)* | `8.0×` |
| `16` | 1024 | `0.730` | `8.62` | `25.046` (`4.02`) | `34.30×` | `1.1508` | **`1.58×`** | `0.6435` | **`0.88×`** *(slower)* | `16.0×` |
| `16` | 4096 | `6.447` | `7.81` | `550.514` (`2.93`) | `85.39×` | `18.4133` | **`2.86×`** | `10.2954` | **`1.60×`** | `32.0×` |

- **Key finding:** Paper 01's "super-linear" `80–85×` speedup is inflated by comparing against an unblocked `2.18–5.72 GFLOP/s` dense baseline. The untuned Monarch kernel (`5.48–9.52 GF/s`) actually **loses** to tuned AVX-512 GEMM at $N=256, 1024$ and wins by only `1.12×–1.60×` at $N=4096$.
- **Important nuance:** Monarch's true asymptotic advantage (`32×` at $N=4096$) will materialize **only after** its $b \times b$ batched block microkernels are register-blocked with Paper 10's AVX2/AVX-512 microkernel, plus for DRAM-bandwidth-bound $B=1$ decode where `64 MiB` dense weights spill DRAM while `2 MiB` Monarch weights stay in L2.

### 3. Production Viability & SNlang Integration Audit
- **Critical `.sn` sketch bugs:**
  1. **Wrong-math indexing bug (lines 161, 175, 191):** `monarch_block_dot` reads `ptr_load_f32(x, i)` instead of `x[k * b + i]` in Stage 1 (and `v_buf[j * b + k]` in Stage 3).
  2. **Nonexistent `snc 0.3.1` builtins:** `compiler/src/check/mod.rs:921-922` defines `ptr_load`/`ptr_load_byte`/`ptr_load_f64`/`ptr_load_str` (no `ptr_load_f32`/`ptr_store_f32`; SNlang `float` is `f64`).
  3. **Comment/code mismatch (lines 180–186):** Claims "Morton-tiled in Elastic Lane" but implements a naive `k`/`j` row-column transpose loop.

### 4. Verdict: **CONDITIONAL PASS (Needs Specific Fix/Scope)**
1. Fix Theorem 2.1/2.2 to state $F_N P \in \mathcal{M}(N, 2)$ explicitly with matching indexing and conjugate transpose $F_N^H$.
2. Fix the block offset bug in `monarch_block_dot`, replace nonexistent `ptr_*_f32` calls with valid `snc 0.3.1` builtins or native SIMD kernels, and implement real tiled transpose for Stage 2.
3. Pair Monarch's $b \times b$ blocks with Paper 10's register-blocked microkernel and scope deployment to $N \ge 1024$ (structured mixers / low-batch decode).

---

## Paper 05: Fast Walsh-Hadamard Transform (FWHT) & Randomized Projections

### 1. Proof Verification
- **Theorem 1 (Symmetry, Orthogonality, Self-Inverse) — PASS.**
- **Theorem 2 ($N \log_2 N$ Add/Sub, 0 Multiplies) — PASS (minor omission):** Exact for pure $H_N x$; Section 4.3's $3\times$ FWHT-D count omits the $3N$ diagonal multiplications (or sign-flips for Rademacher $\pm 1$).
- **Theorem 3 (Ailon-Chazelle / Hoeffding Incoherence Bound) — PASS:** Exact; numerically verified $t(\delta=0.01)$: `0.29106` ($N=256$), `0.15455` ($N=1024$), `0.08154` ($N=4096$).
- **Theorem 4 (Exact Backward Pass) — PASS (caching caveat):** Claimed $2 N \log_2 N$ backward cost requires caching $u = H_N D_1 x$ from the forward pass ($O(N)$ memory); otherwise $3 N \log_2 N$.

### 2. Baseline Fairness Audit (Paper 10 Baselines: AVX2 `87.47 GF/s`, AVX-512 `156.44 GF/s`)

| Batch | $N$ | $k$ | FWHT (ms) | GAdd/s | Paper 05 Dense (ms / GF/s) | Claimed Speedup | Fair Dense AVX2 (ms) | **Fair Speedup vs. AVX2** | Fair Dense AVX-512 (ms) | **Fair Speedup vs. AVX-512** | Theoretical Op Ratio |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `1` | 256 | `1×` | `0.0002` | — | `0.0645` (`2.0`) | `331.9×` | `0.00150` | **`7.49×`** | `0.00084` | **`4.19×`** | `64.0×` |
| `1` | 256 | `3×` | `0.0006` | `10.4` | `0.0645` (`2.0`) | `109.3×` | `0.00150` | **`2.50×`** | `0.00084` | **`1.40×`** | `21.3×` |
| `1` | 1024 | `1×` | `0.0008` | — | `1.2218` (`1.7`) | `1468.0×` | `0.02398` | **`29.97×`** | `0.01341` | **`16.76×`** | `204.8×` |
| `1` | 1024 | `3×` | `0.0024` | `12.9` | `1.2218` (`1.7`) | `513.2×` | `0.02398` | **`9.99×`** | `0.01341` | **`5.59×`** | `68.3×` |
| `1` | 4096 | `1×` | `0.0038` | — | `21.0481` (`1.6`) | `5537.1×` | `0.38361` | **`100.95×`** | `0.21449` | **`56.44×`** | `682.7×` |
| `1` | 4096 | `3×` | `0.0106` | `14.0` | `21.0481` (`1.6`) | `1992.3×` | `0.38361` | **`36.19×`** | `0.21449` | **`20.23×`** | `227.6×` |
| `32` | 256 | `3×` | `0.0149` | `13.2` | `1.9257` (`2.2`) | `129.0×` | `0.04795` | **`3.22×`** | `0.02681` | **`1.80×`** | `21.3×` |
| `32` | 1024 | `3×` | `0.0808` | `12.2` | `38.2319` (`1.8`) | `473.3×` | `0.76722` | **`9.50×`** | `0.42898` | **`5.31×`** | `68.3×` |
| `32` | 4096 | `3×` | `0.3670` | `12.9` | `656.2462` (`1.6`) | `1788.0×` | `12.27554` | **`33.45×`** | `6.86360` | **`18.70×`** | `227.6×` |

- **Key finding:** FWHT retains a **large, decisive real speedup even after full re-normalization** against Paper 10's tuned AVX-512 GEMM (`18.70×–20.23×` at $N=4096$ for $3\times$ Fastfood; **`56.44×`** for $1\times$ incoherence rotation).

### 3. Production Viability & SNlang Integration Audit
- **INT2 clipping guard:** Unclipped max-abs INT2 ternary MSE worsens by `3.1×–4.2×` (`0.32×–0.24×`) after FWHT rotation; must require optimal Gaussian clipping or QuIP# E8 lattice VQ for sub-4-bit quantization. INT4 uniform symmetric quantization works cleanly (`5.23×–10.77×` lower MSE).
- **Critical `.sn` sketch bugs:**
  1. **Data race / `wave` capture violation (lines 250, 272, 275):** `int h = 1` declared outside `wave` and mutated inside workers (`E0812`).
  2. **Nonexistent `snc 0.3.1` builtins & C-style param syntax:** Uses `ptr_load_f32`/`ptr_store_f32`/`ptr_offset` and `(ptr buf, int stride)` instead of `(buf: ptr, stride: int)`.
  3. **Sign-flip optimization:** Line 268 multiplies `x * d` instead of IEEE-754 sign-bit XOR.

### 4. Verdict: **CONDITIONAL PASS (Needs Specific Fix/Scope)**
1. Move `int h = 1` inside `wave`, fix SNlang parameter syntax, and use valid `snc 0.3.1` builtins or SIMD `vaddps`/`vsubps` intrinsics.
2. Add $kN$ diagonal-multiply term and document $O(N)$ activation caching for $2N\log_2 N$ backward.
3. Update baseline fairness note to **`18.7×–20.2×`** vs. AVX-512 (`33.5×–36.2×` vs. AVX2) for $3\times$ FWHT-D at $N=4096$.
4. Enforce hard guard disallowing unclipped max-abs INT2 after FWHT.
