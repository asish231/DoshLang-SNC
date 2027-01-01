# Adversarial Peer Review: Wave-1 Papers 07 (RNS + NTT) & 09 (MADDNESS / PQ LUT GEMM)

**Reviewer Role:** Adversarial Mathematical & Systems Peer Reviewer  
**Reviewed Artifacts:**
1. `07_residue_number_system_and_ntt_compute.md` (RNS + Garner MRC + Iterative Radix-2 NTT)
2. `09_lookup_table_product_quantization_maddness.md` (MADDNESS / PQ 16-Byte SIMD LUT GEMM)
**Reference Baseline Artifact (VM-Matched):**
- `10_bare_metal_microkernel_sfc_register_blocking.md` — Host: Intel(R) Xeon(R) Platinum 8481C (Sapphire Rapids, single-threaded, strict IEEE `clang -O3 -march=native`):
  - `gotoblas_avx2_6x16` (`N=512`): **87.47 GFLOP/s** (`3.069 ms`; `N=1024`: `83.62 GFLOP/s`, `25.681 ms`)
  - `gotoblas_avx512_12x32` (`N=512`): **156.44 GFLOP/s** (`1.716 ms`; `N=1024`: `140.55 GFLOP/s`, `15.279 ms`)

---

## Executive Verdict Matrix

| Paper / Method | Verdict | Proof Integrity | Fair Speedup Summary (Single-Threaded, This VM) | Primary Deployment Scope in SNlang |
| :--- | :--- | :--- | :--- | :--- |
| **Paper 07(a): RNS + Garner MRC Matmul** | **CONDITIONAL PASS** *(Reject as x86-64 dense GEMM)* | Core theorems valid; **3 defects found** (wrong parenthetical $M_{\text{NTT}}$ product, odd-$M$ boundary bug in $\sigma_M$, unaccounted 3.2–38.3% E2E gap) | **0.29×–0.38× vs scalar INT64** (`N=512`: `2.65×`–`3.40×` slower; `N=128`: `7.65×`–`13.62×` slower); **~0.011×–0.014× vs Paper 10 AVX-512 FP32** | Narrow-ALU 8/16-bit MCUs (Cortex-M0+/AVR/RV32E), FPGA/ASIC carry-free fabrics, FHE/exact >64-bit accumulators |
| **Paper 07(b): Iterative Radix-2 NTT Convolution** | **PASS** | **Fully verified** (prime forms, primitive roots $g=3, 11$, orthogonality & cyclic convolution proofs exact) | **5.83×–90.84×** vs direct $O(N^2)$ exact modular conv (`0` mismatches; `N=4096`: `90.84×` for $p=998244353$, `61.83×` for $p=12289$) | Exact cyclic/circulant/Toeplitz convolutions, FHE/ZK/PQC polynomial arithmetic, zero-drift integer DSP |
| **Paper 09: MADDNESS / PQ LUT GEMM (`vpshufb`)** | **CONDITIONAL PASS** | Core proofs valid; **2 defects found** ($\frac{16v}{v-1} \not\approx 16v$ algebraic slip + draft note left in text; in-sample calibration bias) | vs Paper 10 AVX-512 (`156.44 GF/s`): **E2E 0.15×–0.69× (slower)**; **Prebuilt-LUT 1.16×–2.71×**; **Lookup-only 1.72×–3.53×** (`0.43×–1.24×` E2E vs AVX2 `87.47 GF/s`) | Static-weight, loss-tolerant workloads ONLY: ANN/MIPS retrieval, early-exit/classification scoring, draft verifiers — **NOT LLM generation** |

---

## 1. Adversarial Audit of Paper 07 (`07_residue_number_system_and_ntt_compute.md`)

### 1.1 Proof & Arithmetic Verification

All primary constants were independently recomputed and checked in Python:

