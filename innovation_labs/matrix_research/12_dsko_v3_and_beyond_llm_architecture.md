# 12 — DSKO-v3 & Beyond-LLM Architecture: Ruthless Engineering Audit, Dynamic Spectral Plasticity & Zero-Matrix Roadmap

> **Series:** Beyond-GEMM AI & Core Compute Research Program — Paper 12  
> **Status:** Architectural Innovation Paper & Engineering Audit (No code modified)  
> **Hardware Anchor:** `Intel(R) Xeon(R) Platinum 8481C` (Sapphire Rapids, 2 vCPUs, 48 KiB L1d, 2 MiB L2, 105 MiB L3, AVX2 + AVX-512F), `clang 14.0.6 -O3 -march=native` strict IEEE FP64  
> **Audited Codebase:** `packages/dsko/dsko.sn` (`559` lines, `snc 0.3.1`), Paper 11 (`11_dsko_zero_matrix_spectral_kolmogorov_network.md`), and Peer Review 11 (`reviews/review_11_dsko.md`)  
> **Paper 11 Empirical Anchor (DSKO-v2, Fair Non-Walsh Benchmarks):**  
> - **Task 1 (Random-Rotated Regression, $N=64$):** DSKO-v2 `0.20851` MSE *(ep 10 best `0.17153`)* / `1,409` params vs. Dense MLP `0.14112` MSE / `8,385` params (`5.95×` more params).  
> - **Task 2 (Random-Rotated 4-Class, $N=256$):** DSKO-v2 `39.65%` *(ep 10 peak `43.36%`)* / `6,404` params vs. Dense MLP `51.56%` / `66,820` params (`10.43×` more params).  
> - **Task 3 (Next-Token Mini-LM, $N=64$, $V=16$, $T=8$):** DSKO-v2 **`97.07%` / `0.1165` CE** (`1,344` block params, `2,384` total) vs. Dense MLP `94.53%` / `0.2216` CE (`8,320` block params, `9,360` total) — **`6.19×` fewer block params, `1.90×` lower CE**.  
> - **DSKO-v2 Layer Footprint ($N=4096, K=4$, FP64):** $N(K+3) = 28{,}672$ params (`224.00 KiB`, **`10.94%` of 2 MiB L2**), $2N\log_2 N + N(5K+6) = 204{,}800$ algebraic FLOPs + $N$ `tanh` calls + 1 `sqrt`/div.

---

## 1. Executive Verdict Table — Ruthless Engineering Audit of DSKO-v2

Every proposed addition to `packages/dsko/dsko.sn` is judged strictly against **current empirical bottlenecks**, **2-vCPU Xeon 8481C hardware reality**, and **actual lines of code in `dsko.sn`**.

