# Adversarial Peer Review: Wave-1 Papers 02 & 03 (vs. Paper 10 VM Baseline)

**Reviewer Role:** Mathematical & Systems Peer Reviewer (Adversarial)  
**Date:** 2027-01-01  
**Reviewed Artifacts:**
- `02_tropical_maxplus_and_l1_addernet.md` (Paper 02)
- `03_log_domain_and_lns_mitchell_compute.md` (Paper 03)
- Reference Baseline ONLY: `10_bare_metal_microkernel_sfc_register_blocking.md` (Paper 10)  
**Target VM:** `Intel(R) Xeon(R) Platinum 8481C` (L1d = 48 KiB, L2 = 2 MiB, L3 = 105 MiB, AVX2/AVX-512F, Debian `clang 14.0.6 -O3 -march=native`)

---

## Executive Verdict Summary

| Paper / Method | Verdict | Compute-Bound CPU (vs. P10 AVX2/AVX-512) | Primary Production Regime |
| :--- | :---: | :---: | :--- |
| **P02: Tropical $(\max,+)$ Semiring** | **CONDITIONAL PASS** | **5.70×–8.54× slower** than P10 AVX-512 | Specialized DP / shortest-path / geometry kernels only (NOT dense DNN linear layers) |
| **P02: $L_1$ AdderNet** | **REJECT** (for SNlang x86/GPU core) | **40.2×–73.4× slower** than P10 AVX-512 | Niche research only; weak benchmark (`ijk`) and missing mean-shift analysis |
| **P02: BitNet b1.58 (2-bit `I2_S`)** | **CONDITIONAL PASS** | **2.55×–4.90× slower** (AVX2) / **4.40×–8.23× slower** (AVX-512) | **Memory-bandwidth-bound $B=1$ LLM decode** (16×/8× compression) & **FPU-less MCUs** |
| **P02: BitNet b1.58 (Base-3, 5w/byte)** | **CONDITIONAL PASS** | **14.1×–23.8× slower** than P10 AVX-512 | **Flash-constrained MCUs** & cold storage (19.98× vs FP32); requires TL1/TL2 LUTs on CPU |
| **P03: Mitchell Uncorrected** | **REJECT** (for general GEMM) | **55.0× slower** (AVX2) / **98.4× slower** (AVX-512) | Exact `-1/9` proof passes; `-3.85%` bias / `-11.11%` max error unfit for general DNN MAC |
| **P03: Mitchell PWL ($K=4, 16$)** | **CONDITIONAL PASS** | **624.8× slower** (AVX2) / **1,117.4× slower** (AVX-512) | **FPU-less ASIC/FPGA/MCU** multipliers only; fix violated $K=1$ analytical bound |
| **P03: LNS Q7.8 (146 B LUT)** | **REJECT** (for dot products $N \ge 128$) | **624.8× slower** (AVX2) / **1,117.4× slower** (AVX-512) | **32.48% NrmRMSE blowup at $N=512$**; use LNS strictly for **log-softmax / LSE** or FPU-less ASIC |

---

## 1. Proof Verification & Caught Mathematical / Code Flaws

### Paper 02 (`02_tropical_maxplus_and_l1_addernet.md`)

1. **Zhang et al. (ICML 2018) Tropical–ReLU Equivalence (Theorem 1):** **PASS (with omitted caveat).**
   - Induction over integer weights $A^{(\ell)} = A_+ - A_- \in \mathbb{N}^{n_\ell \times n_{\ell-1}}$ and $\sigma_t(z) = \max(z, t)$ is algebraically correct.
   - **Omitted Caveat:** The proof omits the **exponential monomial blowup** with network depth. Equivalence as a tropical rational function $F \oslash G$ does *not* provide a polynomial-size tropical circuit compilation of deep ReLU networks.

