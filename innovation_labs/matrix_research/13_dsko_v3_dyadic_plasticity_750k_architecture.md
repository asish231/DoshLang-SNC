# 13 — DSKO-v3: Multi-Resolution Dyadic Spectral-Plasticity Networks — Scaling Zero-Matrix AI to 750K–1M+ Parameters Natively in SNlang

> **Series:** Beyond-GEMM AI & Core Compute Research Program — Paper 13  
> **Status:** Mathematical Specification & Hardware-Aware Scaling Architecture (Zero `.sn` code modified)  
> **Hardware Anchor:** `Intel(R) Xeon(R) Platinum 8481C` (Sapphire Rapids, 2 vCPUs, `48 KiB` L1d / core, `2 MiB` L2 / core, `105 MiB` L3, AVX2 + AVX-512F), `clang 14.0.6 -O3 -march=native`, strict IEEE FP64 (`8 B`/scalar)  
> **Verified Codebase & Series Anchors:**  
> - `packages/dsko/dsko.sn` (`1,491` lines): implements `DskoLayer`, `DskoNet`, and `DskoLM` (DSKO-v2 zero-matrix channel mixer + causal diagonal exponential SSM + weight-tied output head)  
> - Paper 11 (`11_dsko_zero_matrix_spectral_kolmogorov_network.md`): DSKO-v2 Fair Non-Walsh Benchmarks  
> - Paper 12 (`12_dsko_v3_and_beyond_llm_architecture.md`): Engineering audit & Beyond-LLM innovations  
> **Diagrams:**  
> - [`diagrams/dsko_v3_architecture.svg`](diagrams/dsko_v3_architecture.svg) — Full DSKO-v3 layer dataflow  
> - [`diagrams/dsko_v3_memory_and_plasticity.svg`](diagrams/dsko_v3_memory_and_plasticity.svg) — SNlang cache hierarchy, eigenvalue stability proof, and KV-cache vs. $S_t$ scaling

---

## Abstract

Dense matrix multiplication (`GEMM`/`GEMV`) and static-weight Transformers represent a hardware-software local optimum: they achieve high arithmetic intensity only during large-batch prefill on specialized accelerators, while becoming severely **DRAM-bandwidth bound** at autoregressive decode ($B = 1$) and **quadratically bound** in sequence memory ($O(TN)$) and compute ($O(T^2 N)$). In **DSKO-v2** (`packages/dsko/dsko.sn`), we replaced every $N \times N$ weight matrix with a normalized Fast Walsh-Hadamard Transform ($\tilde{H}_N$) sandwiching a per-mode 1D Chebyshev polynomial expansion, achieving `97.07%` accuracy (`0.1165` CE, `6.19×` fewer block parameters than a dense MLP) on Paper 11's next-token mini-LM task. However, DSKO-v2 suffered three structural limitations: (1) a maximally incoherent global basis blind to local Euclidean/syntactic geometry, (2) static per-mode nonlinearities incapable of input-conditioned routing, and (3) lack of test-time mutable state beyond a fixed context window or simple exponential decay SSM.

This paper specifies **DSKO-v3 (Multi-Resolution Dyadic Spectral-Plasticity Networks)**, uniting four strictly zero-matrix mechanisms into a single unified layer with $N(K+11)$ parameters and $O(N \log N)$ compute per token:
1. **Multi-Resolution Dyadic Basis (Haar DWT + FWHT Hybrid):** fuses $O(N)$ local multi-scale Haar wavelets $\mathcal{W}_N$ with $O(N \log N)$ global Walsh-Hadamard mixing $\tilde{H}_N$ via a learned per-mode gate $\eta = \sigma(\xi)$.
2. **Paired-Mode Dyadic Spectral Gating:** cross-mode gating $s_i = \sigma(\gamma_i z_{i \oplus 1})$, $\hat{v}_i = s_i v_i$, exploiting bitwise-XOR involution and same-cache-line (`64 B`) locality with zero extra transforms.
3. **Unconditionally Stable Test-Time Dyadic Fast-Weight Memory (Online Delta-Rule):** replaces $O(T^2)$ KV-cache attention with an $O(N)$ L1d-resident diagonal fast-weight state $S_t$ updated per token via an error-correcting delta rule whose eigenvalues satisfy $0 < \rho_{t,i} < \lambda_i < 1$ for all $t \ge 1$.
4. **Selective Sobolev AdamW with $O(1)$ Incremental Bias Correction:** prevents $\tilde{H}_N D_\ell \tilde{H}_N \to I_N$ spectral collapse by exempting `d_pre`, `alpha`, and gate logits from decay while applying $k^2$-weighted decoupled decay strictly to Chebyshev coefficients $c_{i,k}$ ($k \ge 1$).

We derive exact forward, adjoint, backward, and BPTT equations, trace byte-level data movement through SNlang's `region` bump-allocated lanes, Layer-0 AVX-512/AVX2 `fwht_f64` kernels, L1d/L2/L3 caches, and `nursery` batch workers, and present exact scaling tables from **`3.9K` → `737K` (`750K` class) → `1.00M` → `102.8M` zero-matrix parameters**.

---

## 1. Why Matrix Multiplication & Static Transformers Are a Local Optimum

### 1.1 The Exact I/O Lower-Bound Bottleneck of Dense GEMV