| Claimed Quantity | Paper 07 Value | Independently Verified Value | Status |
| :--- | :--- | :--- | :--- |
| $\mathcal{M}_8 = \{251, 253, 255, 256\}$ pairwise coprime | $\{251\}, \{11\cdot 23\}, \{3\cdot 5\cdot 17\}, \{2^8\}$ | All $\binom{4}{2}=6$ pairs have $\gcd = 1$ | **VERIFIED** |
| $\mathcal{M}_8$ dynamic range $M$ | `4,145,475,840` ($\approx 2^{31.949}$) | `4,145,475,840` ($\log_2 M = 31.9489$) | **VERIFIED** |
| $\mathcal{M}_8$ signed bound $\lfloor M/2 \rfloor$ / max $K$ (INT8) | `2,072,737,920` / `126,509` | `2,072,737,920` / `126,509` ($128^2 = 16,384$) | **VERIFIED** |
| $\mathcal{M}_8$ Garner inverses | `126, 191, 51, 127, 85, 255` | `inv(251,253)=126`, `inv(251,255)=191`, `inv(251,256)=51`, `inv(253,255)=127`, `inv(253,256)=85`, `inv(255,256)=255` | **VERIFIED** |
| $\mathcal{M}_{16} = \{65521, 65519, 65497\}$ pairwise coprime | 3 distinct primes $<2^{16}$ | All three are prime; pairwise $\gcd = 1$ | **VERIFIED** |
| $\mathcal{M}_{16}$ dynamic range $M$ | `281,170,132,523,303` ($\approx 2^{47.998}$) | `281,170,132,523,303` ($\log_2 M = 47.9984$) | **VERIFIED** |
| $\mathcal{M}_{16}$ signed bound $\lfloor M/2 \rfloor$ / max $K$ (INT16) | `140,585,066,261,651` / `130,930` | `140,585,066,261,651` / `130,930` ($32768^2 = 2^{30}$) | **VERIFIED** |
| $\mathcal{M}_{16}$ Garner inverses | `32760, 62768, 20840` | `inv(65521,65519)=32760`, `inv(65521,65497)=62768`, `inv(65519,65497)=20840` | **VERIFIED** |
| **Joint NTT set $\{12289, 40961, 65537\}$ product $M$ (line 76)** | **`32,989,233,735,169`** | **`32,989,341,929,473`** (off by **`108,194,304`**) | **ERROR (Defect 1)** |
| Joint NTT set max $K$ (INT16) | `15,361` | `15,361` ($\lfloor 16,494,670,964,736 / 2^{30}\rfloor$) | **VERIFIED** |
| $p = 998244353 = 119 \cdot 2^{23} + 1$, $g = 3$ | Prime, primitive root | Prime; $\phi$ prime factors $\{2, 7, 17\}$; $3^{\phi/2}\equiv -1$, $3^{\phi/7}\equiv 779057549$, $3^{\phi/17}\equiv 337827833$ | **VERIFIED** |
| $p = 12289 = 3 \cdot 2^{12} + 1$, $g = 11$ | Prime, primitive root | Prime; $\phi$ prime factors $\{2, 3\}$; $11^{\phi/2}\equiv -1$, $11^{\phi/3}\equiv 6240$ | **VERIFIED** |
| SNlang lazy `u32` overflow guard `k_dim <= 65536` | Safe for $m \le 256$ | $65536 \times 255^2 = 4,261,478,400 < 2^{32}-1 = 4,294,967,295$ (max $k = 66,051$) | **VERIFIED** |
| $K=512$ safety margins | INT8 `247×`, INT16 `256×` | INT8 `247.09×`, INT16 `255.72×` | **VERIFIED** |

### 1.2 Caught Mathematical & Reporting Defects in Paper 07

1. **Defect 1 — Hardcoded Product Error in Joint INT16+NTT Moduli Set (line 76):**  
   The paper claims $12289 \times 40961 \times 65537 = 32{,}989{,}233{,}735{,}169$. The exact product is **`32,989,341,929,473`** — an error of **`108,194,304`**. Ironically, the paper's own Section 4 Verification Note warns about how a typo in `M16_TOTAL` (off by `2,204,544`) broke every negative output in CRT centering; the same class of bug survived in line 76.