2. **$L_1$ AdderNet Variance Scaling (Section 2.2b):** **PARTIAL PASS (missing mean-shift hazard).**
   - For $Z_k = W_{ik} - X_{kj} \sim \mathcal{N}(0, \sigma_W^2 + \sigma_X^2)$, $\operatorname{Var}(-\sum_{k=1}^K |Z_k|) = K(1 - 2/\pi)(\sigma_W^2 + \sigma_X^2)$ with $1 - 2/\pi \approx 0.363380$ is **verified exact**.
   - **Caught Omission:** The paper analyzes only variance and ignores the **severe negative mean shift**:
     $$\mathbb{E}\!\left[-\sum_{k=1}^K |W_{ik} - X_{kj}|\right] = -K\sqrt{\frac{2}{\pi}(\sigma_W^2 + \sigma_X^2)} = \Theta(-K\sigma_X).$$
     Without immediate centering/BatchNorm, outputs diverge linearly toward $-\infty$ with fan-in $K$.

3. **BitNet b1.58 STE & Absmean Quantizer (Section 2.2c):** **PARTIAL PASS (minor missing constant & bias caveat).**
   - **Verified exact:**
     - Laplace$(0, b)$: $P(\widetilde{W}=0) = 1 - e^{-0.5} = 39.35\%$, $P(\pm 1) = 30.33\%$.
     - Gaussian $\mathcal{N}(0, \sigma^2)$: $\gamma/\sigma = \sqrt{2/\pi} \approx 0.797885$, $P(\widetilde{W}=0) = \operatorname{erf}(0.5\sqrt{2/\pi}/\sqrt{2}) = 31.01\%$.
   - **Caught Precision Gap:** Paper 02 claims $\gamma \approx \sigma_W\sqrt{2/\pi}$ yields variance "proportional to $K\sigma_W^2\sigma_X^2$" — true, but the exact prefactor is $\frac{2}{\pi}(1 - 0.310064) \approx \mathbf{0.4392}$, a **2.28× variance attenuation per layer** that requires RMSNorm/SubLN or a $\sim 1.51\times$ scale compensation.
   - **STE Caveat:** Item 3 claims $\operatorname{Var}[\nabla_W^{\text{STE}} \mathcal{L}] \le \operatorname{Var}[\nabla_{\widehat{W}} \mathcal{L}]$, which holds under the diagonal Jacobian approximation, but ignores **STE estimator bias** and the implicit derivative $\partial \gamma / \partial W$.

4. **Shannon Entropy & Base-3 Packing (Theorem 2):** **PASS (verified exact).**
   - $H = \log_2 3 = 1.584963$ bits/weight; $3^5 = 243 \le 256 < 729 = 3^6$; effective density $8/5 = 1.60$ bits/weight; packing efficiency $99.0602\%$; $13/256 = 5.0781\%$ unused code points.
   - Byte sizes & ratios verified exact: $N=256$ (`13,312` B, `19.69×`/`9.85×`), $N=512$ (`52,736` B, `19.88×`/`9.94×`), $N=1024$ (`209,920` B, `19.98×`/`9.99×`).

---

### Paper 03 (`03_log_domain_and_lns_mitchell_compute.md`)

1. **Mitchell's Exact $-1/9 = -11.1111\%$ Error Bound (Theorem 1):** **PASS (verified exact).**
   - Both Case 1 ($m_1 + m_2 < 1$) and Case 2 ($m_1 + m_2 \ge 1$) proofs are complete and airtight.
   - Independent $500 \times 500$ midpoint grid check: `min = -11.1111%`, `max = 0.0000%`, `mean = -3.8488%`, `RMS = 4.8420%` — matches Paper 03 to 4 decimal places.