| Component | Current Status in `dsko.sn` | Classification | Quantitative Threshold / Trigger | Key Justification |
| :--- | :--- | :---: | :--- | :--- |
| **O(1) Adam Bias-Correction Fix** *(bonus defect found in audit)* | **Bug (`dsko.sn:529-536`):** loops `while (ti < net.adam_t)` every step ($O(t)$!) | **REQUIRED NOW** | Any run with $> 100$ steps | At $t = 100{,}000$ steps, the current loop wastes $10^{10}$ total FP64 multiplies (`~20 s` pure dead overhead). Replace with incremental `b1_pow *= b1; b2_pow *= b2`. |
| **Weight Serialization / Checkpointing** | **Missing.** No save/load for `DskoLayer` or `DskoNet`. | **REQUIRED NOW** | Any training run $> 1$ min or any model deployed to inference | DSKO-v2 is tiny (`18.62 KB` at Task 3; `224 KiB`/layer at $N=4096$). A raw binary/IEEE-FP64 dump + header (`magic, version, dim, num_layers, degree, seed, adam_t`) is `< 80` lines of SNlang and unlocks reproducible evaluation and early stopping (best-epoch restore). |
| **Mini-Batch Gradient Accumulation + Cross-Entropy Loss** | **Missing.** `dsko_net_train_step_adam` is hardcoded to `batch_size = 1` MSE (`dsko.sn:492`). | **REQUIRED NOW** | Needed for any real task (especially Task 3 LM & classification) | Paper 11 benchmarks used `batch_size = 32` in C, but `dsko.sn` cannot run them natively. Without batching + CE loss, SNlang users cannot even reproduce Task 3. |
| **AdamW Decoupled Weight Decay** | **Missing.** Pure Adam (`dsko.sn:415-440`). | **REQUIRED NOW** *(light, selective)* | Overfitting gap observed at ep 10–20 in Tasks 1 & 2 (`0.171 → 0.209`, `43.4% → 39.7%`) | **Crucial nuance:** Do **not** decay `d_pre` or `alpha` toward `0` (shrinking `d_pre` destroys the non-uniform dyadic convolution that prevents $\tilde{H}_N^2 = I_N$ collapse!). Apply decoupled decay **only** to high-degree Chebyshev coeffs $c_{i,k}$ ($k \ge 2$) with $\lambda_{\text{wd}} \in [10^{-4}, 10^{-2}]$. |
| **Cosine LR Annealing & Global Grad Clipping** | **Missing.** Fixed `lr` passed per call (`dsko.sn:492`), no norm clip. | **REQUIRED AT SCALE** *(clipping optional now)* | Trigger: `epochs ≥ 30`, `num_layers ≥ 4`, or `sequence length T ≥ 32` (especially with fast-weights) | At $L=3$ with RMSNorm + $\kappa(\tilde{H}_N)=1$, gradients are already well-conditioned; full cosine schedule mainly polishes final convergence (saves 1–2% loss). **Grad clipping ($\|\mathbf{g}\|_2 \le 1.0$) becomes REQUIRED** the moment recurrent fast-weight state (Innovation 2) or `L ≥ 6` layers are enabled. |
| **Sequence Memory (Fast-Weight State)** | **Missing.** Fixed concatenated context window (`context=8 × 8 = 64`). | **REQUIRED NOW** *(for LM)* / **Research Track** | Any task with context $T > 8$ or variable-length streaming tokens | Fixed window concatenation scales params/width linearly with $T$ and cannot generalize beyond training context length. Replacing fixed window with $O(N)$ dyadic fast-weight memory (Innovation 2) unlocks arbitrary-length sequence modeling with zero matrices. |
| **Multi-Core `wave`/`nursery` Batch Parallelism** | **Missing.** Strictly single-threaded scalar loops. | **SKIP / COUNTERPRODUCTIVE RIGHT NOW** *(use at scale)* | Only worthwhile when **single-thread batch time $\ge 2.0\text{ ms}$** (roughly $B \cdot L \cdot N \ge 10^5$, e.g. $B=32, L=4, N \ge 1024$) | On **2 vCPUs**, theoretical max speedup is **`2.0×`** (realistic Amdahl speedup **`1.4×–1.7×`**). At $N=64, B=32, L=3$, one DSKO-v2 batch takes `~0.23 ms` (`15 ms / 64 batches` in C); thread spawn/sync overhead (`~20–80 µs`) eats `10%–35%` of total time, and heap-allocated `list<float>` pushes inside `dsko_forward_cache` will cause allocator contention. Fix pre-allocated buffers first! |
| **Pre-Allocated Flat `ptr` Buffers (eliminating `list<float>` churn)** | **Defect.** `dsko_forward_cache` allocates 3 fresh `list<float>`s + `push()` loop per call (`dsko.sn:157-217`). | **REQUIRED NOW** *(before any parallelism)* | Any training loop $> 100$ steps | Eliminating per-call heap allocations and element-wise `list<float> ↔ ptr` copies delivers a **larger, zero-contention speedup on 2 vCPUs** than `wave`/`nursery` threading. |

---

## 2. Deep-Dive Engineering Audit of DSKO-v2 (`packages/dsko/dsko.sn`)

### 2.1 Critical Runtime Defects Found Directly in Source
1. **Linear-time Adam bias correction (`dsko.sn:529-536`):**
   ```sn
   int ti = 0
   while (ti < net.adam_t) {
       b1t = b1t * b1
       b2t = b2t * b2
       ti += 1
   }
   ```
   Cost is $O(t)$ per step, so total optimizer overhead over $T_{\text{steps}}$ steps is $O(T_{\text{steps}}^2)$. At $T_{\text{steps}} = 50{,}000$, this executes $1.25 \times 10^9$ pointless scalar iterations. **Fix:** Store `float b1_pow` and `float b2_pow` on `DskoNet` (initialized to `1.0`), update `b1_pow *= b1; b2_pow *= b2` in $O(1)$.
2. **Heap-churn & copy-bound inner loop (`dsko.sn:157-218`):**
   Every call to `dsko_forward_cache` creates `x_in`, `x_norm`, `u_vec`, and `y` via dynamic `.push()` loops, then copies into and out of a `lane_alloc(0, n * 8)` buffer twice. At $N=64$, `fwht_f64` takes `< 0.1 µs` while `list<float>` allocation and copying dominate runtime.
3. **Hardcoded `batch_size = 1` MSE (`dsko.sn:492-558`):**
   No mini-batch accumulation buffer, no softmax/cross-entropy loss, no linear/sub-linear readout head.

