# Master Synthesis & Peer-Reviewed Verdicts: Beyond-GEMM AI & Core Compute Research Program

> **Program Scope:** 10 independent mathematical research frontiers (Wave 1: `01_*.md`–`10_*.md`, ~252 KB) audited by 5 adversarial peer-review panels (Wave 2: `reviews/review_*.md`, ~96 KB).  
> **Hardware Benchmark Anchor (This VM):** `Intel(R) Xeon(R) Platinum 8481C` (Sapphire Rapids, 2 vCPUs, 48 KiB L1d, 2 MiB L2, 105 MiB L3, AVX2 + AVX-512F), `clang -O3 -march=native` strict IEEE FP32.  
> **Fair Dense GEMM Baselines (Paper 10, single-threaded):**
> - `gotoblas_avx2_6x16`: **87.47 GFLOP/s** ($N=512$), **83.62 GFLOP/s** ($N=1024$)
> - `gotoblas_avx512_12x32`: **156.44 GFLOP/s** ($N=512$), **140.55 GFLOP/s** ($N=1024$), `max_err = 0.00e+00` vs `naive_ijk`

---

## 1. Peer-Reviewed Master Leaderboard (Fair Re-Normalized Benchmarks)

Every Wave-1 paper's claimed speedup was re-normalized by Wave-2 adversarial reviewers against Paper 10's tuned AVX2 (`87.47 GF/s`) and AVX-512 (`156.44 GF/s`) single-threaded dense GEMM microkernels on the exact same machine.