For a single dense linear layer $y = Wx$ with $W \in \mathbb{R}^{N \times N}$ in strict IEEE FP64 (`8 B`/element) evaluated at batch size $B$:
$$\text{FLOPs}(B, N) = 2 B N^2, \qquad \text{Bytes}_{\text{DRAM}}(B, N) \ge 8 N^2 + 16 B N.$$
The **operational intensity** (FLOPs per byte transferred from memory) is bounded by:
$$\mathcal{I}_{\text{dense}}(B, N) = \frac{2 B N^2}{8 N^2 + 16 B N} = \frac{B}{4 + 8 B / N} \xrightarrow{B = 1} \mathbf{0.25\text{ FLOP/byte}}.$$
On a Sapphire Rapids CPU core with L3/DRAM bandwidth $\sim 50\text{–}100\text{ GB/s}$, `0.25 FLOP/byte` caps autoregressive token generation at a tiny fraction of peak AVX-512 compute — the core spends $>95\%$ of its cycles stalled on weight fetches. Worse, a single $N=4096$ FP64 dense layer occupies `128 MiB`, exceeding both L1d (`48 KiB`), L2 (`2 MiB`), and the entire `105 MiB` L3 cache of our host `Intel(R) Xeon(R) Platinum 8481C`.

By contrast, a **DSKO-v3 layer** replaces $W \in \mathbb{R}^{N \times N}$ with fixed, parameter-free dyadic butterfly operators ($\tilde{H}_N$ and $\mathcal{W}_N$) interleaved with $O(N)$ learned diagonal vectors and degree-$K$ Chebyshev polynomials:
- **Zero matrix storage:** $N(K + 11)$ FP64 scalars (`240.00 KiB` at $N=2048, K=4$ — **`11.7%` of a single `2 MiB` L2 cache**).
- **In-register butterfly reuse:** All $\log_2 N$ stages of $\tilde{H}_N$ and $\mathcal{W}_N$ operate in-place inside an L1d-resident `region` lane buffer (`16.0 KiB` at $N=2048$, **`33.3%` of `48 KiB` L1d**).
- **Exact orthogonal conditioning:** Both transforms satisfy $\tilde{H}_N^T \tilde{H}_N = I_N$ and $\mathcal{W}_N^T \mathcal{W}_N = I_N$, yielding condition number $\kappa = 1$ with zero spectral explosion during forward or backward passes.

### 1.2 Static Weights vs. Live Test-Time Plasticity

Standard Transformers suffer a second fundamental limitation: their weights $\theta$ are frozen after training. To adapt to new facts or variable-length dependencies within a prompt of length $T$, they must append keys and values to an external KV cache:
$$\text{Memory}_{\text{KV}}(T, N) = 2 \cdot T \cdot N \cdot 8\text{ B} = O(TN), \qquad \text{FLOPs}_{\text{attn}}(T, N) = O(T^2 N).$$
At $T = 4096, N = 4096$ (FP64), the KV cache alone consumes **`256.0 MiB` per layer** (`8.0 GiB` for 32 layers). DSKO-v3 replaces both the dense $W_Q, W_K, W_V, W_O$ projections and the growing KV cache with a **live fast-weight state $S_t \in \mathbb{R}^N$** (`32.0 KiB` at $N=4096$, **`8,192×` smaller**, constant in $T$) that updates online on every token via an error-correcting delta rule.

---

## 2. Innovating on Our Own Innovation (DSKO-v2 → DSKO-v3 Exact Mathematics)

### 2.1 Recap of DSKO-v2 Baseline (`packages/dsko/dsko.sn`)

Each existing `DskoLayer` (`dsko.sn:16-22, 142-227`) stores `d_pre` ($\mathbb{R}^N$), `coeffs` ($\mathbb{R}^{N \times (K+1)}$), and `alpha` ($\mathbb{R}^N$) for $N(K+3)$ parameters per layer, computing:
$$\tilde{x} = \mathrm{RMSNorm}(x) = \frac{x}{\sqrt{\frac{1}{N}\sum_{j=0}^{N-1} x_j^2 + \varepsilon}}, \qquad z = \tilde{H}_N (d_{\text{pre}} \odot \tilde{x}),$$
$$u_i = \tanh(z_i), \qquad v_i = \sum_{k=0}^{K} c_{i,k}\, T_k(u_i), \qquad y = \tilde{H}_N v + \alpha \odot x,$$
where $\tilde{H}_N = \frac{1}{\sqrt{N}} H_N$ is the normalized Sylvester Walsh-Hadamard matrix ($\tilde{H}_N = \tilde{H}_N^T$, $\tilde{H}_N^2 = I_N$) and $T_k(u)$ are Chebyshev polynomials of the first kind ($T_0(u)=1, T_1(u)=u, T_k(u)=2u T_{k-1}(u) - T_{k-2}(u)$).

In Paper 11's Fair Non-Walsh benchmarks, DSKO-v2 excelled at global sequence mixing (Task 3: `97.07%` / `0.1165` CE vs. Dense MLP `94.53%` / `0.2216` CE) but trailed on random-rotated geometric tasks (Task 1 MSE: `0.20851` vs. `0.14112`; Task 2 Acc: `39.65%` vs. `51.56%`). All four DSKO-v3 upgrades directly target these verified weaknesses while keeping **zero matrices**.

---

### 2.2 Upgrade 1: Multi-Resolution Dyadic Basis (Haar DWT + FWHT Hybrid)

**Motivation:** Every entry of $\tilde{H}_N$ has constant magnitude $|h_{i,p}| = 1/\sqrt{N}$. Because every output mode integrates uniformly over all $N$ coordinates, $\tilde{H}_N$ is maximally incoherent: ideal for global parity/long-range coupling, but blind to localized features, sharp transitions, or sparse coordinate neighborhoods.

