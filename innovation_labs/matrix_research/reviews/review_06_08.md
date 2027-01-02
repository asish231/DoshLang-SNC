# Adversarial Peer Review: Wave-1 Matrix Research Papers 06 & 08

**Reviewer Role:** Publication-Grade Mathematical & Systems Peer Reviewer  
**Reviewed Artifacts:**
1. `06_subquadratic_attention_kernel_ssm.md` (*Frontier 06: Sub-Quadratic Attention & Sequence Compute*)
2. `08_low_rank_svd_lora_tensor_train.md` (*Frontier 08: Tensor-Train (TT / MPO) & Dynamic Sparse+Low-Rank Factorized Layers*)

**Reference Hardware Baseline (Read-Only):**
- `10_bare_metal_microkernel_sfc_register_blocking.md` — measured single-threaded FP32 dense GEMM on this exact VM (`Intel(R) Xeon(R) Platinum 8481C`, Sapphire Rapids, L1d = 48 KiB, L2 = 2 MiB, L3 = 105 MiB, `clang 14.0.6 -O3 -march=native`):
  - **AVX2 (`gotoblas_avx2_6x16`):** **`87.47 GFLOP/s`** at $N=512$ (`83.62 GFLOP/s` at $N=1024$)
  - **AVX-512 (`gotoblas_avx512_12x32`):** **`156.44 GFLOP/s`** at $N=512$ (`140.55 GFLOP/s` at $N=1024$)

**Review Date:** 2027-01-01  
**Integrity Note:** Neither source paper was modified. All quantitative checks were re-computed independently from the papers' stated shapes, FLOP formulas, and measured timings.

---

## Executive Summary of Verdicts

| Paper | Method / Component | Verdict | Primary Reason |
| :--- | :--- | :--- | :--- |
| **06** | Performer PRF (Kernel Linear Attention) | **CONDITIONAL PASS** | Proofs of unbiasedness and variance are exact for the *unnormalized* kernel, **not** the ratio-normalized softmax. Benchmark tests only a benign dot product ($q^Tk = -0.168$). Exponential variance explosion for sharp peaks ($q^Tk \gg 1$) restricts deployment. |
| **06** | State-Space Duality (SSD / Mamba-2) | **PASS** *(with AVX-512 rewrite condition)* | Theorems 3 & 4 are mathematically exact (`2.98e-07` error). Single-threaded CPU slowdown vs `RecSSM` (`31.47 ms` vs `24.50 ms` at $L=4096$) is purely a microkernel/FLOP-ratio artifact (`3.2–4.3 GF/s` vs `156.44 GF/s` AVX-512). |
| **06** | Hilbert-SFC Block-Sparse Attention | **REJECT** *(current form)* | **Proof bug** in Theorem 5 ($2\sqrt{n+3} \not\le 2\sqrt{n}$ for any $n \ge 1$). **Zero empirical benchmarks.** Catastrophic curse of dimensionality / JL projection distortion at head dim $d=64$. |
| **08** | Pure Low-Rank (`UV^T`, LoRA/SVD) | **PASS** *(with rank/layer rules)* | Theorems 1, 2 (minor Step-3 wording gap), FLOP break-even, and fused fwd/bwd equations are exact. At $N=1024, B=32, r=32$, `Pure LR` (`0.120 ms`) beats tuned AVX-512 dense (`0.429–0.477 ms`) by **`3.58×–3.98×`**. |
| **08** | Low-Rank + CSR Sparse Residual (`LR+S`) | **CONDITIONAL PASS** *(overclaimed speedup)* | **Severe baseline-fairness flaw:** dense baseline ran at **`2.44 GFLOP/s`** (`27.50 ms` at $N=1024, B=32$), inflating headline **`47.70×`** (`r=16`) into **`0.74×–0.83×`** (**slower than AVX-512!**). Unvectorized `0.49%` CSR residual eats **~84%** of runtime. |
| **08** | 4-Core `TT-MPO` (Unfused CPU Sweep) | **REJECT** *(for CPU latency)* / **CONDITIONAL** *(storage only)* | Compression math (`48.19×`–`123.19×`) is real, but unfused CPU latency (`44.17–386.07 ms` at $N=1024$) is **`0.001×–0.010×`** of tuned AVX-512 dense GEMM due to strided loops and intermediate tensor L2 overflow. |