| # | Frontier / Method | Peer Verdict | Wave-1 Claimed Speedup | **Re-Normalized vs AVX-512 (`156.44 GF/s`)** | Key Proven Advantage | Critical Flaws Caught by Wave-2 Review |
| :---: | :--- | :---: | :--- | :--- | :--- | :--- |
| **10** | **Hong-Kung / GotoBLAS Register-Blocked Microkernel** | **CONDITIONAL PASS** *(Core Default)* | `352.52×` vs naive `ijk` ($N=1024$) | **1.00× (Baseline: `156.44 GF/s` FP32)** | Hits Hong-Kung $\Omega(MNK/\sqrt{M})$ I/O bound; `0.00e+00` err vs naive; portable to NEON/AMX/Cortex-M | Clean 2 unedited draft lines in proof; fix factor-of-2 typo in Thm 1; AMX `fma32` is `16×16` (not `32×32`); add FP64 benchmark |
| **05** | **Fast Walsh-Hadamard (FWHT) & Fastfood + Incoherence** | **CONDITIONAL PASS** *(Tier-1 Ship)* | `1788×–5537×` vs naive C | **`18.70×–20.23×`** ($3\times$ Fastfood)<br>**`56.44×`** ($1\times$ Rotation, $N=4096$) | $O(N\log N)$ add/sub, 0 muls; `5.23×–10.77×` lower INT4 MSE; 0/500 Ailon-Chazelle violations | Fix `wave` capture race on `h` & `ptr_*_f32` in `.sn` sketch; forbid unclipped max-abs INT2 (worsens MSE `3.1×–4.2×`) |
| **06a** | **State-Space Duality (SSD / Mamba-2)** | **PASS** *(w/ AVX-512)* | `17.77×` vs exact softmax ($L=4096$) | **`~0.65–0.86 ms`** projected w/ AVX-512 (`~650×` vs naive softmax) | Exact `2.98e-07` vs RecSSM; **`1,360×` less memory** (`48.2 KB` vs `65.5 MB` at $L=4096$) | Scalar inner loop made SSD (`31.5 ms`) slower than RecSSM (`24.5 ms`); branch/clamp `i>=j` to prevent `Inf*0=NaN`; hybrid w/ exact attn for recall |
| **07b** | **Iterative Radix-2 NTT Exact Convolution** | **PASS** *(Tier-1 Ship)* | `90.84×` ($p=998244353$), `61.83×` ($p=12289$) | **`90.84×`** vs direct $O(N^2)$ exact modular conv ($N=4096$) | Exact $O(N\log N)$ cyclic/Toeplitz conv, **0 mismatches**, zero FP drift | Minor: fix joint 3-prime product typo on line 76 (`32,989,341,929,473`) |
| **08a** | **Pure Low-Rank Factorized (`U V^T`)** | **PASS** *(w/ rank rules)* | `229×` vs naive dense ($N=1024, r=32$) | **`3.58×–3.98×`** ($N=1024, r=32$)<br>(`0.120 ms` vs `0.429–0.477 ms`) | Eckart-Young optimal; exact FP32 fwd/bwd (`1.45e-06`); zero-GC `region` intermediate | Enforce $r < \frac{MN}{M+N}$ (real win $r \ll N/4$); vectorize $r=16$ (`0.295 ms` was slower than $r=32$!) |
| **01** | **Monarch / Butterfly Structured Factors** | **CONDITIONAL PASS** *(Needs Microkernel)* | `80.45×–85.39×` vs naive ($N=4096$) | **`1.12×–1.60×`** untuned *(ceiling up to **`32×`** once register-blocked)* | $2N\sqrt{N}$ params/FLOPs (`32×` reduction at $N=4096$); L2-resident (`2 MiB` vs `64 MiB`) | Fix Thm 2.1: $F_N P \in \mathcal{M}(N,2)$ (raw $F_N$ blocks are full rank!); fix `.sn` indexing bug (`x[k*b+i]`); embed Paper 10 microkernel |
| **04** | **Strassen-Winograd + Morton-Z + `region`** | **CONDITIONAL PASS** *(Gated $N\ge 1024$)* | `1.90×` vs `12.96 GF/s` FP64 ($N=2048$) | Crossover at **`N >= 1024`** (`N >= 512` pre-Morton) vs `70–78 GF/s` AVX-512 FP64 | Exact bilinear rank-7; `32.5%` FLOP cut at $k=3$; $\frac{2}{3}N^2$ zero-GC `region` scratch | Replace `1.81 GB/s` packer w/ `>=20 GB/s` SIMD packer; drop `acc==1` guard (`0.969 N^2 -> 0.656 N^2`); cap $k\le 3$, never FP16 |
| **02c** | **BitNet b1.58 Ternary (`{-1, 0, +1}`)** | **CONDITIONAL PASS** *(Decode & MCU)* | `1.09×` vs unblocked `ikj` ($N=1024$) | `0.12×–0.23×` compute-bound; **WINS `8×–20×` in DRAM-bound $B=1$ LLM decode** | `16×–20×` weight compression vs FP32 (`1.60` bits/w base-3); zero multiply on FPU-less MCUs | Invalid cache-cliff claim vs unblocked `ikj`; requires RMSNorm/SubLN (`0.4392` variance factor); needs TL1/TL2 LUTs on CPU |
| **09** | **MADDNESS / PQ 16-Byte SIMD LUT GEMM** | **CONDITIONAL PASS** *(Opt-in Retrieval)* | `9.87×` lookup / `2.04×` E2E vs `56.9 GF/s` AVX2 | **Prebuilt LUT: `1.16×–2.71×`**<br>Lookup: `1.72×–3.53×`; E2E: `0.15×–0.69×` | `504–551 eq-GFLOP/s` via `vpshufb`; 16B register-resident LUT; zero multiplies | Fix false $16v/(v-1)\approx 16v$ limit; in-sample calibration bias; low $R^2$ (`35%–67%`) -> **NOT for LLM generation**, only ANN/draft |
| **06b** | **Performer PRF Kernel Attention** | **CONDITIONAL PASS** | `16.48×` vs exact softmax ($L=4096$) | Same asymptotic $O(Ldm)$ win (`16.8 KB` mem) | Unbiased for unnormalized $\exp(q^Tk)$; constant `16.8 KB` state | Ratio-normalized softmax is biased; sharp peaks ($q^Tk=6$) explode variance ($e^{24}$) |
| **08b** | **Low-Rank + CSR Sparse (`UV^T + S`)** | **CONDITIONAL PASS** | `47.70×` vs `2.44 GF/s` dense | **`0.74×–0.83×`** ($N=1024, r=16$); `1.19×–1.33×` ($N=2048, r=16$) | Recovers outlier accuracy lost by pure low-rank | Scalar CSR (`0.5%` nnz) consumed **83.9%** of runtime; replace CSR with 2:4 or block-sparse |
| **07a** | **RNS + Garner CRT Matmul** | **CONDITIONAL PASS** *(MCU / Exact)* | `0.29×–0.38×` vs scalar INT64 | `0.011×–0.014×` vs AVX-512 FP32 | Carry-free parallel `wave` lanes; exact up to $K=130{,}930$ (`2^48`) | Fix odd-$M$ centered decoding `< ceil(M/2)`; restrict to 8/16-bit MCUs, FHE, or >64-bit exact math |
| **03b** | **Mitchell PWL ($K=4, 16$)** | **CONDITIONAL PASS** *(MCU / ASIC)* | `0.006×` vs AVX-512 FP32 | `0.0009×` vs AVX-512 FP32 | `< 0.053%` max error at $K=16$ with zero hardware multiplier | Fix Theorem 2 bound formula (violated at $K=1$: `9.36% < 9.80%`); strictly FPU-less MCU/ASIC |
| **02a** | **Tropical $(\max, +)$ Semiring** | **CONDITIONAL PASS** *(Graph / DP)* | `1.05×` vs unblocked `ikj` | `0.12×–0.18×` vs AVX-512 FP32 | Exact shortest-path / Viterbi / piecewise-linear tropical geometry | Restrict to `packages/graph` & DP, not general neural GEMM |
| **02b** | **$L_1$ AdderNet** | **REJECT** | `0.16×` vs unblocked `ikj` | `0.014×–0.025×` (`40×–73×` slower) | None on modern SIMD | Naive `ijk` loop, omitted $\Theta(-K\sigma_X)$ mean-shift collapse |
| **03a** | **Uncorrected Mitchell & Q7.8 LNS Dot** | **REJECT** | `0.006×–0.066×` vs FP32 | `0.0009×–0.010×` (`98×–1117×` slower) | Only `LSE_2` / log-softmax | `-11.11%` error; Q7.8 NrmRMSE blows up to **`32.48%`** at $N=512$; broken `.sn` sketch |
| **08c** | **Unfused 4-Core TT-MPO (CPU)** | **REJECT** *(CPU latency)* | `0.03×–0.93×` vs naive dense | `0.001×–0.012×` vs AVX-512 | `48×–123×` storage compression only | Unfused intermediates spill `2 MiB` L2; storage-only until fused contraction kernel exists |
| **06c** | **Hilbert-SFC Attention at $d=64$** | **REJECT** *(current form)* | Unbenchmarked | Unbenchmarked | 2D/3D spatial indexing only | Proof constant bug (`4\sqrt{n}` vs `2\sqrt{n}`), zero benchmarks, curse of dimensionality at $d=64$ |