### 2.2 AdamW Weight Decay — Exact Math & Spectral Trap
Standard AdamW applies $w \leftarrow (1 - \eta \lambda_{\text{wd}}) w - \eta \frac{\hat{m}}{\sqrt{\hat{v}} + \varepsilon}$.
In DSKO-v2, **blindly applying uniform weight decay breaks the architecture**:
- **Do NOT decay `d_pre` toward `0`:** If $d_{\text{pre},i} \to 0$, the entire spectral branch vanishes and the layer degrades to the residual bypass $\alpha \odot x$. Decaying `d_pre` toward `1.0` (or leaving it un-decayed) preserves the non-diagonal dyadic convolution $M_{\ell+1} = \tilde{H}_N D_{\ell+1} \tilde{H}_N$.
- **Do NOT decay `alpha` toward `0`:** `alpha` stabilizes deep residual gradient flow ($\|\partial y / \partial x\| \approx \alpha$).
- **DO selectively decay Chebyshev coefficients $c_{i,k}$ for $k \ge 1$ (stronger for $k \ge 2$):**
  $$\lambda_{c,k} = \lambda_{\text{wd}} \cdot k^2 \qquad \text{(Sobolev/curvature penalty on high-frequency polynomial oscillations)}.$$
  Why this matters: In Paper 11 Fair Tasks 1 & 2, DSKO-v2 peaked at epoch 10 and degraded by epoch 40–60 (`0.17153 → 0.20851` MSE; `43.36% → 39.65%` Acc). A $k^2$-weighted decoupled decay on $c_{i,k}$ ($k \ge 1$) acts as a spectral smoothness regularizer, suppressing spurious degree-3/4 Runge oscillations on finite data without harming low-order linear/quadratic signal paths.

### 2.3 Cosine LR Annealing & Gradient Clipping — Thresholds
- **Cosine LR:** $\eta_t = \eta_{\min} + \frac{1}{2}(\eta_{\max} - \eta_{\min})\left(1 + \cos\!\left(\frac{\pi t}{T_{\max}}\right)\right)$. Required when training $\ge 30$ epochs or with multi-layer depth $L \ge 4$; negligible value on short 10-epoch sweeps.
- **Global L2 Gradient Clipping:** Rescale if $\|\mathbf{g}\|_2 > G_{\max}$ ($G_{\max} = 1.0$). For DSKO-v2 at $L \le 3$, RMSNorm + $\kappa(\tilde{H}_N)=1$ keeps gradient norms naturally bounded. Becomes **mandatory** for DSKO-v3/Plasticity whenever $L \ge 6$ or recurrent fast-weight BPTT length $T_{\text{bptt}} \ge 16$.

### 2.4 Multi-Core `wave`/`nursery` Batch Parallelism — Quantitative Break-Even on 2 vCPUs
On `Intel(R) Xeon(R) Platinum 8481C` with **2 vCPUs**:
- Ideal parallel speedup ceiling is **`2.0×`**.
- Synchronizing gradients across 2 worker lanes via barrier/reduction introduces $T_{\text{sync}} \approx 20\text{–}80\text{ µs}$ per mini-batch (thread wake + reduction + cache-line bounce).
- For Amdahl speedup to exceed **`1.25×`**, single-threaded batch compute $T_{\text{batch}}$ must satisfy:
  $$\frac{T_{\text{batch}}}{0.5\, T_{\text{batch}} + T_{\text{sync}}} \ge 1.25 \implies T_{\text{batch}} \ge 2.67\, T_{\text{sync}} \approx 0.21\text{ ms} \text{ (ideal)}, \quad \ge \mathbf{2.0\text{ ms}} \text{ (safe margin)}.$$
- **Approximate DSKO-v2 batch compute (FP64, compiled `-O3`):**
  - $N=64, L=3, B=32$: `~0.23 ms`/batch $\implies$ **DO NOT parallelize** (`1.0×–1.1×` or slower).
  - $N=256, L=3, B=32$: `~1.59 ms`/batch $\implies$ **marginal** (`1.2×–1.4×`).
  - $N=1024, L=4, B=32$: `~8–12 ms`/batch $\implies$ **YES, parallelize over batch dimension** (`1.6×–1.8×`).
  - **Architectural rule:** Parallelize strictly across **independent batch samples** (each worker owns a private `lane_alloc` scratchpad and local gradient accumulator; reduce once per mini-batch), *never* across FWHT butterfly stages (too fine-grained; L1/L2 false sharing destroys speed).