---

## Part 1: Audit of Paper 06 (`06_subquadratic_attention_kernel_ssm.md`)

### 1.1 Proof Verification

#### A. Performer PRF Unbiasedness (Theorem 1) — **PASS**
- Claim: For $\omega_1,\dots,\omega_m \stackrel{\text{i.i.d.}}{\sim} \mathcal{N}(0, I_d)$ and $\phi_f(x) = m^{-1/2}\exp(\omega_f^T x - \|x\|_2^2/2)$, $\mathbb{E}[\phi(q)^T\phi(k)] = \exp(q^T k)$.
- Audit: Using the standard Gaussian MGF $\mathbb{E}[e^{\omega^T u}] = \exp(\frac{1}{2}\|u\|_2^2)$ with $u = q+k$ gives $\exp(-\frac{1}{2}(\|q\|_2^2 + \|k\|_2^2) + \frac{1}{2}(\|q\|_2^2 + 2q^Tk + \|k\|_2^2)) = \exp(q^Tk)$. **Exact.**
- **Critical adversarial caveat (omitted from Theorem 1):** Theorem 1 proves unbiasedness of the *unnormalized kernel* $\widehat{K}_m(q,k)$, **not** of the row-normalized causal attention output
  $$y_i = \frac{\sum_{j=1}^i \widehat{K}_m(q_i, k_j) v_j}{\sum_{j=1}^i \widehat{K}_m(q_i, k_j)}.$$
  Because $\mathbb{E}[A/B] \neq \mathbb{E}[A]/\mathbb{E}[B]$, normalized Performer attention is **biased** for finite $m$ (ratio/Jensen bias), and the variance of the denominator can cause numerical instability when positive random features under-sample the dominant key.

#### B. Performer PRF Closed-Form Variance (Theorem 2) — **PASS (with adversarial regime caveat)**
- Claim: $\operatorname{Var}(\widehat{K}_m(q,k)) = \frac{1}{m}\exp(2q^T k)\big(\exp(\|q+k\|_2^2) - 1\big) = \frac{1}{m}\big(\exp(\|q\|_2^2+\|k\|_2^2+4q^Tk) - \exp(2q^Tk)\big)$.
- Audit: $Z_f = \exp(\omega_f^T(q+k) - \frac{1}{2}(\|q\|_2^2+\|k\|_2^2))$. Applying the MGF with $u = 2(q+k)$ yields $\frac{1}{2}\|2(q+k)\|_2^2 = 2\|q+k\|_2^2$, so $\mathbb{E}[Z_1^2] = \exp(2\|q+k\|_2^2 - \|q\|_2^2 - \|k\|_2^2) = \exp(\|q\|_2^2+\|k\|_2^2+4q^Tk)$. Subtracting $\mathbb{E}[Z_1]^2 = \exp(2q^Tk)$ and dividing by $m$ gives the exact claimed identity. **Algebraically verified.**
- Independent check against Table 4.1 (`target = 0.845205`, $q^Tk = -0.168176$):
  - $m=64$: $\text{th\_std}\cdot\sqrt{m} = 2.370184$, implied $\|q+k\|_2^2 = 2.181991$.
  - $m=256$: $\text{th\_std}\cdot\sqrt{m} = 2.370192$, implied $\|q+k\|_2^2 = 2.181997$.
  - $m=1024$: $\text{th\_std}\cdot\sqrt{m} = 2.370176$, implied $\|q+k\|_2^2 = 2.181985$.
  - Numbers in Table 4.1 are self-consistent and exact.