---

## 2. The Unified SNlang Next-Gen AI & Core Compute Architecture

Instead of chasing one silver bullet, the peer-reviewed evidence proves that beating PyTorch/BLAS across **Linux, Windows, Apple Silicon/MLX, and bare-metal MCUs** requires a **4-layer composable stack** where every mathematical operator sits on top of the Hong-Kung microkernel and SNlang's native memory/parallelism primitives (`region`, `wave`, `morton`, `hilbert`, `--freestanding`):

### Layer 0 — Hardware-Optimal Core Microkernel (`sn_core_gemm`)
- **Foundation (Paper 10):** Strict IEEE GotoBLAS register-blocked packed microkernels:
  - `x86-64 AVX-512F`: `12×32` FP32 (`156.44 GFLOP/s` single-core verified), `12×16` FP64.
  - `x86-64 AVX2+FMA`: `6×16` FP32 (`87.47 GFLOP/s` single-core verified), `6×8` FP64.
  - `ARM64 NEON / Apple Silicon`: `8×12` FP32 + Apple AMX (`16×16` FP32 / `32×32` FP16) & MLX Metal unified-memory dispatch.
  - `Bare-Metal MCU (--freestanding)`: `4×4` FP32/Q15 microkernel for Cortex-M4/M7 (`__SMLAD`) and RISC-V RV32IM/RVV with zero heap.
- **SNlang Integration:** Zero-GC 64-byte-aligned `region` Elastic Lanes for $A_{\text{pack}} / B_{\text{pack}}$, `wave` panel parallelism across cores with zero false sharing, and `morton` SFC macro-tiling.

### Layer 1 — Exact & Asymptotically Faster Dense Operators
- **Gated Strassen-Winograd (Paper 04):** Engaged automatically for FP64/FP32 when $N \ge 1024$ (or $N \ge 512$ if already Morton-Z packed), capped at $k \le 3$ recursion levels for Brent/Higham stability, using $\frac{2}{3}N^2$ zero-GC `region` scratchpad and vectorized $\ge 20$ GB/s Morton packing, calling Layer 0 at leaf $N_0$. Never engaged for FP16 or ill-conditioned linear solves.
- **Exact Iterative Radix-2 NTT (Paper 07b):** Default engine for exact cyclic/Toeplitz/polynomial convolutions ($N \ge 256$, **`90.84×`** speedup, 0 drift).