2. **Defect 2 — Odd-$M$ Off-by-One Bug in Centered Decoding Map $\sigma_M$ (line 54):**  
   The paper correctly defines $\mathcal{S}_M = [-\lfloor M/2 \rfloor, \lceil M/2 \rceil - 1]$ (which for odd $M=2q+1$ is $[-q, q]$), but defines:
   $$\sigma_M(v) = \begin{cases} v & \text{if } v < \lfloor M/2 \rfloor, \\ v - M & \text{if } v \ge \lfloor M/2 \rfloor. \end{cases}$$
   For odd $M = 2q+1$ (including $\mathcal{M}_{16}$!), when $v = q = \lfloor M/2 \rfloor$, this map outputs $q - (2q+1) = -(q+1) \notin [-q, q]$! The condition **must** be `v < ceil(M/2)` (equivalently `v <= floor(M/2)` for odd $M$, or `v < M/2` for even $M$).
3. **Defect 3 — Unaccounted Time Gap in Table 4(a) (3.2%–38.3% of E2E runtime):**  
   `RNS Lanes Total + Garner CRT` does **not** sum to `RNS End-to-End`:
   - INT8 `N=128`: `0.79 + 1.24 = 2.03 ms` vs `3.29 ms` (**`1.26 ms` / 38.3% unaccounted**)
   - INT8 `N=256`: `15.33 + 0.88 = 16.21 ms` vs `17.16 ms` (**`0.95 ms` / 5.5% unaccounted**)
   - INT8 `N=512`: `110.64 + 7.69 = 118.33 ms` vs `124.99 ms` (**`6.66 ms` / 5.3% unaccounted**)
   - INT16 `N=128`: `1.11 + 3.15 = 4.26 ms` vs `4.36 ms` (**`0.10 ms` / 2.3% unaccounted**)
   - INT16 `N=256`: `15.92 + 2.55 = 18.47 ms` vs `19.06 ms` (**`0.59 ms` / 3.1% unaccounted**)
   - INT16 `N=512`: `149.06 + 6.05 = 155.11 ms` vs `160.27 ms` (**`5.16 ms` / 3.2% unaccounted**)  
   This gap is presumably forward modular reduction (`x mod m_l`) / packing / buffer overhead, but is never itemized or labeled in Table 4(a).
4. **Minor Rounding / Range Note (lines 265 & 271):**  
   - Line 265 states RNS is "$\sim 2.7\times\text{--}3.4\times$ slower" — true at `N=512` (`2.65×` INT8, `3.40×` INT16), but glosses over small-matrix penalties at `N=128` (`7.65×` INT8, `13.62×` INT16).
   - Line 271 reports `0.2117 / 0.0314 = 6.75×` (actually `6.74×` from rounded table entries).

### 1.3 Baseline Fairness & Domain Boundaries

- **Why RNS Matmul Lost Badly on x86-64 (`2.65×–3.40×` slower at `N=512`):**  
  1. Modern x86-64 (Sapphire Rapids) executes 64-bit integer MACs natively in hardware, and even single-threaded scalar `INT64 Ref` at `N=512` (`47.12 ms`, ~5.70 GIOP/s) is already **unoptimized** (no SIMD).
  2. Splitting one INT8/INT16 dot product into $k=4$ or $k=3$ separate modular lanes multiplies both instruction count and memory traffic by $k$, **plus** adds forward reduction and Garner MRC reconstruction overhead (3.8%–72.2%).
  3. Re-normalized against Paper 10's AVX-512 FP32 baseline on this exact VM (`1.716 ms` at `N=512`), scalar RNS is **`72.8×` slower (INT8)** and **`93.4×` slower (INT16)**. Even with 4-core ideal parallelization of the $k=4$ RNS lanes, latency per core (~27.7 ms) + MRC (7.7 ms) = ~35.4 ms still loses badly to single-core AVX-512 (`1.716 ms`) or VNNI `VPDPBUSD`.