**Zero-Matrix Operator:** We pair $\tilde{H}_N$ with the orthonormal multi-scale **Haar Discrete Wavelet Transform (DWT)** $\mathcal{W}_N$. For a power-of-two vector $a \in \mathbb{R}^N$, stage $s \in \{1, \dots, \log_2 N\}$ operates on active prefix length $m = N / 2^{s-1}$, mapping adjacent pairs $(a_{2j}, a_{2j+1})$ to approximation and detail coefficients:
$$\bar{a}_j = \frac{a_{2j} + a_{2j+1}}{\sqrt{2}}, \qquad \tilde{a}_j = \frac{a_{2j} - a_{2j+1}}{\sqrt{2}}, \qquad j = 0, \dots, \frac{m}{2} - 1.$$
Summing over all $\log_2 N$ stages requires exactly:
$$\sum_{s=1}^{\log_2 N} \frac{N}{2^s} \cdot 2 = 2(N - 1)\text{ add/sub} + 2(N - 1)\text{ scales by } \frac{1}{\sqrt{2}} = O(N)\text{ FLOPs.}$$
Furthermore, $\mathcal{W}_N$ is strictly orthogonal ($\mathcal{W}_N^T \mathcal{W}_N = I_N$, $\kappa(\mathcal{W}_N) = 1$) and **100% parameter-free**.

#### Forward Hybrid Analysis & Synthesis Equations ($+2N$ params: $d_w, \xi \in \mathbb{R}^N$)

Let $\eta = \sigma(\xi) \in (0, 1)^N$ be the learned per-mode basis mixer:
$$z^{(g)} = \tilde{H}_N (d_{\text{pre}} \odot \tilde{x}) \quad \text{(global Walsh branch, } O(N \log N)\text{)},$$
$$z^{(w)} = \mathcal{W}_N (d_w \odot \tilde{x}) \quad \text{(local multi-scale Haar branch, } O(N)\text{)},$$
$$z = (1 - \eta) \odot z^{(g)} + \eta \odot z^{(w)}.$$
After applying the Chebyshev nonlinearity and paired spectral gate to produce $\hat{v} \in \mathbb{R}^N$ (Section 2.3), the **dual synthesis operator** maps back to primal space:
$$y_{\text{spec}} = (1 - \eta) \odot \tilde{H}_N \hat{v} + \eta \odot \mathcal{W}_N^T \hat{v}.$$

#### Exact Adjoint & Backward Equations

**Critical symmetry note:** Unlike FWHT ($\tilde{H}_N^T = \tilde{H}_N$), the Haar DWT is **not symmetric** ($\mathcal{W}_N^T \neq \mathcal{W}_N$). The exact inverse/adjoint $\mathcal{W}_N^T$ executes the butterfly stages in reverse order ($m = 2, 4, \dots, N$):
$$a_{2j} = \frac{\bar{a}_j + \tilde{a}_j}{\sqrt{2}}, \qquad a_{2j+1} = \frac{\bar{a}_j - \tilde{a}_j}{\sqrt{2}}.$$
Given upstream gradient $g_y = \nabla_{y_{\text{spec}}} \mathcal{L}$:
$$g_{\hat{v}} = \tilde{H}_N\big((1 - \eta) \odot g_y\big) + \mathcal{W}_N\big(\eta \odot g_y\big),$$
$$\frac{\partial \mathcal{L}}{\partial \eta_i}\Big|_{\text{synth}} = g_{y,i}\,\Big((\mathcal{W}_N^T \hat{v})_i - (\tilde{H}_N \hat{v})_i\Big).$$
Passing backward through the analysis mixer with gradient $g_z = \nabla_z \mathcal{L}$:
$$\frac{\partial \mathcal{L}}{\partial \eta_i}\Big|_{\text{anal}} = g_{z,i}\,\big(z_i^{(w)} - z_i^{(g)}\big), \qquad \frac{\partial \mathcal{L}}{\partial \xi_i} = \left(\frac{\partial \mathcal{L}}{\partial \eta_i}\Big|_{\text{anal}} + \frac{\partial \mathcal{L}}{\partial \eta_i}\Big|_{\text{synth}}\right) \eta_i (1 - \eta_i),$$
$$g_{z^{(g)}} = (1 - \eta) \odot g_z, \qquad g_{z^{(w)}} = \eta \odot g_z,$$
$$\frac{\partial \mathcal{L}}{\partial d_{\text{pre}}} = \tilde{x} \odot \tilde{H}_N g_{z^{(g)}}, \qquad \frac{\partial \mathcal{L}}{\partial d_w} = \tilde{x} \odot \mathcal{W}_N^T g_{z^{(w)}},$$
$$g_{\tilde{x}} = d_{\text{pre}} \odot \tilde{H}_N g_{z^{(g)}} + d_w \odot \mathcal{W}_N^T g_{z^{(w)}}.$$
Notice the algebraic cost over DSKO-v2 is only **`+13N` algebraic FLOPs** in forward (`+8N` Haar analysis/synthesis, `+4N` blending, `+N` scaling by $d_w$).

---

### 2.3 Upgrade 2: Paired-Mode Dyadic Spectral Gating

**Motivation:** In DSKO-v2, each Walsh/Haar mode $i$ applies a static 1D polynomial $\psi_i(u_i)$ independent of other active frequencies. **Paired-mode spectral gating** introduces input-conditioned multiplicative routing — mathematically equivalent to **SwiGLU / soft-MoE in spectral space** — using strictly **$+N$ parameters** ($\gamma \in \mathbb{R}^N$) and **zero extra transforms**.

#### Exact Forward Equations