- **Adversarial weakness:** Testing only $q^T k = -0.168$ hides the exponential catastrophe. For sharp attention logits ($q^T k > 0$), by Cauchy–Schwarz $\|q+k\|_2^2 = \|q\|_2^2 + \|k\|_2^2 + 2q^T k \ge 4 q^T k$. At a routine Transformer peak $q^T k = 6$, $\exp(\|q+k\|_2^2) \ge e^{24} \approx 2.65 \times 10^{10}$, so achieving relative std $\le 0.1$ would require **$m \ge 2.65 \times 10^{12}$** random features!

#### C. SSD 1-Semiseparable Matrix Equivalence (Theorem 3) — **PASS**
- Audit: Unrolling $H_t = a_t H_{t-1} + x_t B_t^T$ from $H_{-1}=0$ gives $H_i = \sum_{j=0}^i (\prod_{s=j+1}^i a_s) x_j B_j^T$. Multiplying by $C_i$ yields $y_i = \sum_{j=0}^i M_{i,j}(C_i^T B_j) x_j = [(M \odot (CB^T))X]_i$. Empty product $\prod_{s=i+1}^i a_s = 1$ handles the diagonal cleanly. **Exact.**

#### D. Chunkwise 4-Step Decomposition (Theorem 4) — **PASS (with IEEE-754 safety note)**
- Audit: Splitting the sum at chunk boundary $t_0$ cleanly decomposes into $Y_{\text{diag}}^{(c)} = G^{(c)} X^{(c)}$, chunk state $S^{(c)} = \sum_{j=0}^{Q_c-1}\exp(g_{\text{last}}^{(c)} - g_j^{(c)}) x_j^{(c)} (B_j^{(c)})^T$, inter-chunk recurrence $H^{(c)} = \exp(g_{\text{last}}^{(c)}) H^{(c-1)} + S^{(c)}$, and $Y_{\text{off}}^{(c)}[i] = \exp(g_i^{(c)}) H_{\text{in}}^{(c)} C_i^{(c)}$. **Exact.**
- **Numerical safety caveat:** For $a_t \in (0,1)$, $\log a_t < 0$, so for causal indices $i \ge j$, $g_i^{(c)} - g_j^{(c)} \le 0$ and $\exp(\cdot) \in (0,1]$ (safe). However, if an implementation computes `expf(g_i - g_j)` unconditionally before multiplying by the causal mask $\mathbf{1}_{i \ge j}$, upper-triangular entries ($i < j$) have $g_i - g_j > 0$, which can overflow to `+Inf` and yield `Inf * 0.0f = NaN` in IEEE 754. Production SNlang kernels **must** clamp or branch on `i >= j`.

#### E. Hilbert Hölder Continuity Bound (Theorem 5) — **FAIL (Algebra Error in Proof)**
- Paper 06 claims (line 125):
  $$\|P(h_1) - P(h_2)\|_2 \le 2\sqrt{n}\, |h_1 - h_2|^{1/n}.$$
- The proof in lines 129–133 actually derives:
  $$\|P(h_1) - P(h_2)\|_2 \le \sqrt{n+3}\cdot 2^\ell < 2\sqrt{n+3}\, |h_1 - h_2|^{1/n}.$$
- **Flaw caught (line 135):** The paper asserts *"For $n \ge 3$, $\sqrt{n+3} \le 2\sqrt{n}$; for $n = 2$, tightening the two-square diameter yields $\|P(h_1) - P(h_2)\|_2 \le \sqrt{5} \cdot 2^\ell$."* This is a **textbook factor-of-2 drop**:
  - $\sqrt{n+3} \le 2\sqrt{n}$ is true (it gives $2\sqrt{n+3} \le \mathbf{4}\sqrt{n}$, **not** $2\sqrt{n}$!).
  - Direct numerical check of $2\sqrt{n+3}$ vs. the claimed $2\sqrt{n}$:

| Dimension $n$ | Derived $2\sqrt{n+3}$ | Claimed $2\sqrt{n}$ | Ratio (Violation) |
| ---: | ---: | ---: | ---: |
| 2 | `4.4721` | `2.8284` | `1.58×` (violates claim) |
| 3 | `4.8990` | `3.4641` | `1.41×` (violates claim) |
| 4 | `5.2915` | `4.0000` | `1.32×` (violates claim) |
| 8 | `6.6332` | `5.6569` | `1.17×` (violates claim) |