### 2.5 Weight Serialization / Checkpointing — Minimal Binary Format
Because DSKO-v2 has zero matrices, a full checkpoint for a **32-layer, $N=4096, K=4$ network** is only $32 \times 224\text{ KiB} = \mathbf{7.00\text{ MiB}}$ (raw FP64) — fitting in RAM, disk, and even L3 cache simultaneously.
Minimal zero-dependency binary layout (`DSKO` magic header + flat IEEE-754 little-endian payloads):
```
Header (64 bytes):
  magic[4] = "DSKO"
  version  = uint32 (2 = DSKO-v2, 3 = DSKO-v3)
  flags    = uint32 (bit0: has_adam_state, bit1: has_fast_weight_init, bit2: has_haar_branch)
  dim      = uint32 (must be power of 2)
  layers   = uint32
  degree   = uint32
  adam_t   = uint64
  seed     = uint64
  b1_pow   = float64
  b2_pow   = float64
  reserved = uint64 (checksum / CRC64)
Payload (per layer l = 0..layers-1):
  d_pre[N], coeffs[N*(K+1)], alpha[N] (+ optional gate/fast-weight params)
Optional Optimizer Payload (if flags & bit0):
  m_*, v_* arrays in identical order
```

---

## 3. Beyond-LLM Innovations (100% Zero-Matrix)

Standard Transformer LLMs are trapped by three structural ceilings:
1. **Static weights at inference:** After training, parameters are frozen; all adaptation must be simulated inside the quadratic KV cache.
2. **Quadratic sequence complexity:** Attention takes $O(T^2 N)$ compute and $O(T N)$ KV-cache memory per layer.
3. **Dense matrix bottleneck:** $O(N^2)$ parameters and DRAM-bound GEMV at batch size $B=1$.

The following three core innovations (plus a bonus vocabulary-head check) break all three ceilings while remaining **100% zero-matrix**.

---

### 3.1 Innovation 1: Input-Conditioned Dyadic Spectral Gating (**DSKO-v3**)

**Core Idea:** In DSKO-v2, every Walsh spectral mode $i$ applies the *same* static Chebyshev curve $\psi_i(u_i)$ regardless of what other frequencies are active in the input. **DSKO-v3** introduces **input-conditioned dynamic spectral routing** — mathematically analogous to **SwiGLU / soft Mixture-of-Experts in Walsh frequency space** — using strictly **$+N$ parameters per layer** and **zero extra transforms**.

To avoid trivial self-gating ($s_i = \sigma(\gamma_i z_i)$, which stays strictly single-mode), we pair **adjacent Walsh-Hadamard modes via bitwise XOR** ($j = i \oplus 1$), creating cross-mode dynamic gating at zero extra indexing cost (adjacent indices live in the exact same 64-byte AVX-512 cache line!).

#### Exact Forward Equations ($+N$ params: learnable gate scale $\gamma \in \mathbb{R}^N$)
$$\tilde{x} = \mathrm{RMSNorm}(x), \qquad z = \tilde{H}_N (d_{\text{pre}} \odot \tilde{x}), \qquad u_i = \tanh(z_i),$$
$$v_i = \sum_{k=0}^{K} c_{i,k}\, T_k(u_i), \qquad s_i = \sigma\!\left(\gamma_i \, z_{i \oplus 1}\right) = \frac{1}{1 + e^{-\gamma_i z_{i \oplus 1}}},$$
$$\hat{v}_i = s_i \, v_i, \qquad y = \tilde{H}_N \hat{v} + \alpha \odot x.$$

*Why $i \oplus 1$ pairing works:* In the Sylvester Walsh-Hadamard basis, index $i$ and $i \oplus 1$ differ in the finest-scale parity bit (flipping sign every coordinate). Gating mode $i$ by the paired mode $z_{i \oplus 1}$ turns every pair into a **dynamic 2-mode conditional router**: one frequency dynamically switches the nonlinear response of its parity-complement on or off based on the input token, giving data-dependent sparsity without discrete top-$k$ routing or load-balancing losses.

#### Exact Backward Equations
Given upstream gradient $g_y = \nabla_y \mathcal{L}$ and $g_{\hat{v}} = \tilde{H}_N g_y$:
$$g_{v,i} = g_{\hat{v},i}\, s_i, \qquad g_{s,i} = g_{\hat{v},i}\, v_i, \qquad g_{a,i} = g_{s,i}\, s_i (1 - s_i),$$
$$\frac{\partial \mathcal{L}}{\partial \gamma_i} = g_{a,i}\, z_{i \oplus 1}, \qquad \frac{\partial \mathcal{L}}{\partial z_i} = g_{v,i}(1 - u_i^2)\sum_{k=1}^{K} c_{i,k}\, k\, U_{k-1}(u_i) + g_{a, i \oplus 1}\, \gamma_{i \oplus 1}.$$
(Because $i \mapsto i \oplus 1$ is an involution, the gather index in backward is identically `i ^ 1` — zero scatter conflicts, fully vectorizable in AVX-512.)