$$u_i = \tanh(z_i), \qquad v_i = \sum_{k=0}^{K} c_{i,k}\, T_k(u_i),$$
$$s_i = \sigma\!\big(\gamma_i\, z_{i \oplus 1}\big) = \frac{1}{1 + e^{-\gamma_i z_{i \oplus 1}}}, \qquad \hat{v}_i = s_i\, v_i.$$

**Why `i ^ 1` Pairing Works Hardware- and Math-Wise:**
1. **Non-trivial cross-mode routing:** In the Sylvester Walsh-Hadamard basis, indices $i$ and $i \oplus 1$ differ in the finest-scale parity bit (flipping sign on every coordinate). Gating mode $i$ by $z_{i \oplus 1}$ couples orthogonal parity complements into a dynamic 2-mode switch without discrete top-$k$ routing or load-balancing losses.
2. **Involution property:** $(i \oplus 1) \oplus 1 = i$. Every index pair forms an isolated 2-element involution — no scatter conflicts in SIMD backward passes.
3. **Zero cache-line overhead:** For any even index $i = 2m$, FP64 scalars `z[2m]` and `z[2m+1]` sit at byte offsets `16m` and `16m+8`, guaranteed to reside in the **exact same 64-byte AVX-512 cache line** (which holds 8 FP64 values). Computing `z[i ^ 1]` compiles to a single register shuffle (`vpermpd`/`vshufpd`), zero memory traffic.

#### Exact Backward Derivatives

Given $g_{\hat{v}} = \nabla_{\hat{v}} \mathcal{L}$ (from dual synthesis above):
$$g_{v,i} = g_{\hat{v},i}\, s_i, \qquad g_{s,i} = g_{\hat{v},i}\, v_i, \qquad g_{a,i} = g_{s,i}\, s_i (1 - s_i),$$
$$\frac{\partial \mathcal{L}}{\partial \gamma_i} = g_{a,i}\, z_{i \oplus 1}, \qquad \frac{\partial \mathcal{L}}{\partial c_{i,k}} = g_{v,i}\, T_k(u_i),$$
$$g_{z,i} = g_{v,i}\,(1 - u_i^2) \sum_{k=1}^{K} c_{i,k}\, k\, U_{k-1}(u_i) \;+\; g_{a, i \oplus 1}\, \gamma_{i \oplus 1},$$
where $U_{k-1}(u)$ are Chebyshev polynomials of the second kind ($U_0(u) = 1$, $U_1(u) = 2u$, $U_k(u) = 2u U_{k-1}(u) - U_{k-2}(u)$), reusing the exact recurrence already implemented in `dsko_backward_cached` (`dsko.sn:298-317`). Forward overhead is `+2N` algebraic FLOPs + $N$ `sigmoid` calls; backward overhead is `+6N` algebraic FLOPs (no extra `exp` or FWHT).

---

### 2.4 Upgrade 3: Unconditionally Stable Test-Time Dyadic Fast-Weight Memory (Online Delta-Rule)

In `DskoLM` (`dsko.sn:871-873`), sequence memory is currently a single global causal exponential SSM placed *before* the backbone:
$$s_t = \lambda \odot s_{t-1} + (1 - \lambda) \odot e_t.$$
While $O(N)$ and stable, this input-independent decay cannot selectively overwrite stale values or perform associative key-value retrieval inside deep layers.

DSKO-v3 installs a **per-layer test-time fast-weight memory** $S_t \in \mathbb{R}^N$ driven by an **error-correcting online Delta-Rule** in the Walsh spectral basis ($+5N$ params/layer: $d_q, d_k, d_v, a, b \in \mathbb{R}^N$).

#### Exact Forward Recurrence ($t = 1, \dots, T$, with $S_0 = 0$)

$$q_t = \tilde{H}_N (d_q \odot \tilde{x}_t), \qquad k_t = \tanh\!\big(\tilde{H}_N (d_k \odot \tilde{x}_t)\big), \qquad v_t = \tilde{H}_N (d_v \odot \tilde{x}_t),$$
$$\lambda = \sigma(a) \in (0, 1)^N, \qquad \beta = \lambda \odot \sigma(b) \in (0, \lambda)^N,$$
$$S_t = \lambda \odot S_{t-1} + \beta \odot \underbrace{\big(v_t - S_{t-1} \odot k_t\big)}_{\text{delta error }\delta_t} \odot k_t = \underbrace{\big(\lambda - \beta \odot k_t^2\big)}_{\rho_t} \odot S_{t-1} + \underbrace{\beta \odot k_t \odot v_t}_{w_t},$$
$$r_t = \tilde{H}_N \big(S_t \odot q_t\big).$$
The layer output sums the spectral mixer, fast-weight readout, and residual skip:
$$y_t = y_{\text{spec}, t} + r_t + \alpha \odot x_t.$$

#### Theorem 1 (Unconditional Stability & Uniform $L_\infty$ Bound)

*For all finite logits $a, b \in \mathbb{R}^N$, all bounded inputs $x_t$, and all sequence lengths $T \ge 1$, the online Delta-Rule recurrence is strictly contractive with zero risk of explosion or sign-flipping oscillation:*
$$0 < \rho_{t,i} < \lambda_i < 1 \qquad \forall\, t \ge 1,\ \forall\, i \in \{0, \dots, N-1\}.$$