- For $n=2$, $\sqrt{5}\cdot 2^\ell$ is **literally** $\sqrt{n+3}\cdot 2^\ell$ evaluated at $n=2$ (the diagonal of a $2\times 1$ pair of adjacent squares), **not** a tightening! While the continuous 2D Hilbert curve does satisfy $\|P(t_1)-P(t_2)\|_2 \le \sqrt{6}|t_1-t_2|^{1/2} \approx 2.449|t_1-t_2|^{1/2}$ (Gotsman & Lindenbaum 1996), the proof given in Section 2.4 **does not prove** the stated $2\sqrt{n}$ constant for any $n$.

---

### 1.2 Baseline Fairness & Bottleneck Audit (Paper 06)

#### A. Why Chunkwise SSD (`31.474 ms`) Was 28.5% Slower Than Recurrent SSM (`24.498 ms`) Single-Threaded at $L=4096$
For $L=4096, d=64, N=64, Q_c=64$ ($K = L/Q_c = 64$ chunks):
- **`RecSSM` FLOPs:** $L \cdot (3dN + 2dN) = 4096 \times 5 \times 64 \times 64 = \mathbf{0.0839\text{ GFLOP}}$. At `24.498 ms`, effective throughput = **`3.42 GFLOP/s`**.
- **`Chunkwise SSD` FLOPs:**
  - Step 1 (Intra-chunk $CB^T$, $G X$): $K(2Q_c^2 N + 2Q_c^2 d) = 0.0671\text{ GFLOP}$ (full) or $0.0336\text{ GFLOP}$ (causal triangle only).
  - Step 2 (Chunk state $S^{(c)}$): $K(2Q_c d N) = 0.0336\text{ GFLOP}$.
  - Step 3 (Inter-chunk $H^{(c)}$): $K(2dN) = 0.0005\text{ GFLOP}$.
  - Step 4 ($Y_{\text{off}}$): $K(2Q_c d N) = 0.0336\text{ GFLOP}$.
  - **Total:** **`0.1347 GFLOP`** (full $G$) / **`0.1012 GFLOP`** (causal $G$) — **`1.21×–1.61×` more FLOPs than `RecSSM`**.
  - At `31.474 ms`, SSD achieved only **`4.28 GFLOP/s`** (full) / **`3.21 GFLOP/s`** (causal).
- **Two exact root causes:**
  1. **Arithmetic overhead:** SSD intentionally trades **21%–61% extra FLOPs** plus $O(L Q_c)$ `expf()` evaluations inside Step 1 (`131K–262K` transcendental calls at $L=4096$) to turn an $L$-step sequential recurrence into $64\times 64\times 64$ matmuls.
  2. **Scalar / un-blocked matmul implementation:** Running at **`3.2–4.3 GFLOP/s`** leaves **`97%` of this VM's measured single-threaded AVX-512 peak (`156.44 GFLOP/s`)** on the table!

#### B. Projected Speed with Paper 10's Tuned Microkernels ($L=4096, d=N=Q_c=64$)

| Method | FLOPs (G) | Paper 06 Measured (ms) | Measured GF/s | Ideal AVX2 `87.47 GF/s` (ms) | Ideal AVX-512 `156.44 GF/s` (ms) | Notes |
| :--- | ---: | ---: | ---: | ---: | ---: | :--- |
| Exact Softmax (causal) | `2.1475` | `559.422` | `3.84` | `24.55` | **`13.73`** | Compute floor; real time higher due to `expf` & 64 MB score matrix bandwidth |
| Recurrent SSM (`RecSSM`) | `0.0839` | `24.498` | `3.42` | *Cannot saturate* | *Cannot saturate* | Rank-1 outer product + $L=4096$ serial depth; stays latency/BW-bound (~`5–15 GF/s`, `~5.6–16.8 ms`) |
| **Chunkwise SSD (causal $G$)** | `0.1012` | `31.474` | `3.21` | `1.16` | **`0.65`** | True $64\times 64\times 64$ GEMMs + `wave` parallelism over 64 chunks; realistic w/ `expf`: `~1.0–2.0 ms` |
| Chunkwise SSD (full $G$) | `0.1347` | `31.474` | `4.28` | `1.54` | **`0.86`** | ~`1.3×` slower than causal $G$ |