- **Where RNS *Actually* Wins:**
  1. **8-bit / 16-bit Microcontrollers & DSPs** without wide hardware MAC units (Cortex-M0+, AVR, RISC-V RV32E), where $\bmod 256$ is `& 0xFF` and $\bmod 255$ is a byte-fold add.
  2. **Cryptographic / Exact Arithmetic & FHE** (BFV/BGV/CKKS-RNS), where coefficients span hundreds to thousands of bits beyond 64-bit hardware words.
  3. **Fault-Tolerant Redundant Arithmetic** (RRNS), by adding 1–2 redundant moduli for single-lane error detection/correction.
- **Where NTT *Actually* Wins:**  
  Exact cyclic, circulant, Toeplitz (via circulant embedding), and 1D/2D convolutions over $\mathbb{Z}_p$ ($N \ge 256$, peaking at `90.84×` at $N=4096$). Note: The direct $O(N^2)$ baseline is exact scalar modular math; against floating-point FFT (`O(N log N)`), NTT trades ~1.5–3× constant-factor overhead (modular reduction) for **zero rounding drift** and exact integer reproducibility.

---

## 2. Adversarial Audit of Paper 09 (`09_lookup_table_product_quantization_maddness.md`)

### 2.1 Proof & Arithmetic Verification

| Claimed Quantity | Paper 09 Value | Independently Verified Value | Status |
| :--- | :--- | :--- | :--- |
| MSE decomposition $\sum_c b_c^\top \Sigma_c b_c + \text{cross}$ | Exact; unbiased when $\mu_{c,k}=\mathbb{E}[a_c \mid g_c=k]$ | Algebraically exact; isotropic expectation divides by $v$ | **VERIFIED** |
| Single-subspace LUT residency | $16 \times 1\text{ B} = 16\text{ B} = 128\text{ bits}$ | Exact match to 1 `XMM` / `Q` register | **VERIFIED** |
| L1d footprint ($C_{\text{L1d}} = 48\text{ KiB}$) | $C=64$: `1,024 B` (2.08%); $C=128$: `2,048 B` (4.17%); 16-col tile $C=64$: `16 KiB` (33%) | `2.08%`, `4.17%`, `33.33%` | **VERIFIED** |
| INT16 accumulator overflow bound | $C \le \lfloor 32767/127 \rfloor = 258$ | $258 \times 127 = 32,766 \le 32,767$; $259 \times 127 = 32,893 > 32,767$ | **VERIFIED** |
| **Crossover inequality (line 115)** | **$M^* > \frac{16v}{v-1} \approx 16v$ (for large $v$)** | **FALSE:** $\lim_{v\to\infty}\frac{16v}{v-1} = \mathbf{16}$, NOT $16v$. ($v=4 \Rightarrow 21.33$; $v=8 \Rightarrow 18.29$) | **ERROR (Defect 1)** |
| Build-vs-Lookup amortization (line 120) | $W_{\text{lookup}} > W_{\text{build}} \iff M^* > 16v$ | $M C N > 16 C v N \iff M > 16v$ (`64` for $v=4$, `128` for $v=8$) | **VERIFIED** |
| Lookup throughput claim (`63.02–68.95 G-lookup-ops/s`) | Line 258 headline | Raw lookup-adds/s = **`31.51–34.52 G/s`**; `63–69` counts lookup & add as **2 ops** | **AMBIGUOUS** |
| Row 5 E2E sum (`M=1024, C=64`, Gauss.) | `4.960 ms` | `0.479 + 3.455 + 1.027 = 4.961 ms` (0.001 ms rounding) | **MINOR** |

### 2.2 Caught Defects & Methodological Flaws in Paper 09

1. **Defect 1 — False Asymptotic Simplification & Unedited Draft Prose (lines 115–116):**  
   Line 115 writes $M^* > \frac{16v}{v-1} \approx 16v$ for large $v$, which is mathematically backwards ($\frac{16v}{v-1} \to 16$ as $v \to \infty$). Line 116 then leaves unedited self-correction prose (`"Wait—let's be even more precise! The prompt states the canonical rule-of-thumb crossover M* > 16v..."`) inside a supposedly finalized paper. The true inequality $M^* > 16v$ comes from $W_{\text{lookup}} > W_{\text{build}}$ (when lookup cost dominates build cost), **not** from $W_{\text{build}} + W_{\text{lookup}} < W_{\text{dense}}$.