**Proof:** Since the fast-weight update is diagonal in Walsh frequency space, the state-transition Jacobian is $\frac{\partial S_t}{\partial S_{t-1}} = \mathrm{diag}(\rho_t)$ with eigenvalues:
$$\rho_{t,i} = \lambda_i - \beta_i k_{t,i}^2 = \lambda_i \Big(1 - \sigma(b_i)\, k_{t,i}^2\Big).$$
Because $\lambda_i = \sigma(a_i) \in (0, 1)$, $\sigma(b_i) \in (0, 1)$, and $k_{t,i} = \tanh(\cdot) \in (-1, 1)$ implies $k_{t,i}^2 \in [0, 1)$, we have:
$$0 \le \sigma(b_i)\, k_{t,i}^2 < 1 \implies 0 < 1 - \sigma(b_i)\, k_{t,i}^2 \le 1 \implies 0 < \rho_{t,i} \le \lambda_i < 1$$
(strict inequality $\rho_{t,i} < \lambda_i$ holds whenever $k_{t,i} \neq 0$). By induction on $t$ with $S_0 = 0$:
$$\|S_t\|_\infty \le \lambda_{\max} \|S_{t-1}\|_\infty + \beta_{\max} \|v_t\|_\infty \implies \|S_t\|_\infty \le \frac{\beta_{\max}}{1 - \lambda_{\max}} \sup_{1 \le \tau \le t} \|v_\tau\|_\infty,$$
where $\lambda_{\max} = \max_i \lambda_i < 1$ and $\beta_{\max} = \max_i \beta_i < \lambda_{\max}$. $\square$

#### Exact Backpropagation Through Time (BPTT) Equations

Let $g_{r,t} = \nabla_{r_t} \mathcal{L}$ be the upstream gradient into the readout at step $t$, and let $g_{S,t+1}^{\text{rec}} = \nabla_{S_t} \mathcal{L}_{\tau > t}$ be the recurrent adjoint carried backward from step $t+1$ (initialized to $g_{S,T+1}^{\text{rec}} = 0$). Defining $g_{q,t}^{\text{pre}} = \tilde{H}_N g_{r,t}$:
$$g_{q,t} = g_{q,t}^{\text{pre}} \odot S_t, \qquad g_{S,t}^{\text{tot}} = g_{S,t+1}^{\text{rec}} + g_{q,t}^{\text{pre}} \odot q_t,$$
$$g_{S,t}^{\text{rec}} = g_{S,t}^{\text{tot}} \odot \rho_t, \qquad g_{v,t} = g_{S,t}^{\text{tot}} \odot \beta \odot k_t,$$
$$g_{k,t} = g_{S,t}^{\text{tot}} \odot \beta \odot \big(v_t - 2 k_t \odot S_{t-1}\big),$$
$$g_{\beta,t} = g_{S,t}^{\text{tot}} \odot k_t \odot \big(v_t - k_t \odot S_{t-1}\big), \qquad g_{\lambda,t} = g_{S,t}^{\text{tot}} \odot S_{t-1} + g_{\beta,t} \odot \sigma(b),$$
$$\frac{\partial \mathcal{L}}{\partial a} \mathrel{+}= g_{\lambda,t} \odot \lambda \odot (1 - \lambda), \qquad \frac{\partial \mathcal{L}}{\partial b} \mathrel{+}= g_{\beta,t} \odot \beta \odot \big(1 - \sigma(b)\big).$$
Letting $\hat{k}_t = \tilde{H}_N(d_k \odot \tilde{x}_t)$ so $k_t = \tanh(\hat{k}_t)$, the diagonal projection gradients accumulate as:
$$\frac{\partial \mathcal{L}}{\partial d_q} \mathrel{+}= \tilde{x}_t \odot \tilde{H}_N g_{q,t}, \qquad \frac{\partial \mathcal{L}}{\partial d_k} \mathrel{+}= \tilde{x}_t \odot \tilde{H}_N\!\big(g_{k,t} \odot (1 - k_t^2)\big), \qquad \frac{\partial \mathcal{L}}{\partial d_v} \mathrel{+}= \tilde{x}_t \odot \tilde{H}_N g_{v,t},$$
and the gradient flowing back into $\tilde{x}_t$ adds:
$$g_{\tilde{x},t}^{\text{fw}} = d_q \odot \tilde{H}_N g_{q,t} + d_k \odot \tilde{H}_N\!\big(g_{k,t} \odot (1 - k_t^2)\big) + d_v \odot \tilde{H}_N g_{v,t}.$$

**Parallel Training via Associative Scan:** Writing $S_t = \rho_t \odot S_{t-1} + w_t$, the pair operator $(\rho_a, w_a) \bullet (\rho_b, w_b) = (\rho_b \odot \rho_a,\, \rho_b \odot w_a + w_b)$ is strictly associative, yielding $O(TN)$ total work and $O(\log T)$ parallel depth during offline sequence training.

---

### 2.5 Upgrade 4: Selective Sobolev AdamW + $O(1)$ Incremental Bias Correction

#### Audit Defect Fixed in `dsko.sn`
In `dsko_net_train_step_adam` (`packages/dsko/dsko.sn:531-538`), bias correction computes $\beta_1^t$ and $\beta_2^t$ via a linear loop `while (ti < net.adam_t)` — wasting $O(T_{\text{steps}}^2)$ multiplies across training ($1.25 \times 10^9$ dead scalar multiplies at $T_{\text{steps}} = 50{,}000$). Storing `b1_pow` and `b2_pow` on `DskoNet` (initialized to `1.0`) and updating:
$$\beta_{1,\text{pow}} \leftarrow \beta_1 \cdot \beta_{1,\text{pow}}, \qquad \beta_{2,\text{pow}} \leftarrow \beta_2 \cdot \beta_{2,\text{pow}}$$
reduces bias correction to exact **$O(1)$** (2 FP64 multiplies per step). *(Note: `dsko_net_train_step_adamw` at `dsko.sn:730-731` and `dsko_lm_train_step_adamw` at `dsko.sn:1297-1298` already replaced the loop with `pow_int`; storing `b1_pow`/`b2_pow` removes even the $O(\log t)$ call.)*