The remaining gradients ($\partial\mathcal{L}/\partial c_{i,k}$, $\partial\mathcal{L}/\partial \alpha_i$, $\partial\mathcal{L}/\partial d_{\text{pre},i}$, $\partial\mathcal{L}/\partial x$) are identical to DSKO-v2, substituting $\partial\mathcal{L}/\partial z_i$ above.

#### Complexity & Memory Overhead (vs. DSKO-v2)
- **Parameters:** $+N$ (`N(K+4)` total). At $N=4096, K=4$: `28,672 → 32,768` (`224 → 256 KiB`, **`12.50%` of 2 MiB L2**).
- **Forward FLOPs:** $+2N$ algebraic (`γ_i * z_{i^1}` and `s_i * v_i`) + $N$ `sigmoid` calls ($\le 204{,}800 + 8{,}192 = 212{,}992$ algebraic FLOPs + $2N$ transcendentals at $N=4096, K=4$). Note: `tanh(z_i)` and `sigmoid(a_i)` share the same exponential kernel and can be approximated via fast Padé/rational AVX-512 polynomials with error $< 10^{-6}$.
- **Backward FLOPs:** $+6N$ algebraic (no extra FWHT, no extra `exp`).

---

### 3.2 Innovation 2: Test-Time Dyadic Fast-Weight Memory (**Zero-Matrix Spectral Plasticity / Online Delta-Rule**)

**Why this goes beyond static-weight LLMs:**
A Transformer simulates memory by appending every past token to an $O(T \cdot N)$ KV cache and paying $O(T^2)$ attention FLOPs. It has **no mutable internal weights at inference time**.
**Dyadic Spectral Plasticity** replaces both the KV cache and dense attention projections ($W_Q, W_K, W_V, W_O$) with an **$O(N)$ dynamic fast-weight state $S_t \in \mathbb{R}^N$** per layer that **adapts online to every incoming token at test time** via an error-correcting Delta-Rule in Walsh frequency space.

#### Exact Recurrence (Token $t = 1, 2, \dots, T$)
Given normalized input $\tilde{x}_t = \mathrm{RMSNorm}(x_t)$ and learnable spectral diagonals $d_q, d_k, d_v \in \mathbb{R}^N$, forget logit $a \in \mathbb{R}^N$, and write-rate logit $b \in \mathbb{R}^N$ (**total extra params: $5N$ per layer, ZERO matrices**):
$$q_t = \tilde{H}_N (d_q \odot \tilde{x}_t), \qquad k_t = \tanh\!\big(\tilde{H}_N (d_k \odot \tilde{x}_t)\big), \qquad v_t = \tilde{H}_N (d_v \odot \tilde{x}_t),$$
$$\lambda = \sigma(a) \in (0, 1)^N, \qquad \beta = \lambda \odot \sigma(b) \in (0, \lambda)^N,$$
**Online Delta-Rule Update (Test-Time Fast-Weight Write):**
$$S_t = \lambda \odot S_{t-1} + \beta \odot \underbrace{\big(v_t - S_{t-1} \odot k_t\big)}_{\text{prediction error }\delta_t} \odot k_t = \underbrace{\big(\lambda - \beta \odot k_t^2\big)}_{\text{effective decay }\rho_t} \odot S_{t-1} + \underbrace{\beta \odot k_t \odot v_t}_{\text{write term }w_t},$$
**Associative Readout:**
$$r_t = \tilde{H}_N \big(S_t \odot q_t\big).$$

#### Exact Stability & Eigenvalue Proof (Zero Blow-Up, Zero Oscillation)
Because the state transition is strictly diagonal in the Walsh spectral basis, the Jacobian $\frac{\partial S_t}{\partial S_{t-1}} = \mathrm{diag}(\rho_t)$ has exact eigenvalues:
$$\rho_{t,i} = \lambda_i - \beta_i k_{t,i}^2 = \lambda_i \big(1 - \sigma(b_i) k_{t,i}^2\big).$$
Since $\lambda_i \in (0, 1)$, $\sigma(b_i) \in (0, 1)$, and $k_{t,i} = \tanh(\cdot) \in (-1, 1) \implies k_{t,i}^2 \in [0, 1)$:
$$\mathbf{0 < \rho_{t,i} < \lambda_i < 1 \qquad \forall\, t \ge 1,\ \forall\, i \in \{0,\dots,N-1\}.}$$
**Guarantee:** The spectral radius is **unconditionally bounded strictly inside $(0, 1)$**. Neither exploding memory nor sign-flipping oscillations can occur on arbitrarily long streams ($T \to \infty$), and the state norm satisfies:
$$\|S_t\|_\infty \le \frac{\max_i \beta_i \|v_t\|_\infty}{1 - \max_i \lambda_i}.$$