2. **Defect 2 — In-Sample Calibration Leakage (Section 4, line 245):**  
   The benchmark states: *"calibrated on $A$"*. Evaluating reconstruction error (`cos_sim`, `rel_RMSE`) on the **same matrix $A$** used to fit the MADDNESS split dimensions, thresholds, and centroids measures **training-set fit**, not out-of-sample generalization error. Real inference workloads will exhibit strictly worse accuracy under activation drift.
3. **Defect 3 — Missing Accuracy-Matched Hardware Baseline:**  
   Paper 09 used a **good** AVX2 FP32 baseline (`53.18–56.85 GFLOP/s`), far fairer than a naive loop. However, Sapphire Rapids supports **AVX-512 FP32 (`156.44 GFLOP/s` in Paper 10)**, **AVX-512 VNNI (`VPDPBUSD`, INT8)**, and **BF16/FP16**. Comparing a lossy 4-bit quantized lookup method only against FP32 AVX2 overstates its competitive edge on modern server CPUs.

### 2.3 Re-Normalized Speedups vs Paper 10 (AVX2 `87.47 GF/s` & AVX-512 `156.44 GF/s`)

All configurations use $K = 512, N = 512$, single-threaded on the **same Intel Xeon Platinum 8481C VM**:

| Config ($M, C, v$, Dist.) | Total FLOPs | P9 AVX2 (GF/s) | LUT eq-GF/s | E2E eq-GF/s | vs P9 AVX2 (L / E2E) | vs **P10 AVX2** `87.47` (L / E2E) | vs **P10 AVX-512** `156.44` (L / **E2E**) | **Prebuilt-LUT** vs P10 AVX-512 |
| :--- | ---: | ---: | ---: | ---: | :---: | :---: | :---: | :---: |
| `M=256, C=64, v=8` (Struct.) | 0.1342 G | 55.85 | 552.34 | 37.45 | 9.89× / 0.67× | 6.31× / **0.43×** | 3.53× / **0.24×** | **2.71×** (`0.317 ms`) |
| `M=1024, C=64, v=8` (Struct.) | 0.5369 G | 55.01 | 504.10 | 103.52 | 9.16× / 1.88× | 5.76× / **1.18×** | 3.22× / **0.66×** | **2.24×** (`1.534 ms`) |
| `M=256, C=128, v=4` (Struct.) | 0.1342 G | 56.85 | 272.25 | 24.01 | 4.79× / 0.42× | 3.11× / **0.27×** | 1.74× / **0.15×** | **1.30×** (`0.661 ms`) |
| `M=1024, C=128, v=4` (Struct.) | 0.5369 G | 55.40 | 269.38 | 69.16 | 4.86× / 1.25× | 3.08× / **0.79×** | 1.72× / **0.44×** | **1.16×** (`2.954 ms`) |
| `M=1024, C=64, v=8` (Gauss.) | 0.5369 G | 53.18 | 522.76 | 108.24 | 9.83× / 2.04× | 5.98× / **1.24×** | 3.34× / **0.69×** | **2.28×** (`1.506 ms`) |

*Key finding:* Once re-normalized against Paper 10's AVX-512 FP32 microkernel (`156.44 GFLOP/s`), **zero of the five configurations beat dense FP32 end-to-end** (`0.15×–0.69×`). However, for **prebuilt LUTs** (static weight matrix $B$, amortized across repeated queries), AVX2 `vpshufb` STILL beats AVX-512 FP32 on every configuration (**`1.16×–2.71×`**) — and AVX-512VBMI `vpermb` (64-way lookup) would push this roughly 2× higher again.

### 2.4 Accuracy Audit: `cos_sim` = `0.59–0.82`, `rel_RMSE` = `0.57–0.80`

Because centroids are conditional means, the Pythagorean projection check holds across all 5 runs ($\text{cos\_sim}^2 + \text{rel\_RMSE}^2 \approx 1.0000$):