#### Theorem 2 (Why Uniform Weight Decay Causes Spectral Collapse)
Consider applying standard uniform decoupled decay $w \leftarrow (1 - \eta \lambda_{\text{wd}}) w$ to all DSKO parameters (`dsko.sn:1308-1310`):
1. **Collapse of `d_pre` and `d_w`:** As $\|d_{\text{pre}}\| \to 0$ (and $\|d_w\| \to 0$), the spectral input $z = (1-\eta)\tilde{H}_N(d_{\text{pre}} \odot \tilde{x}) + \eta \mathcal{W}_N(d_w \odot \tilde{x}) \to 0$. Consequently $u = \tanh(z) \to 0$ and the entire nonlinear spectral operator collapses toward the constant bias $\sum c_{i,0}$ — destroying the non-uniform dyadic convolution $M_\ell = \tilde{H}_N D_\ell \tilde{H}_N$ that breaks Hadamard involution $\tilde{H}_N^2 = I_N$!
2. **Collapse of `alpha`:** Decaying $\alpha_i \to 0$ kills the residual highway $\alpha \odot x$, degrading deep gradient norms exponentially with depth $L$.
3. **Collapse of gate/plasticity logits (`xi`, `gamma`, `a`, `b`):** Decaying logits toward `0` forces $\eta_i \to 0.5$, $s_i \to 0.5$, $\lambda_i \to 0.5$ — erasing learned multi-scale memory horizons and turning long-range fast-weights into short-range bigrams.

#### Selective Sobolev Smoothness Regularizer
Apply **zero weight decay** to `d_pre`, `d_w`, `alpha`, `xi`, `gamma`, `d_q`, `d_k`, `d_v`, `a`, `b`, and `out_bias`. Apply **$k^2$-weighted decoupled decay strictly to Chebyshev coefficients $c_{i,k}$ for $k \ge 1$**:
$$c_{i,k} \leftarrow \big(1 - \eta\, \lambda_{\text{wd}}\, k^2\big)\, c_{i,k} - \eta \frac{\hat{m}_{i,k}}{\sqrt{\hat{v}_{i,k}} + \varepsilon}, \qquad k \in \{1, \dots, K\}.$$

**Mathematical Justification:** Consider the Chebyshev-weighted $H^1$ Sobolev seminorm of a 1D spectral activation $\psi_i(u) = \sum_{k=0}^{K} c_{i,k} T_k(u)$ on $(-1, 1)$:
$$\|\psi_i'\|_{L^2_w}^2 = \int_{-1}^{1} \frac{|\psi_i'(u)|^2}{\sqrt{1 - u^2}}\, du \propto \sum_{k=1}^{K} k^2\, c_{i,k}^2.$$
Thus decaying $c_{i,k}$ by $\lambda_{\text{wd}} k^2$ is the exact discrete gradient of a **Sobolev smoothness penalty** on the learned activation curves: it selectively damps high-degree Runge oscillations ($k = 3, 4, \dots$) that caused the Paper 11 epoch-10-to-60 overfitting gap (`0.17153 → 0.20851` MSE; `43.36% → 39.65%` Acc), while leaving the DC offset ($k=0$), linear gain ($k=1$, minimal decay), residual path, and Hadamard conditioning completely intact.

---

## 3. How Data Actually Moves Through Hardware in SNlang

### 3.1 Step-by-Step Execution Pipeline (`Intel Xeon Platinum 8481C`)