- **Key takeaway:** Once backed by Paper 10's AVX-512 microkernel, **Chunkwise SSD flips from 28% slower than `RecSSM` to roughly `5×–15×` faster than `RecSSM`** (and **`7×–14×` faster than tuned AVX-512 Exact Softmax** at $L=4096$!). Conversely, the paper's current `17.77×` Exact/SSD headline was artificially inflated by comparing an un-blocked `3.84 GF/s` Exact Softmax (`559.4 ms`!) against an un-blocked `4.28 GF/s` SSD.

#### C. Recall / Copying Tradeoff & Hilbert Routing Overhead at $d=64$
- **Recall/copying tradeoff (correctly identified in Section 2.5):** A fixed-size state $H_t \in \mathbb{R}^{d\times N}$ ($64\times 64$ FP32 = 16 KB = 131,072 bits) cannot losslessly encode $L \gg dN$ arbitrary independent KV pairs. Production models **must** interleave 15–30% exact softmax layers.
- **Hilbert block-sparse routing at $d=64$ (CRITICAL blind spot):** Paper 06 only analyzes 2D/3D Hilbert curves (`hilbert`/`hilbert3`). At Transformer head dimension $d=64$, there is an unresolved dilemma:
  - *Project $64\text{D} \to 2\text{D}/3\text{D}$:* Extreme dimensional collapse destroys angular/inner-product locality (high false-negative rate on attention spikes, defeating the point of "exact" block-sparse retrieval).
  - *Use $64\text{D}$ Hilbert directly:* The Hölder exponent $1/64$ flattens locality completely, and `BIGMIN` range queries must traverse exponentially many ($O(2^d)$) sub-orthant gaps intersecting a query box.
  - **Missing evidence:** Paper 06 Section 4 includes **zero benchmarks** (recall@k, routing latency, or end-to-end throughput) for Hilbert block-sparse attention.

---

## Part 2: Audit of Paper 08 (`08_low_rank_svd_lora_tensor_train.md`)

### 2.1 Proof Verification

#### A. Eckart–Young–Mirsky Optimality (Theorem 1) — **PASS (minor citation note)**
- Spectral norm proof: Rank-nullity gives $\dim(\ker(A)) \ge N-r$; intersecting with $\mathcal{V}_{r+1}$ ($\dim = r+1$) forces a unit vector $x$ with $\|(W-A)x\|_2 = \|Wx\|_2 \ge \sigma_{r+1}$. **Exact.**
- Frobenius norm proof: Applying $\sigma_{i+r}(W) \le \sigma_i(W-A)$ and summing squares yields $\|W-A\|_F^2 \ge \sum_{k=r+1}^p \sigma_k^2$. **Exact.** *(Minor style note: citing the inequality as "Eckart–Young–Mirsky / Weyl singular value perturbation inequality" inside the proof of Eckart–Young–Mirsky is mildly circular; attribute it to the Courant–Fischer / Mirsky singular-value Weyl inequality instead.)*

#### B. Oseledets' TT-SVD $\sqrt{d-1}$ Induction Proof (Theorem 2) — **PASS (minor Step-3 gap)**
- Orthogonality $U_1^T E_1 = 0$ kills the Frobenius cross term, and orthonormal columns preserve $\|U_1(B_1-\widehat{B}_1)\|_F = \|B_1-\widehat{B}_1\|_F$, yielding $\|\mathcal{W}-\mathcal{W}_{\text{TT}}\|_F \le \sqrt{\sum_{k=1}^{d-1}\epsilon_k^2}$ by induction. **Exact.**
- **Minor rigor gap (line 76):** The proof asserts $\epsilon_k \le \epsilon_{\text{best}}$ because "orthogonal projection onto the left singular factors $U_1,\dots,U_{k-1}$ is non-expansive in Frobenius norm." While true, a publication-grade proof must explicitly note **both** properties: (1) left-multiplication by a matrix with orthonormal columns preserves Frobenius norm contraction ($\|Q^T X\|_F \le \|X\|_F$), and (2) it **cannot increase rank**, so the projected unfolding of $\mathcal{W}_{\text{best}}$ still has rank $\le r_k$.