2. **Chebyshev PWL Bounds (Theorem 2, Table 2.2):** **FAIL on stated analytical formula; empirical table matches.**
   - **Caught Analytical Error (Line 87):** Paper 03 states the worst-case relative error is bounded by $2^{2\varepsilon_{\log} + \varepsilon_{\exp}} - 1$. That conflates **linear-domain additive error** $\varepsilon_{\exp}$ (on $2^x$) with a **log-domain** error. For $K=1$, $\varepsilon_{\log} = \varepsilon_{\exp} = 0.043036$:
     - Paper 03's formula gives $2^{3 \times 0.043036} - 1 = \mathbf{9.3617\%}$ — **strictly smaller than its own reported max error `9.8025%`!** The upper bound is violated at $K=1$.
     - Correct conservative multiplicative bound: $(1 + \varepsilon_{\exp}) \cdot 2^{2\varepsilon_{\log}} - 1 = \mathbf{10.71\%}$.
   - **Caught Under-Sampled Table Max:** Independent $400 \times 400$ 2D grid verification yields:
     - $K=1$: `9.8024%` max / `3.2366%` RMS (Paper 03: `9.8025%` / `3.2416%`)
     - $K=2$: `2.8343%` max / `0.8746%` RMS (Paper 03: `2.7992%` / `0.8745%`)
     - $K=4$: `0.7741%` max / `0.2204%` RMS (Paper 03: `0.7547%` / `0.2203%`)
     - $K=8$: `0.2014%` max / `0.0559%` RMS (Paper 03: `0.1934%` / `0.0558%`)
     - $K=16$: `0.0528%` max / `0.0139%` RMS (Paper 03: `0.0522%` / `0.0140%`)
     Notice Paper 03 Section 4.1 measured `0.7654%` ($K=4$) and `0.0526%` ($K=16$) and blamed 23-bit mantissa quantization; the actual cause is that **Table 2.2 under-sampled the worst-case 2D grid max**.

3. **8-bit LNS vs. FP8 (E4M3 / E5M2) and BF16 (Theorem 3):** **PASS (verified exact).**
   - LNS8 `(1+4+3, bias 8)`: max $2^{7.875} = 234.7530$, min $2^{-8} = 3.90625\times 10^{-3}$, step $2^{0.125}-1 = 9.0508\%$, worst-case RNE $2^{1/16}-1 = \mathbf{4.4274\%}$ (uniform).
   - FP8 E4M3 half-ulp at $m=0$: $2^{-4} = 6.25\%$; FP8 E5M2: $2^{-3} = 12.50\%$; BF16: $2^{-8} = 0.3906\%$. All exact.

4. **$\Phi^-(d)$ Singularity (Section 2.4) & LUT Size:** **PASS.**
   - $\Phi^-(d) = \log_2(1 - 2^{-d}) = \log_2(d) + \log_2(\ln 2) - d/2 + O(d^2)$, derivative $\sim 1/(d\ln 2) \to +\infty$ as $d \to 0^+$.
   - Tail bound at $d=16$: $|\Phi^-(16)| = 2.2014\times 10^{-5}$, $\Phi^+(16) = 2.2014\times 10^{-5}$, $2^{-16}/\ln 2 = 2.2014\times 10^{-5}$.
   - LUT footprint: `17*2 + 13*2 + 17*2 + 13*2 + 13*2 = 146 bytes` — **verified exact**.