### Layer 2 — Sub-Quadratic Structured AI & Transformer Operators
- **FWHT / Fastfood & Incoherence Rotation (Paper 05):** **`18.7×–56.4×` faster than tuned AVX-512 GEMM** at $N=4096$. Used for (a) $O(N\log N)$ orthogonal projections / Fastfood layers and (b) QuIP#-style outlier smoothing prior to INT4 quantization (`5.2×–10.8×` MSE reduction; hard guard forbidding unclipped max-abs INT2).
- **Chunkwise State-Space Duality / Mamba-2 (Paper 06a):** Exact 1-semiseparable sequence mixer (`max_err = 2.98e-07`, `1,360×` memory reduction at $L=4096$) executing its intra-chunk and cross-chunk projections via **Layer 0** (`~0.65–0.86 ms` projected), paired in hybrid LLM blocks with minority exact Flash/sparse softmax attention for needle-in-a-haystack recall.
- **Register-Blocked Monarch Layers (Paper 01):** Fixed $F_N P \in \mathcal{M}(N,2)$ formulation with Layer 0 microkernels executing the $b \times b$ batched blocks — targeting $N \ge 1024$ mixers and L2-resident low-batch inference (`32×` parameter/FLOP cut at $N=4096$).
- **Pure Low-Rank `U V^T` + Structured Sparse (Paper 08a):** Fused $(XV)U^T$ inside a `region` Elastic Lane (**`3.58×–3.98×` faster than AVX-512** at $N=1024, r=32$) for LoRA, GaLore, and compressed FFN layers; any outlier residual must use 2:4 or block-sparse format (never scalar CSR).

### Layer 3 — Memory-Bandwidth-Bound Decode, Retrieval & Bare-Metal Edge
- **BitNet b1.58 Ternary Inference (Paper 02c):** Deployed specifically for **memory-bandwidth-bound $B=1$ LLM token generation** (`8×–10×` compression vs FP16, `16×–20×` vs FP32, with RMSNorm/SubLN + TL1/TL2 LUTs) and **FPU-less microcontrollers** (`--freestanding`).
- **Prebuilt-LUT MADDNESS (`vpshufb`/`vqtbl1q_u8`, Paper 09):** Opt-in `gemm_maddness_approx` (**`1.16×–2.71×` faster than AVX-512** with prebuilt LUTs) strictly for ANN/MIPS vector search, early-exit/classification heads, and speculative draft models.
- **RNS + Mitchell PWL (Papers 07a, 03b):** Strictly scoped to 8/16-bit FPU-less MCUs, ASIC/FPGA synthesis, and exact $>64$-bit cryptographic/DSP accumulators.

---

## 3. Immediate Engineering Action Plan

1. **Commit & Push Research Archive:** Push all 10 Wave-1 papers (`01`–`10`), all 5 Wave-2 adversarial peer reviews (`reviews/review_*.md`), and this master synthesis (`00_MASTER_SYNTHESIS_AND_VERDICTS.md`) to `origin/agent-work`.
2. **Build Track A (`packages/linalg`, `packages/stats`, `packages/spatial`, `packages/graph`)** with these peer-reviewed winners wired directly into SNlang's ecosystem:
   - `packages/linalg`: Dense Matrix (`f64`), Morton-Z tiled matmul, FWHT (`O(N log N)`), Monarch structured linear map (with fixed $F_N P$ & offsets), Low-Rank SVD/QR/LU/Cholesky/Eigen, and Iterative Radix-2 NTT convolution.
   - `packages/stats`: Descriptive stats, Welford online variance/covariance, quantiles, PDF/CDF/PPF (Normal, t, Chi2, F, Poisson, Binomial), OLS/ridge regression, hypothesis tests, bootstrap via `wave`.
   - `packages/spatial`: Native 2D/3D `hilbert` & `morton` SFC spatial indexing (where Hilbert actually shines!), k-NN, range/box queries, convex hull, bounding boxes, Haversine/geodesic distance.
   - `packages/graph`: CSR graph + Tropical $(\max,+)$/min-plus semiring shortest paths (Dijkstra, Bellman-Ford, Floyd-Warshall), BFS/DFS, TopoSort, Tarjan SCC, MST (Kruskal/Prim), PageRank, Max-Flow.
3. **Next Wave (Track C & D):** Native C/SIMD Layer-0 microkernel runtime bridge (`AVX2`/`AVX-512`/`NEON`/`MLX`), autograd + Transformer/SSD training library, and `--freestanding` bare-metal Cortex-M/RISC-V core math library.