| Config | `cos_sim` | `rel_RMSE` | $\cos^2 + \text{rel\_RMSE}^2$ | Variance Explained ($R^2 = 1 - \text{rel\_RMSE}^2$) | Unexplained Error Variance |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `M=256, C=64, v=8` (Struct.) | 0.67786 | 0.73521 | 1.00003 | **45.95%** | **54.05%** |
| `M=1024, C=64, v=8` (Struct.) | 0.66348 | 0.74823 | 1.00005 | **44.02%** | **55.98%** |
| `M=256, C=128, v=4` (Struct.) | 0.82156 | 0.57014 | 1.00002 | **67.49%** | **32.51%** |
| `M=1024, C=128, v=4` (Struct.) | 0.81579 | 0.57839 | 1.00005 | **66.55%** | **33.45%** |
| `M=1024, C=64, v=8` (Gauss.) | 0.59384 | 0.80458 | 0.99999 | **35.27%** | **64.73%** |

**Deployment Judgment on Accuracy:**
- **LLM generation / deep transformer stacks:** **REJECT.** Losing 33%–65% of output variance *per single linear layer* (even *in-sample*!) compounds catastrophically across 32–80 layers and destroys perplexity/coherence. (By contrast, standard INT4/AWQ/GPTQ weight-only quantization targets `cos_sim > 0.99`, `rel_RMSE < 0.10`.)
- **ANN / MIPS retrieval & candidate reranking:** **ACCEPT** (especially $v=4, C=128$), where relative dot-product ranking is preserved sufficiently for top-$k$ recall followed by exact rescoring.
- **Classification / early-exit gating heads:** **CONDITIONAL ACCEPT**, only if calibrated on held-out activations and accuracy-validated end-to-end (typically with QAT/fine-tuning).
- **Speculative-decoding draft models:** **CONDITIONAL ACCEPT** only when paired with an exact lossless verifier model, because draft token divergence lowers acceptance rate but cannot corrupt final output.

---

## 3. Exact SNlang Deployment Rules

1. **Paper 07(a) — RNS + Garner MRC (`CONDITIONAL PASS`):**
   - **DO NOT** enable RNS as the default dense GEMM backend on x86-64/ARM64 servers with native 64-bit MACs or SIMD.
   - **ENABLE** only when targeting: (a) `--freestanding` 8/16-bit MCUs lacking wide multipliers (`{251, 253, 255, 256}`), (b) exact >64-bit accumulators / FHE / cryptographic rings, or (c) multi-lane fault-tolerant RRNS.
   - Fix the odd-$M$ boundary condition in `sigma_M` (`v < ceil(M/2)`) and correct the joint NTT moduli product constant (`32,989,341,929,473`) before shipping in `std.matrix`.
2. **Paper 07(b) — Iterative Radix-2 NTT (`PASS`):**
   - **SHIP** in `std.matrix` / `std.dsp` for exact cyclic, circulant, Toeplitz, and 1D/2D modular convolutions with $N \ge 256$ (default primes: `998244353` for 32-bit targets, `12289` for 14/16-bit MCU targets up to $N=4096$).
3. **Paper 09 — MADDNESS / PQ LUT GEMM (`CONDITIONAL PASS`):**
   - **NEVER** advertise or auto-dispatch MADDNESS as a drop-in replacement for exact dense FP32/BF16 GEMM or LLM linear layers.
   - **REQUIRE** explicit opt-in API (`gemm_maddness_approx`) with (a) static/prebuilt LUT mode (where it beats AVX-512 FP32 by **`1.16×–2.71×`**), (b) column-major output layout (avoiding the `3.0×` row-major scatter penalty), and (c) mandatory held-out calibration + `cos_sim`/`rel_RMSE` reporting.
   - Clean up the $\frac{16v}{v-1} \approx 16v$ typo and draft prose in Section 2.4, and report `G-lookup-adds/s` alongside `G-lookup-ops/s`.
   - **Next Wave-2 gate:** Benchmark AVX-512VBMI `vpermb` (64-way) and compare against accuracy-matched INT8 VNNI (`VPDPBUSD`) and AWQ/GPTQ INT4 dequant-GEMM.