5. **Caught SNlang Sketch Bugs (Paper 03, lines 222–241):**
   - `lns_matmul_wave` **comments out the addition** and writes `acc = prod` (overwrites accumulator every $k$ iteration).
   - `phi_pos_q78` calls `ptr_load(fine_lut, idx)` using element index rather than byte offset (inconsistent with Paper 02's `j * 8` byte-addressed `ptr_load`).

---

## 2. Baseline Fairness & Hardware Regime Audit (CRITICAL)

Both papers compare against **weak, unblocked auto-vectorized FP32 loops** instead of Paper 10's Hong-Kung / GotoBLAS-packed FP32 microkernels measured on this **exact same VM** (`Intel Xeon Platinum 8481C`, strict IEEE `clang -O3 -march=native`):
- **Paper 10 AVX2 (`gotoblas_avx2_6x16`):** `87.03` ($N=256$), **`87.47`** ($N=512$), `83.62` ($N=1024$) GFLOP/s
- **Paper 10 AVX-512 (`gotoblas_avx512_12x32`):** `149.92` ($N=256$), **`156.44`** ($N=512$), `140.55` ($N=1024$) GFLOP/s

### 2.1 Compute-Bound CPU Matrix Multiplication (Single-Thread)

| Kernel | $N$ | Measured (GOp/s) | Paper's Self-Ref | vs. **P10 AVX2** | vs. **P10 AVX-512** |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **P02 BitNet 2-bit AVX2** | 256 | 34.07 | 36.00 (`0.95×`) | **2.55× slower** | **4.40× slower** |
| **P02 BitNet 2-bit AVX2** | 512 | 32.23 | 36.63 (`0.88×`) | **2.71× slower** | **4.85× slower** |
| **P02 BitNet 2-bit AVX2** | 1024 | 17.07 | 15.70 (`1.09×` "win"!) | **4.90× slower** | **8.23× slower** |
| **P02 Tropical $(\max,+)$** | 512 | 27.44 | 36.63 (`0.75×`) | **3.19× slower** | **5.70× slower** |
| **P02 $L_1$ AdderNet (`ijk`)** | 512 | 2.13 | 36.63 (`0.06×`) | **41.1× slower** | **73.45× slower** |
| **P03 Mitchell (uncorr.)** | 512 | 1.59 | 24.12 (`15.2×` slower) | **55.0× slower** | **98.4× slower** |
| **P03 Mitchell PWL $K=4,16$** | 512 | 0.14 | 24.12 (`172.3×` slower) | **624.8× slower** | **1,117.4× slower** |
| **P03 LNS Q7.8 (146 B LUT)** | 512 | 0.14 | 24.12 (`172.3×` slower) | **624.8× slower** | **1,117.4× slower** |

**Major Finding — Invalid "Cache-Cliff Crossover" Claim in Paper 02:**
Paper 02 Section 4.3 claims BitNet 2-bit (`17.07 GOp/s`) overtakes FP32 (`15.70 GOp/s`, `1.09×`) at $N=1024$ because FP32 spills out of the 2 MiB L2 cache. **This is purely an artifact of an unblocked `ikj` baseline.** Paper 10's GotoBLAS-packed FP32 (`M_c=192, K_c=256, N_c=512`) stays L2-resident at $N=1024$, dropping only 10% (`156.44 → 140.55 GFLOP/s`), remaining **8.23× faster** than BitNet 2-bit AVX2.

### 2.2 Three Distinct Hardware Regimes (Do NOT Conflate)

1. **Compute-Bound CPU / GPU ($B \ge 16$ / Prefill / Training):**
   - Native SIMD/Tensor Core **FMA crushes** BitNet software unpack, Tropical, AdderNet, and LNS.
   - Paper 10 AVX-512 FP32 is **4.85×–8.23× faster** than BitNet 2-bit and **1,117.4× faster** than LNS/PWL.
   - **Rule:** Never deploy LNS, AdderNet, or naive BitNet kernels for compute-bound dense GEMM on x86/ARM-SIMD/GPU.

2. **Memory-Bandwidth-Bound Batch-1 LLM Decode ($B = 1$, GEMV, AI $\approx 1$ FLOP/weight):**
   - Weight matrices are GBs in DRAM (far exceeding L2/L3 cache), so wall-clock latency is governed by **bytes fetched from DRAM**, not peak FLOP/s.
   - Here **BitNet b1.58 genuinely wins**: `16×` compression (2-bit `I2_S`) / `20×` compression (Base-3) vs FP32 (`8×` / `10×` vs FP16) lifts the memory-bandwidth roofline by **8×–10× vs FP16**.
   - Caveat: requires QAT from scratch (PTQ collapses) and TL1/TL2 or AVX2/NEON `vpsignb` unpacking kernels; naive Base-3 scalar LUT (`5.92 GOp/s`) stalls L1d ports.

3. **FPU-Less Bare-Metal MCUs (Cortex-M0+/RV32I) & Low-Power ASICs/FPGAs:**
   - No hardware FPU/FMA; software FP32 multiply costs tens of cycles and area/energy.
   - **BitNet b1.58** (8 single-cycle Thumb-16/RV32I ops, zero multiply, 16–20× Flash savings) and **Mitchell PWL $K=4/K=16$** (integer add + 146 B–class LUT) become genuinely viable.

### 2.3 Audit of Q7.8 LNS `32.48%` Error Blowup at $N=512$ (Paper 03)
- Measured NrmRMSE: `10.33%` ($N=128$) $\to$ `18.89%` ($N=256$, **`1.83×`**) $\to$ `32.48%` ($N=512$, **`1.72×`**).
- Growth rate **exceeds pure $\sqrt{N}$ random walk (`1.414×`)** per doubling of $N$.
- Independently verified cause: secant interpolation of strictly convex $\Phi^+(d)$ on $[0, 4]$ (step `0.25`) introduces a systematic positive bias of **`+0.000574` $\log_2$ units (`+0.0398%` per addition)**, max error `0.001351` (exact match to Paper 03's `0.001351`). Combined with Q7.8 floor truncation and $\Phi^-(d)$ cancellation noise, error compounds super-diffusively.
- **Conclusion:** Q7.8 LNS is **mathematically unusable** for dot products $N \ge 128$ without Chebyshev-shifted (zero-mean) $\Phi^\pm$ LUTs **and** wider Q7.16/superaccumulator accumulation.

---

## 3. Production Viability & SNlang Integration Audit

| Method | Where It Belongs in SNlang (`snc 0.3.1`) | Mandatory Deployment Rules / Preconditions |
| :--- | :--- | :--- |
| **BitNet b1.58 (`I2_S` 2-bit)** | `std.llm` decode (`B=1` GEMV) & `--freestanding` MCU inference | Gate behind `B <= 4` or DRAM-spill heuristic; use `vpsignb`/NEON kernels (NOT scalar); require QAT checkpoints |
| **BitNet b1.58 (Base-3, 5w/B)** | `--freestanding` Flash-constrained MCUs & on-disk model storage | Decompress to `I2_S` or use TL1/TL2 precomputed activation LUTs on CPU; never run naive scalar LUT in hot loop |
| **Tropical $(\max,+)$** | `std.graph` / `std.dp` (Floyd-Warshall, Viterbi, min-plus/max-plus) | Expose as algebraic semiring operator, **not** as a dense neural GEMM replacement |
| **$L_1$ AdderNet** | Exclude from SNlang stdlib | Retile to `ikj` + add mean-centering proof before any future re-evaluation |
| **Mitchell PWL ($K=4, 16$)** | `--freestanding` RV32I/Cortex-M0+ & ASIC/FPGA backends | Fix Theorem 2 analytical bound; never dispatch on AVX2/AVX-512/NEON/GPU targets |
| **LNS Q7.8** | Log-softmax / cross-entropy / `LSE_2` stability ONLY | Ban from general dot-product GEMM ($N \ge 128$) until Chebyshev $\Phi^\pm$ + Q7.16 accumulator verified |

---

## 4. Final Verdicts (Summary)

- **BitNet b1.58 (2-bit `I2_S`):** **CONDITIONAL PASS** — Deploy strictly for memory-bandwidth-bound $B=1$ LLM decode and FPU-less MCUs; **retract** Paper 02's $N=1024$ CPU crossover claim against unblocked FP32.
- **BitNet b1.58 (Base-3):** **CONDITIONAL PASS** — Deploy for cold storage and Flash-constrained MCUs only; require TL1/TL2 on CPUs.
- **Tropical $(\max,+)$:** **CONDITIONAL PASS** — Valid proof and practical for DP/shortest-path/geometry; do not sell as dense GEMM parity vs. GotoBLAS.
- **$L_1$ AdderNet:** **REJECT** — Weak `ijk` benchmark (`73.45×` slower than P10 AVX-512), missing mean-shift hazard, non-competitive accuracy/speed.
- **Mitchell Uncorrected:** **REJECT** — Exact `-1/9` proof verified, but `-3.85%` bias / `98.4×` CPU slowdown is unusable for general compute.
- **Mitchell PWL ($K=4/16$):** **CONDITIONAL PASS** — Acceptable for FPU-less MCU/ASIC/FPGA targets only; **must fix** violated $K=1$ bound in Theorem 2 and re-sample Table 2.2 on a dense grid.
- **LNS Q7.8:** **REJECT** — `32.48%` NrmRMSE blowup at $N=512$, `1,117.4×` slower than P10 AVX-512, broken SNlang sketch (`acc = prod`). Restrict to native log-domain `LSE_2` / log-softmax only.