#### C. FLOP & Memory-Bandwidth Break-Even (Section 2.3) — **PASS**
- $2Br(M+N) < 2BMN \iff r^* < \frac{MN}{M+N}$ ($= N/2$ for $M=N$). With sparse residual density $\rho = \text{nnz}(S)/(MN)$, $r^*_{\text{LRS}} < \frac{N}{2}(1-\rho)$. **Exact.**
- Compression ratios in Table 4.2 and TT-MPO parameter counts in Table 4.3 independently checked (e.g., $N=1024$: `LR+S` $r=16 \to 23.81\times$; TT-MPO $r=16 \to 21,760$ params, $48.19\times$; $r=32 \to 76,032$ params, $13.79\times$). **Exact.**

#### D. Fused Forward & Backward Equations (Section 2.4) — **PASS (with 1 SNlang pointer-width warning)**
- Forward: $Z = XV \in \mathbb{R}^{B\times r}$, $Y = ZU^T + XS^T \in \mathbb{R}^{B\times M}$.
- Backward ($G = \partial\mathcal{L}/\partial Y \in \mathbb{R}^{B\times M}$): $\nabla_U \mathcal{L} = G^T Z$, $G_Z = GU$, $\nabla_V \mathcal{L} = X^T G_Z$, $\nabla_X \mathcal{L} = G_Z V^T + GS$, $(\nabla_S \mathcal{L})_{ij} = (G^T X)_{ij}$ for $(i,j)\in\Omega$ (SDDMM). All dimensions, transposes, and FLOP counts are **exact**.
- **SNlang code audit (lines 167, 221–222):** `ptr_load(col_idx, p * 4)` reads at 4-byte offsets for `int32` CSR indices. If SNlang's `ptr_load` returns a 64-bit `int` (standard `snc` `int` is `int64_t`), this causes overlapping 8-byte loads and an out-of-bounds read at the last element; it must use a 32-bit `ptr_load_i32` intrinsic.

---

### 2.2 Baseline Fairness & Bottleneck Audit (Paper 08) — **CRITICAL FINDING**

Paper 08's dense baseline is **unacceptably weak** (`clang` scalar/auto-vec loop, NOT a tuned microkernel):
- $N=512, B=32$ (`16.78 MFLOP`): `4.688 ms` = **`3.58 GFLOP/s`**
- $N=1024, B=32$ (`67.11 MFLOP`): `27.498 ms` = **`2.44 GFLOP/s`**
- $N=2048, B=32$ (`268.44 MFLOP`): `129.974 ms` = **`2.07 GFLOP/s`**

Compared to Paper 10's measured single-threaded baselines on this **exact same VM** (`87.47 GF/s` AVX2; **`140.55–156.44 GF/s`** AVX-512), Paper 08's dense baseline is **`57×–76×` slower than AVX-512** and **`35×–42×` slower than AVX2**!

*(Compute-vs-bandwidth check at $N=1024, B=32$:* Dense weights are $4.00\text{ MiB}$ FP32, which fits inside L3 (`105 MiB`). Arithmetic intensity is $67.11\text{ MFLOP} / (4.25\text{ MiB}) \approx 15.06\text{ FLOPs/byte}$. At 30–50 GB/s DRAM bandwidth, the BW floor is only `0.089–0.149 ms`. Therefore, the workload is **compute-bound** at **`0.429–0.477 ms`** on tuned AVX-512, or **`0.767–0.802 ms`** on AVX2.)

#### Re-Normalized Speedup Table (Paper 08 vs. Fair Tuned Baselines from Paper 10)