#### Parallel Training via Associative Scan
During offline training over a sequence of length $T$, the linear recurrence $S_t = \rho_t \odot S_{t-1} + w_t$ admits the associative binary operator $(\rho_a, w_a) \bullet (\rho_b, w_b) = (\rho_b \odot \rho_a, \rho_b \odot w_a + w_b)$. Thus training runs in **$O(T N)$ total work and $O(\log T)$ parallel depth** — no sequential bottleneck.

#### Complexity vs. Transformer KV-Cache Attention ($N=4096$, FP64)
| Metric | Transformer Self-Attention ($T=4096$) | **Dyadic Fast-Weight Memory ($T=4096$)** | Advantage |
| :--- | :---: | :---: | :---: |
| State memory / layer | $2 \cdot T \cdot N \cdot 8\text{ B} = \mathbf{256.0\text{ MiB}}$ | $N \cdot 8\text{ B} = \mathbf{32.0\text{ KiB}}$ | **`8,192×` smaller** (fits in L1d!) |
| Memory growth with $T$ | $O(T N)$ | **$O(N)$ (constant!)** | Infinite context |
| Compute / token (inference) | $O(T N + N^2)$ | **$O(N \log N)$** | Eliminates $O(T^2)$ |
| Layer parameters | $4 N^2 = 67.1\text{ M}$ | **$5 N = 20{,}480$** | **`3,276.8×` fewer** |
| Test-time weight plasticity | None (frozen weights) | **Yes (per-token Delta-Rule)** | Live adaptation |

*Honest expressivity caveat:* A diagonal spectral state $S_t \in \mathbb{R}^N$ has rank/capacity of $N$ scalar associative slots per layer (far smaller than an exact $N \times N$ outer-product matrix state $M_t \in \mathbb{R}^{N\times N}$ or full KV cache). On exact needle-in-a-haystack verbatim recall across $T \gg N$ random keys, **a diagonal $O(N)$ state WILL experience interference/forgetting**. Pairing it with $L$ layers at distinct decay timescales $\lambda_i$ (multi-timescale spectral bank) mitigates interference, and Innovation 3 improves localization.

---

### 3.3 Innovation 3: Multi-Resolution Dyadic Basis (**Haar Wavelet + Walsh-Hadamard Hybrid**)

**Why DSKO-v2 lost Tasks 1–2:**
Every entry of the normalized Walsh-Hadamard matrix $\tilde{H}_N$ has identical magnitude $|h_{i,p}| = 1/\sqrt{N}$. It is a **maximally incoherent global basis** — fantastic for global parity and long-range coupling (Task 3), but **poor at representing localized bumps, sharp transitions, or sparse low-dimensional coordinate projections** in non-aligned Euclidean/geometric manifolds (Tasks 1–2).

**Zero-Matrix Fix:** Combine **global FWHT** ($O(N \log N)$) with the **local multi-scale Haar Discrete Wavelet Transform (DWT)** $\mathcal{W}_N$ ($O(N)$).
- Just like FWHT, the orthonormal Haar DWT is:
  - **100% zero-matrix & parameter-free**
  - **Strictly orthogonal** ($\mathcal{W}_N^T \mathcal{W}_N = I_N$, $\kappa(\mathcal{W}_N) = 1$)
  - **Dyadic butterfly structure** (trivial in-place SIMD loop)
  - **Strictly faster than FWHT:** $\sum_{s=1}^{\log_2 N} \frac{N}{2^s} \cdot 2 = 2(N-1)$ add/sub ops + $2(N-1)$ multiplies by $1/\sqrt{2}$ (strictly **$O(N)$**!).

#### Hybrid Multi-Resolution Operator
For input $\tilde{x} = \mathrm{RMSNorm}(x)$, add two learnable vectors: $d_w \in \mathbb{R}^N$ (wavelet pre-scale) and $\xi \in \mathbb{R}^N$ (per-mode basis mixer logit, $\eta = \sigma(\xi) \in (0,1)^N$):
$$z^{(g)} = \tilde{H}_N (d_{\text{pre}} \odot \tilde{x}) \quad \text{(global Walsh branch, } O(N\log N)\text{)},$$
$$z^{(w)} = \mathcal{W}_N (d_w \odot \tilde{x}) \quad \text{(local multi-scale Haar branch, } O(N)\text{)},$$
$$z = (1 - \eta) \odot z^{(g)} + \eta \odot z^{(w)}, \qquad u = \tanh(z), \qquad v_i = \sum_{k=0}^{K} c_{i,k} T_k(u_i),$$
$$y = (1 - \eta) \odot \tilde{H}_N v + \eta \odot \mathcal{W}_N^T v + \alpha \odot x.$$