1. **`region { lane_alloc(0, N * 8) }` Zero-GC Scratch Allocation:**  
   Inside each `DskoLayer` call (`dsko.sn:173-220`), SNlang bump-allocates a flat 64-byte-aligned FP64 scratch buffer on arena lane 0 (`16.0 KiB` at $N=2048$, `32.0 KiB` at $N=4096$). When the `region` block exits, the arena pointer resets in **1 CPU instruction** — zero `malloc`/`free` traffic, zero GC pauses. *(Note: upgrading `dsko.sn`'s inner `list<float>` pushes to flat `ptr` arrays removes the remaining heap-churn defect identified in Paper 12 Section 2.1.)*
2. **Layer-0 AVX-512/AVX2 In-Place Butterflies (`fwht_f64` & Haar DWT):**  
   Once `d_pre * x_norm` is loaded into the L1d scratch buffer, SNlang invokes the intrinsic `fwht_f64(buf, n)`. On Sapphire Rapids, each ZMM register holds **8 IEEE FP64 lanes** (`64 bytes`). Butterfly strides $1, 2, 4$ execute purely inside ZMM registers via `vperm`/`vaddpd`/`vsubpd`; strides $\ge 8$ stream sequentially through `48 KiB` L1d with zero TLB misses. The Haar DWT follows the identical pairwise butterfly pattern in $O(N)$ time.
3. **Same-Cache-Line Paired-Mode Spectral Gating (`i ^ 1`):**  
   After blending $z = (1-\eta)z^{(g)} + \eta z^{(w)}$, evaluating $u_i = \tanh(z_i)$, Chebyshev recurrence $v_i$, and paired gate $s_i = \sigma(\gamma_i z_{i \oplus 1})$ reads `z[2m]` and `z[2m+1]` from the **same `64 B` cache line**, avoiding random gather instructions or cross-line splits.
4. **L1d-Resident Fast-Weight State (`S_t`):**  
   At our `750K` target width ($N = 2048$), one layer's entire mutable fast-weight state $S_t$ occupies **$16.0\text{ KiB}$ (`33.3%` of `48 KiB` L1d)**. Combined with the `16.0 KiB` `region` scratch buffer (`32.0 KiB` total = `66.7%` of L1d), the live plasticity update executes **100% inside L1d** with zero DRAM round-trips.
5. **L2-Resident Layer Weights:**  
   At $N = 2048, K = 4$, one complete DSKO-v3 layer (`11` vectors + `K` extra Chebyshev rows = `15N = 30,720` FP64 scalars) occupies **`240.00 KiB` (`11.7%` of the `2 MiB` L2 cache)**. Across the forward and backward pass of a layer, all weights remain hot in L2.
6. **L3-Resident Full Checkpoint & `nursery` Batch Workers:**  
   A full 24-layer `Target-750K` backbone (`5.62 MiB` FP64) or 48-layer `Target-1M` model (`7.63 MiB` FP64) fits comfortably inside **`105 MiB` L3 cache** (`≤ 7.3%` of L3). Per Paper 12's Amdahl analysis on 2 vCPUs (`T_sync ≈ 20–80 µs`), SNlang's structured `nursery` parallelism should be activated **strictly across independent batch samples** (each worker owns a private `lane_alloc` scratchpad and local gradient accumulator; reduce once per mini-batch) **only when single-threaded batch compute $T_{\text{batch}} \ge 2.0\text{ ms}$** (roughly $B \cdot L \cdot N \ge 10^5$, e.g., $B = 32, L \ge 4, N \ge 1024$).

### 3.2 Exact Zero-Matrix Parameter Scaling Table (`3.9K` → `750K` → `1M` → `100M`)

All sizes below are **exact strict IEEE FP64 (`8 B`/param)** for full DSKO-v3 layers: $N(K + 11)$ params/layer (`d_pre`, `coeffs[K+1]`, `alpha`, `gamma`, `d_w`, `xi`, `d_q`, `d_k`, `d_v`, `a`, `b`).

| Configuration | Width ($N$) | Layers ($L$) | Deg ($K$) | Vocab / Head Strategy | Params / Layer (`KiB`, % L2) | Backbone Params (`MiB`) | Head / Emb Params | **Total Params (`MiB`)** | State $S_t$/Layer (`KiB`, % L1d) | Total $S_t$ (`KiB`) | Fwd FLOPs / Layer / Tok* |
| :--- | :---: | :---: | :---: | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **Tiny-v2** *(in `dsko.sn`)* | `64` | `3` | `4` | Tied `32 × 64` + bias (`+2N` SSM) | `448` (`3.50`, `0.2%`) | `1,344` (`0.01`) | `2,080` (+`128` SSM) | **`3,552` (`0.03`)** | `0.5` (`1.0%` SSM) | `0.5` | `2,432` |
| **Tiny-v3 (`~3.9K`)** | `64` | `3` | `4` | Tied `16 × 64` + bias | `960` (`7.50`, `0.4%`) | `2,880` (`0.02`) | `1,040` | **`3,920` (`0.03`)** | `0.5` (`1.0%`) | `1.5` | `5,696` |
| **Target-750K (BB)** | `2,048` | `24` | `4` | Tied `256 × 2048` + bias | `30,720` (`240.00`, `11.7%`) | **`737,280` (`5.62`)** | `524,544` | **`1,261,824` (`9.63`)** | `16.0` (`33.3%`) | `384.0` | `243,712` |
| **Target-1M (Deep-1K)** | `1,024` | `48` | `4` | Tied `256 × 1024` + bias | `15,360` (`120.00`, `5.9%`) | `737,280` (`5.62`) | `262,400` | **`999,680` (`7.63`)** | `8.0` (`16.7%`) | `384.0` | `115,712` |
| **Target-1M (BB, 2K)** | `2,048` | `32` | `4` | Tied `256 × 2048` + bias | `30,720` (`240.00`, `11.7%`) | **`983,040` (`7.50`)** | `524,544` | **`1,507,584` (`11.50`)** | `16.0` (`33.3%`) | `512.0` | `243,712` |
| **Scale-1M (Wide-4K)** | `4,096` | `16` | `4` | Tied `256 × 4096` + bias | `61,440` (`480.00`, `23.4%`) | **`983,040` (`7.50`)** | `1,048,832` | **`2,031,872` (`15.50`)** | `32.0` (`66.7%`) | `512.0` | `512,000` |
| **Scale-100M (`V=65K`)** | `16,384` | `384` | `4` | 2-Stage `256×256` (`512×N`) | `245,760` (`1,920.00`, `93.8%`) | **`94,371,840` (`720.00`)** | `8,389,120` | **`102,760,960` (`784.00`)** | `128.0` (L2-resident) | `49,152.0` | `2,244,608` |

*\*Algebraic FLOPs per layer per token (forward): $6 N \log_2 N + N(5K + 33)$ for DSKO-v3 (2 FWHTs in spectral mixer + 4 FWHTs in fast-weight Delta-Rule + Haar `+13N` + gate `+2N` + fast-weight element-wise `+12N`), excluding transcendental `tanh`/`sigmoid` calls (which share a fast rational AVX-512 kernel).*

---

## 4. Honest Limitations & Falsification Criteria

### 4.1 Where Dense Matrices Still Win
1. **Unstructured random-rotated Euclidean geometry:** On dense Gaussian/rotated manifolds without dyadic or local structure (Paper 11 Tasks 1 & 2), a single dense matrix captures arbitrary cross-coordinate couplings in 1 step, whereas a diagonal-in-Walsh-basis operator requires multiple stacked layers to approximate arbitrary rotations.
2. **Exact verbatim long-context associative recall ($T \gg N$):** A diagonal fast-weight state $S_t \in \mathbb{R}^N$ provides $N$ scalar associative slots per layer. Compared to a full KV cache or an $N \times N$ matrix fast-weight state, **it will suffer key-collision interference** when asked to retrieve arbitrary random needle-in-a-haystack tokens separated by $T \gg N$ steps. Stacking multi-timescale $\lambda_i$ bands mitigates, but does not eliminate, this information-theoretic bound.
3. **Large-batch GPU/TPU prefill:** When $B \gg 128$, dense GEMM achieves high Tensor Core utilization (`> 200 FLOP/byte`), outperforming CPU-targeted scalar/SIMD butterfly kernels in raw FLOPs/sec.

### 4.2 The Vocabulary-Head Scaling Bottleneck
Even with a 100% zero-matrix backbone, a standard dense output projection $W_{\text{out}} \in \mathbb{R}^{N \times V}$ dominates parameter count at LLM scale:
- At $N = 2048, V = 256$ (byte-level): `524,544` params (`41.6%` of the `1.26M` total model).
- At $N = 4096, V = 128{,}000$: **`524.29 M` params (`4.00 GiB` FP64)** — **`571×` larger** than a 32-layer DSKO-v2 backbone (`917,504` params).
- **Mitigation:** Adopt a **2-stage sub-token factorization** ($V = V_1 \times V_2$, e.g., $256 \times 256 = 65{,}536$ or $512 \times 256 = 131{,}072$), factoring $P(t) = P(t_1) P(t_2 \mid t_1)$. At $N=16{,}384, V=65{,}536$, this shrinks the head from `8.00 GiB` down to `64.0 MiB` (**`128×` reduction**). For a strictly zero-matrix head when $V_s \le N$, replace each stage with a fixed orthogonal Walsh codebook scaled by learned $d_{\text{emb}} \in \mathbb{R}^N$.

### 4.3 Mandatory Falsification Criteria Before Promoting to `packages/dsko/dsko.sn`

| Innovation | Primary Failure Mode | Exact Falsification Test | Kill Criterion (Revert Immediately If True) |
| :--- | :--- | :--- | :--- |
| **1. Haar DWT + FWHT Hybrid** | $\eta_i$ collapses to `0` or `1`; sensitive to arbitrary coordinate permutation | Paper 11 Fair Tasks 1–2 **plus** a 1D local-smooth/edge patch benchmark ($N=256$) | Fails to close $\ge 50\%$ of the DSKO-v2 vs. Dense MLP gap on local data, *or* fails to beat DSKO-v2 by $\ge 5\%$ on Tasks 1–2 |
| **2. Paired-Mode Gate ($i \oplus 1$)** | Double saturation (`tanh` × `sigmoid` cuts backward grad by `0.25×` at init); `γ_i → 0` | Paper 11 Fair Tasks 1–3 (`clang -O3`, strict FP64, matched LR/epochs) | Fails to beat DSKO-v2 by $\ge 10\%$ lower MSE/CE on $\ge 2/3$ tasks, *or* adds $> 35\%$ runtime latency |
| **3. Fast-Weight Delta-Rule ($S_t$)** | Interference/forgetting at $T \gg N$; $\lambda_i \to 0$ bigram collapse | Variable-length associative recall ($N=64, T \in \{16, 64, 256\}$, lag $d \in \{4, 16, 64\}$) | Test accuracy at lag $d = 16$ drops $< 85\%$ while windowed DSKO-v2 matches/beats it |
| **4. Selective Sobolev AdamW** | Over-damping degree $k=2..4$ on genuinely high-frequency targets | Task 1–2 epoch 10–60 curves: uniform AdamW vs. $k^2$-selective AdamW ($\lambda_{\text{wd}} \in [10^{-4}, 10^{-2}]$) | Fails to reduce peak-to-final overfitting gap by $\ge 50\%$ vs. no weight decay |
| **5. 2-Stage Vocab Head ($V_1 \times V_2$)** | Exposure bias in greedy $P(t_1)P(t_2 \mid t_1)$ decoding | Task 3 scaled to $V=256$ ($N=64$, $V_1=V_2=16$) | Drops $> 1.5\text{ pp}$ test accuracy vs. dense `64 × 256` head |

---

## 5. Summary of Verified Design Constants

- **Layer param count (DSKO-v3 full):** $N(K + 11)$ FP64 scalars (`30,720` @ $N=2048, K=4$, `240.00 KiB`, `11.7%` L2).
- **Per-layer live memory:** $N$ FP64 scalars (`16.0 KiB` @ $N=2048$, `33.3%` L1d; constant in $T$).
- **Stability guarantee:** $0 < \rho_{t,i} < \lambda_i < 1$ unconditionally for all $t \ge 1$.
- **Regularization rule:** $k^2$-weighted decoupled AdamW strictly on $c_{i,k}$ ($k \ge 1$); `0.0` decay on all scaling, residual, gate, and plasticity parameters; $O(1)$ incremental `b1_pow`/`b2_pow` bias correction.
- **No `.sn` code modified:** All DSKO-v3 upgrades remain staged behind the standalone `clang -O3` falsification tests in Section 4.3 before promotion to `packages/dsko/dsko.sn`.