| $N$ | $r$ | Paper 08 Dense (ms) | Tuned AVX2 `87.47 GF/s` (ms) | Tuned AVX-512 `140.55 / 156.44 GF/s` (ms) | `LR+S` (ms) | Paper 08 Claimed Spd | **Fair Spd vs AVX2** | **Fair Spd vs AVX-512 (156.44 / 140.55)** | `TT-MPO` (ms) | **TT Fair Spd vs AVX-512** |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 512 | 16 | 4.688 | 0.192 | `0.107 / 0.119` | 0.259 | 18.13× | **0.74×** | **0.41× / 0.46×** | 21.929 | `0.0049×` |
| 512 | 32 | 4.688 | 0.192 | `0.107 / 0.119` | 0.325 | 14.41× | **0.59×** | **0.33× / 0.37×** | 33.980 | `0.0032×` |
| 512 | 64 | 4.688 | 0.192 | `0.107 / 0.119` | 0.718 | 6.53× | **0.27×** | **0.15× / 0.17×** | 76.917 | `0.0014×` |
| 512 | 128 | 4.688 | 0.192 | `0.107 / 0.119` | 3.320 | 1.41× | **0.06×** | **0.03× / 0.04×** | 182.688 | `0.0006×` |
| **1024** | **16** | **27.498** | **0.767** | **`0.429 / 0.477`** | **0.577** | **47.70×** | **1.33×** | **0.74× / 0.83×** | **44.174** | **`0.0097×`** |
| **1024** | **32** | **27.498** | **0.767** | **`0.429 / 0.477`** | **0.745** | **36.91×** | **1.03×** | **0.58× / 0.64×** | **55.853** | **`0.0077×`** |
| **1024** | **64** | **27.498** | **0.767** | **`0.429 / 0.477`** | **1.543** | **17.82×** | **0.50×** | **0.28× / 0.31×** | **128.223** | **`0.0033×`** |
| **1024** | **128** | **27.498** | **0.767** | **`0.429 / 0.477`** | **3.253** | **8.45×** | **0.24×** | **0.13× / 0.15×** | **386.065** | **`0.0011×`** |
| 2048 | 16 | 129.974 | 3.069 | `1.716 / 1.910` | 1.439 | 90.32× | **2.13×** | **1.19× / 1.33×** | 139.372 | `0.0123×` |
| 2048 | 32 | 129.974 | 3.069 | `1.716 / 1.910` | 2.026 | 64.15× | **1.51×** | **0.85× / 0.94×** | 220.551 | `0.0078×` |
| 2048 | 64 | 129.974 | 3.069 | `1.716 / 1.910` | 4.793 | 27.12× | **0.64×** | **0.36× / 0.40×** | 334.721 | `0.0051×` |
| 2048 | 128 | 129.974 | 3.069 | `1.716 / 1.910` | 7.089 | 18.33× | **0.43×** | **0.24× / 0.27×** | 730.343 | `0.0023×` |