*Exact adjoint note:* Unlike FWHT ($\tilde{H}_N^T = \tilde{H}_N$), the Haar DWT is **not symmetric**, so the synthesis transform uses the inverse DWT $\mathcal{W}_N^T$ (exact reverse of the analysis butterfly levels, also $O(N)$).

#### Complexity & Memory Overhead (vs. DSKO-v2)
- **Parameters:** $+2N$ (`N(K+5)` total). At $N=4096, K=4$: `28,672 → 36,864` (`288 KiB`, **`14.06%` of 2 MiB L2**).
- **Forward FLOPs:** $+2 \times 4N = +8N$ Haar ops (`+32,768` at $N=4096$) + $4N$ blending ops + $N$ `d_w` muls = $+13N$ algebraic FLOPs (`+26%` over DSKO-v2, still **100% zero-matrix** and $O(N \log N)$).

---

### 3.4 Innovation 4 (Bonus Check): Eliminating the Last Dense Matrix (`N × V` Vocabulary Head)

Even with a 100% zero-matrix DSKO backbone, a standard dense output head $W_{\text{out}} \in \mathbb{R}^{N \times V}$ dominates model size at LLM scale:
- **Task 3 ($N=64, V=16$):** Dense head = `1,040` params = **`43.6%` of total model (`2,384`)**.
- **LLM scale ($N=4096, V=128{,}000$):** Dense head = **`524.29 M` params (`4.00 GiB` FP64)** — **`571×` larger** than an entire 32-layer DSKO-v2 backbone (`917,504` params = `7.00 MiB` FP64)!

Three concrete alternatives ranked by practicality:

| Strategy | Params at $N=4096, V=128\text{K}$ | Reduction vs. Dense | Training/Inference Complexity | Verdict |
| :--- | :---: | :---: | :---: | :--- |
| **Dense Linear Head** ($N \times V$) | `524.29 M` (`4.00 GiB` FP64) | `1.0×` | $O(N V)$ | Unacceptable at scale; defeats zero-matrix goal. |
| **2-Stage Sub-Token / Byte-Pair Factorization** ($V = V_1 \times V_2 = 512 \times 256$) | `3.15 M` (`24.0 MiB` FP64) | **`166.7×`** | $O(N (V_1 + V_2))$ | **Best near-term practical choice.** Exact joint distribution $P(t) = P(t_1) P(t_2 \mid t_1)$ with zero accuracy loss. |
| **Dyadic Hierarchical Softmax** (balanced binary tree of depth $\lceil \log_2 V \rceil = 17$) | `524.29 M` *(or `N × 17` if weight-shared across codes)* | `1.0×` *(full)* / **`7,529×`** *(binary code head)* | **$O(N \log_2 V)$** inference | Fastest **inference** latency; full version still stores $V-1$ node vectors unless tied/compressed. |
| **Pure Zero-Matrix Spectral Codebook Head** (weight-tied fixed/orthogonal Walsh-Hadamard codes + $d_{\text{emb}}$) | **`N` (`4,096` params, `32 KiB`)** | **`128,000×`** | $O(N \log_2 N)$ | **Truly 100% zero-matrix.** Ideal when $V \le N$; for $V > N$, pair with **2-stage $V_1 \times V_2$ byte factorization** where each stage uses $V_s \le N$ orthogonal Walsh prototypes. |

---

## 4. Honest Falsification & Failure-Mode Matrix

Every innovation must survive a **concrete, quantitative falsification experiment**. If it fails its kill-criterion, discard or revert it immediately.