#### Three Devastating Empirical Findings on Paper 08
1. **`LR+S` loses to tuned AVX-512 dense GEMM almost everywhere:** At $N=1024, B=32$, **every single rank** $r \in \{16, 32, 64, 128\}$ is slower than tuned AVX-512 (`0.13×–0.83×`). The headline **`47.70×`** speedup at $r=16$ collapses to **`0.74×–0.83×`** — a **net slowdown**! Even at $N=2048, r=16$, the claimed **`90.32×`** collapses to just **`1.19×–1.33×`**.
2. **The 0.49% CSR outlier residual dominates runtime:** At $N=1024, r=32$, `Pure LR` takes **`0.120 ms`** (`3.58×–3.98×` *faster* than tuned AVX-512!), whereas adding just `5,120` CSR nonzeros (`0.488%` density) balloons runtime to **`0.745 ms`** — **83.9% of `LR+S` wall-clock time** is burned on indirect CSR gathers! Furthermore, `Pure LR` at $r=16$ (`0.295 ms`) was **2.46× slower** than $r=32$ (`0.120 ms`) despite having half the FLOPs, proving the $r=16$ loop failed to auto-vectorize cleanly.
3. **Why unfused 4-core TT-MPO was `0.03×–0.93×` even vs naive dense (`0.001×–0.012×` vs AVX-512):**
   - **Intermediate tensor L2 cache blowup:** At $N=1024, r=128$, the ping-pong buffer $B \cdot N \cdot r_k \cdot 4 = 32 \times 1024 \times 128 \times 4 = \mathbf{16\text{ MiB}}$ overflows this CPU's `2 MiB` L2 cache by **`8×`**, forcing DRAM round-trips between cores.
   - **Strided inner loops & index arithmetic:** Without fused mode-contraction GEMMs (explicit `transpose` + `SGEMM` via Paper 10's microkernel), the compiler emits scalar strided loads running at **`< 0.5 GFLOP/s`**.

---

## Part 3: Final Verdicts & SNlang Deployment Rules

### Paper 06 (`std.attention` / Sequence Layers)
1. **SSD / Mamba-2 — `PASS` (Deployment Rule):**
   - Deploy **Chunkwise SSD** as the primary $O(L)$ sequence layer (70–85% of layers) **only after** replacing the scalar inner loops in Steps 1, 2, and 4 with Paper 10's AVX-512/AVX2 microkernels (`Q_c = 64` or `128`, exact `i >= j` branch/masking before `expf()` to prevent `Inf * 0 = NaN`).
   - Run `RecSSM` **only** for autoregressive single-token decode ($L_{\text{step}}=1$).
2. **Performer PRF — `CONDITIONAL PASS` (Deployment Rule):**
   - Do **not** use as a drop-in replacement for sharp causal softmax attention. Restrict to low-temperature / smooth cross-attention or non-retrieval layers where $q^T k$ is explicitly clamped/scaled by $d^{-1/4}$ and orthogonal random features (ORF) are enforced.
3. **Hilbert-SFC Block-Sparse Attention — `REJECT` (Deployment Rule):**
   - **Block merge into `std.attention`** until: (a) Theorem 5's Hölder constant is corrected to $2\sqrt{n+3}$ (or cites Gotsman–Lindenbaum for continuous 2D $\sqrt{6}$), and (b) empirical recall@k, routing latency, and end-to-end speedup benchmarks are produced for $d=64$ (comparing random-projection/PCA-2D Hilbert vs. LSH vs. exact block-sparse FlashAttention).

### Paper 08 (`std.nn.linear` / Compressed Layers)
1. **Pure Low-Rank (`UV^T`, LoRA/SVD) — `PASS` (Deployment Rule):**
   - Deploy using Paper 10's AVX-512/AVX2 microkernel for both `Z = XV` and `Y = ZU^T`. Enforce compile-time `requires(r <= N / 4)` for wall-clock speedups (and `r >= 32` or explicit padded SIMD tiles to avoid the $r=16$ auto-vectorization cliff). Keep token embeddings, LM heads, and early pretraining steps full-rank.
2. **Low-Rank + CSR Sparse Residual (`LR+S`) — `CONDITIONAL PASS` (Deployment Rule):**
   - **Do NOT claim `47×–90×` speedups** over dense GEMM; re-baseline all benchmarks against Paper 10's `140–156 GF/s` AVX-512 microkernel.
   - Only enable `S` for latency-critical CPU inference if converted from scalar CSR to **SIMD-friendly blocked format (ELLPACK / BCSR / 2:4 structured sparsity)**; otherwise, use `LR+S` strictly for **bandwidth-bound small-batch ($B \le 4$) decode** or memory-capacity reduction. Fix `ptr_load` width to `int32`.
3. **4-Core `TT-MPO` — `REJECT` for CPU Latency / `CONDITIONAL PASS` for Storage Compression (Deployment Rule):**
   - **Reject unfused TT-MPO** for general CPU inference (`0.001×–0.012×` vs AVX-512). Allow **only** for extreme edge/embedding storage constraints (`48×–123×` compression) when paired with fused mode-contraction GEMM kernels and explicit intermediate-tensor bounds checking to stay inside L2 cache.