| Innovation | Extra Params / Layer ($N=4096, K=4$) | Extra Fwd FLOPs / Layer ($N=4096$) | Extra Memory (Inference, FP64) | Primary Failure Modes ("What Could Go Wrong") | Exact Falsification Experiment & Kill Criterion |
| :--- | :---: | :---: | :---: | :--- | :--- |
| **1. DSKO-v3 Dyadic Spectral Gating** (`+γ_i z_{i⊕1}`) | **`+N`** (`+32 KiB`, total `256 KiB`) | `+2N` alg. + `N` `sigmoid` (`~20 µs` scalar / `~2 µs` SIMD) | `0 B` persistent state | 1. **Double-saturation / vanishing gradients:** multiplying `tanh` branch by `sigmoid` shrinks backward gradient by factor $0.25$ at init.<br>2. **Dead frequency pairs:** `γ_i → 0` degenerates to constant `0.5` scaling (wasted overhead).<br>3. Extra transcendental `sigmoid` dominates runtime at $K=4$. | Re-run Paper 11 **Fair Tasks 1–3** (`clang -O3`, FP64, matched epochs & LR) comparing DSKO-v2 vs. DSKO-v3.<br>**Kill criterion:** Fails to beat DSKO-v2 by **$\ge 10\%$ lower MSE/CE** on at least 2 of 3 tasks *OR* adds **$> 35\%$ latency** after fused rational `sigmoid`. |
| **2. Test-Time Dyadic Fast-Weight Memory** (`S_t` Delta-Rule) | **`+5N`** (`+160 KiB`) | `+2–4` FWHTs + `~10N` element-wise ops (+ `tanh`/`sigmoid`) | **`+8N` B** (`+32 KiB` L1d-resident, **constant in $T$**) | 1. **Capacity / catastrophic forgetting:** $O(N)$ diagonal slots cannot hold $T \gg N$ distinct arbitrary key-value pairs (interference in Walsh domain).<br>2. **Shortcut collapse:** $\lambda \to 0$ turns it into a useless local bigram.<br>3. **BPTT instability** at large $T$ if `a` pushes $\lambda \to 1$. | **Variable-length Associative Recall & Streaming LM** ($N=64, T \in \{16, 64, 256\}$, vocab `16–64`, skip-token dependencies at lag `d = 4, 16, 64`).<br>**Kill criterion:** Test accuracy at lag `d = 16` drops **$< 85\%$** while DSKO-v2 with fixed window matches/beats it, *OR* per-token throughput is worse than a $T=64$ windowed baseline. |
| **3. Multi-Resolution Haar + FWHT Hybrid** | **`+2N`** (`+64 KiB`, total `288 KiB`) | `+13N` alg. (`+53K` FLOPs at $N=4096$; ~`+26%`) | `0 B` persistent state | 1. **Redundant optimization:** $\eta_i$ collapses uniformly to `0` (ignores Haar) or `1` (ignores FWHT).<br>2. **Coordinate-order sensitivity:** Haar DWT depends heavily on input coordinate ordering; on *permuted* random rotations (Tasks 1–2), adjacent Haar pairs are arbitrary and may give **zero** benefit! | Re-run **Fair Tasks 1–2** (unstructured random rotations) **plus** a **1D local-smooth / edge / audio patch task** ($N=256$).<br>**Kill criterion:** On local/geometric task, fails to close **$\ge 50\%$** of the DSKO-v2 vs. Dense MLP gap; on Tasks 1–2, $\eta_i$ fails to beat pure DSKO-v2 by **$\ge 5\%$**. |
| **4. Sub-Linear / Zero-Matrix Vocab Head** ($V_1 \times V_2$ or Walsh codes) | **`-99.4%` to `-99.999%`** vs. $N \times V$ | $O(N(V_1+V_2))$ or $O(N\log N)$ | Massive RAM savings (`4 GiB → 24 MiB / 32 KiB`) | 1. **Code collision / semantic entanglement** in fixed Walsh codes when $V > N$.<br>2. **Exposure bias** in 2-stage $P(t_1)P(t_2|t_1)$ greedy decoding. | Task 3 scaled to **$V=256$** ($N=64$, $V_1=V_2=16$): compare dense `64×256` head vs. 2-stage `64×16 + 64×16` head vs. fixed Walsh codebook.<br>**Kill criterion:** 2-stage head drops **$> 1.5\text{ pp}$** test accuracy vs. dense head. |

---

## 5. Recommended Execution Order (Pragmatic Roadmap)

1. **Step 1 — Fix DSKO-v2 Foundations (No New Math Yet):**
   - Fix `O(t)` Adam bias-correction loop (`dsko.sn:529-536`).
   - Add pre-allocated flat `ptr` scratch buffers (eliminate `list<float>` churn).
   - Add binary checkpointing (`DSKO` v2 format), mini-batch gradient accumulation, cross-entropy loss, and selective $k^2$-weighted decoupled AdamW decay on $c_{i,k}$ ($k \ge 1$).
2. **Step 2 — Prototype & Falsify DSKO-v3 + Fast-Weight Plasticity in Standalone `clang -O3` Benchmark First:**
   - Never commit speculative innovations directly into `packages/dsko/dsko.sn`. Run the exact kill-criterion experiments from Section 4 in a single C benchmark (`bench_12_dsko_v3.c`, strict FP64) against DSKO-v2 and tuned Dense MLP.
3. **Step 3 — Promote Only Survivors to SNlang:**
   - Promote Innovation 1 (gating), Innovation 2 (fast-weight plasticity), and/or Innovation 3 (Haar hybrid) into `packages/dsko/dsko.sn` **only** if they clear their Section 4 falsification threshold.
   - Add `wave`/`nursery` batch parallelism **only** when workload size crosses the $T_{\text{batch}} \ge 2.0\text{ ms}$ break-even on 2 vCPUs.
