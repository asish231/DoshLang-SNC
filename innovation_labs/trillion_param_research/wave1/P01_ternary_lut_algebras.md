# P01: Bit-Plane Ternary / 1-Bit LUT Algebras for 1-Trillion-Parameter Post-Matrix AI

**Role:** Wave-1 Proposer P01 (Ternary / 1-Bit Bit-Plane & LUT Algebras)  
**Target Scale:** $N = 10^{12}$ (1T) dense parameters (with MoE/active-parameter caveats noted)  
**Target Substrate:** SNlang / DoshLang-SNC (`region`, `lane_alloc`, existing AVX-512 `fwht_f64`, proposed AVX-512 `vpshufb`/`vpdpbusd` LUT intrinsics)  
**Status:** Wave-1 Research Proposal (read-only architecture spec; no compiler/runtime code modified)

---

## 0. Architectural Thesis

At $N = 10^{12}$ parameters, floating-point matrix multiplication is thermodynamically and economically dominated by **weight movement**, not arithmetic: reading a dense BF16 1T model once per decode token ($B = 1$) moves $2{,}000\text{ GB}$ and burns $\sim 60.0\text{ J/token}$ in HBM3e energy versus only $\sim 0.60\text{ J/token}$ for $10^{12}$ FP16 FMAs ($100{:}1$ energy skew).

We propose **Hadamard-Rotated Bit-Plane Ternary LUT Algebra (HR-T-MAC)**, replacing every dense linear projection $Y = W X$ with:
1. An $O(d \log d)$ **Fast Walsh-Hadamard Transform (FWHT)** incoherence rotation on activations (and weights at pack time),
2. **Weight storage strictly in ternary/binary bit-planes** $W_q \in \{-1, 0, +1\}^{m \times k}$ (either **I2_S** 2-bit sign+mask planes at $2.125\text{ b/p}$ or **TL2/Base-3** 5-trits-per-byte packing at $1.725\text{ b/p}$, plus an optional 1-bit **XNOR/Hadamard** tier at $1.125\text{ b/p}$),
3. **Zero-multiplication inner loops** via **T-MAC group-wise activation lookup tables** (`vpshufb` over 16-entry `int8` partial-sum tables in registers) or **I2_S sign-masked accumulation** (`vpdpbusd` / `vpsignb`).

At $B = 1$, this reduces 1T dense weight footprint from **$2{,}000\text{ GB}$ (BF16)** to **$215.6\text{–}265.6\text{ GB}$** ($7.5\times\text{–}9.3\times$ reduction; **2× B200-192GB** or **3–4× H100-80GB** instead of 25× H100), and cuts HBM3e energy per token from **$60.0\text{ J}$** to **$6.47\text{–}7.97\text{ J}$**.

---

## 1. Exact Mathematical Operator

### 1.1 Forward Operator: Hadamard-Rotated Ternary LUT Projection

Consider a linear layer with input activation $x \in \mathbb{R}^k$ (assume $k = 2^r$, e.g., $k = d = 16{,}384$) and latent master weight $W \in \mathbb{R}^{m \times k}$.

**Step 1 — Randomized Walsh-Hadamard Incoherence Rotation.**  
Let $H_k \in \{-1, +1\}^{k \times k}$ be the unnormalized Sylvester-Hadamard matrix ($H_k^\top H_k = k I_k$), and let $D = \operatorname{diag}(s_1, \dots, s_k)$ with fixed Rademacher signs $s_j \in \{-1, +1\}$. Define the orthogonal rotation:
$$R = \frac{1}{\sqrt{k}} H_k D, \qquad R^\top R = I_k.$$
Because $R$ is orthogonal, $W x = (W R^\top)(R x) = \widetilde{W} \widetilde{x}$.
- **Activation rotation:** $\widetilde{x} = R x$ costs $k \log_2 k$ adds/subs plus $k$ sign flips and one scalar $1/\sqrt{k}$ fold into the quantization scale. For $k = 16{,}384$, $k \log_2 k = 229{,}376$ ops vs. $k^2 = 2.68 \times 10^8$ dense MACs (**$0.0854\%$** overhead).
- **Important clipping caveat** (documented in `innovation_labs/matrix_research/05_hadamard_walsh_fastfood_projections.md`): Hadamard rotation Gaussianizes outliers, which helps INT4 dramatically, **but hurts unclipped max-abs ternary quantization** because spreading a spike inflates the max-abs zero-zone relative to the RMS bulk. Therefore, we MUST pair Hadamard rotation with **clipped RMS/Gaussian-optimal thresholding** (below), not raw absmax.

**Step 2 — Weight Quantization to Bit-Plane Ternary ($\{-1, 0, +1\}$).**  
For each group $g$ of size $G$ (default $G = 128$, or per-row $G = k$) of rotated weights $\widetilde{w} \in \mathbb{R}^G$:
$$\gamma_w = \alpha_{\mathrm{opt}} \cdot \frac{1}{G} \sum_{j=1}^{G} |\widetilde{w}_j| \quad \text{or} \quad \alpha_{\mathrm{G}} \cdot \sqrt{\frac{1}{G}\sum_{j=1}^{G} \widetilde{w}_j^2},$$
where for a Gaussianized rotated weight $\mathcal{N}(0, \sigma^2)$ the MSE-optimal symmetric ternary threshold/step ratio is $\tau^* \approx 0.612\,\sigma$ with reconstruction scale $\gamma_w \approx 1.224\,\sigma$. Define:
$$q_j = \operatorname{clip}\!\left(\operatorname{round}\!\left(\frac{\widetilde{w}_j}{\gamma_w}\right),\,-1,\,+1\right) \in \{-1, 0, +1\}.$$
**Bit-Plane Decomposition (Dual 1-Bit Planes, I2_S-compatible):**  
Encode $q_j$ into two binary planes $(P^+, P^-) \in \{0, 1\}^G \times \{0, 1\}^G$ with mutual exclusion $P^+_j \cdot P^-_j = 0$:
$$P^+_j = \mathbb{I}[q_j = +1], \qquad P^-_j = \mathbb{I}[q_j = -1], \qquad q_j = P^+_j - P^-_j.$$
Equivalently, in sign+magnitude form: $m_j = \mathbb{I}[q_j \neq 0]$ (active mask plane) and $s_j = \mathbb{I}[q_j = -1]$ (sign plane).

For **TL2 / Base-3 Dense Packing** (cold/bandwidth-bound inference): $3^5 = 243 \le 256 = 2^8$, so 5 ternary weights pack into 1 byte ($1.600\text{ b/p}$ payload, **$1.725\text{ b/p}$** with FP16 scale per $G=128$ group).

**Step 3 — Activation Quantization (Per-Token Dynamic INT8 / Group-Wise).**  
Quantize rotated activations $\widetilde{x}$ to symmetric INT8:
$$\eta_x = \frac{\max_j |\widetilde{x}_j|}{127}, \qquad \widehat{x}_j = \operatorname{clip}\!\left(\operatorname{round}\!\left(\frac{\widetilde{x}_j}{\eta_x}\right),\,-127,\,+127\right) \in \mathbb{Z}_{[-127, 127]}.$$

**Step 4 — Multiplication-Free LUT Inner Product (T-MAC / Group Size $g$).**  
Partition the inner dimension $k$ into $k / g$ micro-groups of $g$ weights (typically $g = 4$ for 16-entry `vpshufb` register LUTs in 1-bit mode, or $g = 2\text{–}3$ for ternary with $3^2 = 9$ or $3^3 = 27$ states; for `vpshufb` 16-entry tables on dual bit-planes, $g = 4$ requires **one lookup per bit-plane**, subtracted).

For each micro-group $t \in \{0, \dots, k/g - 1\}$ with $g = 4$, precompute **once per activation token/row** the 16-entry signed `int8` (or split `int16`) partial-sum table $T_t \in \mathbb{Z}^{16}$:
$$T_t[b] = \sum_{\ell=0}^{g-1} b_\ell \cdot \widehat{x}_{t g + \ell}, \qquad b = \sum_{\ell=0}^{g-1} b_\ell 2^\ell \in \{0, \dots, 15\}, \; b_\ell \in \{0, 1\}.$$
Wait: the dot product of a ternary subvector $q_{t} = P^+_t - P^-_t$ with $\widehat{x}_t$ is **exact** using two 4-bit indices $b^+_t = \sum_{\ell=0}^{3} P^+_{tg+\ell} 2^\ell$ and $b^-_t = \sum_{\ell=0}^{3} P^-_{tg+\ell} 2^\ell$:
$$y_i = \gamma_{w,i}\,\eta_x \left( \sum_{t=0}^{k/g - 1} \Big( T_t[b^+_{i,t}] - T_t[b^-_{i,t}] \Big) \right).$$
*(Overflow guard: if $\widehat{x} \in [-127, 127]$ and $g=4$, $\max |T_t[b]| = 508 > 127$, so either shift $\widehat{x}$ to 4-bit/6-bit, split $T_t$ into `(hi, lo)` `int8` halves for `vpshufb`, or accumulate pairs in `int16` via `vpdpbusd`/horizontal widen.)*

Notice there are **zero multiplications** anywhere in the $O(m k)$ inner loop; the only FP multiplications are the $m$ epilogue rescalings by $\gamma_{w,i}\,\eta_x$ ($O(m)$).

---

### 1.2 Backward Differential: STE, Clipped STE, and Quantized Backward

Because $Q_\gamma(\widetilde{w}) = \gamma \operatorname{clip}(\operatorname{round}(\widetilde{w}/\gamma), -1, +1)$ is piecewise constant with derivative $0$ a.e. (and Dirac impulses at half-integer transitions), the exact gradient does not exist. We define a **clipped Straight-Through Estimator (cSTE)** with explicit scale-factor gradient for latent master weights $\widetilde{W} \in \mathbb{R}^{m \times k}$ (maintained in FP32 or stochastic-rounded BF16 during QAT):

Given upstream gradient $g_y = \partial \mathcal{L} / \partial y \in \mathbb{R}^m$:

1. **Input-Activation Gradient (Quantized Ternary Backward — no FP matmul):**
   $$\frac{\partial \mathcal{L}}{\partial \widetilde{x}} = \left(\frac{\partial \mathcal{L}}{\partial y} \odot \gamma_w\right) W_q = \widetilde{g}_y W_q, \qquad \frac{\partial \mathcal{L}}{\partial x} = R^\top \frac{\partial \mathcal{L}}{\partial \widetilde{x}} = \frac{1}{\sqrt{k}} D H_k \frac{\partial \mathcal{L}}{\partial \widetilde{x}}.$$
   Because $W_q \in \{-1, 0, +1\}^{m \times k}$, the $dX$ backward pass **also** uses the exact same ternary bit-plane LUT algebra (on transposed packed bit-planes or on-the-fly unpack).

2. **Weight-Scale Gradient ($\gamma_{w,g}$):**  
   Using the STE identity $\partial Q_\gamma(u) / \partial \gamma = q_u - u/\gamma$ on the unclipped region and $\pm 1$ on the clipped region (LSQ/LSQ+ form):
   $$\frac{\partial \mathcal{L}}{\partial \gamma_{w,g}} = \sum_{i, j \in g} \left(g_{y,i} \eta_x \widehat{x}_j\right) \cdot \begin{cases} q_{i,j} - \dfrac{\widetilde{w}_{i,j}}{\gamma_{w,g}}, & |\widetilde{w}_{i,j}| \le 1.5\,\gamma_{w,g}, \\[6pt] \operatorname{sign}(\widetilde{w}_{i,j}), & |\widetilde{w}_{i,j}| > 1.5\,\gamma_{w,g}. \end{cases}$$

3. **Latent Master-Weight Gradient ($\widetilde{W}$, Clipped STE):**
   $$\frac{\partial \mathcal{L}}{\partial \widetilde{w}_{i,j}} \approx \underbrace{\mathbb{I}\!\left[|\widetilde{w}_{i,j}| \le \kappa\,\gamma_{w,g}\right]}_{\text{cSTE gate, }\kappa = 1.5} \cdot \left(g_{y,i} \cdot \widetilde{x}_j\right),$$
   where we also support a **smooth-annealed Surrogate** $\psi'_\beta(u) = \frac{\beta}{2}\operatorname{sech}^2(\beta(u - 0.5)) + \frac{\beta}{2}\operatorname{sech}^2(\beta(u + 0.5))$ during late-stage convergence when pure hard-cSTE oscillates at the $\pm 0.5\,\gamma_w$ boundary.

4. **Optimizer Update:**  
   Master weights $\widetilde{W}$ are updated in high precision via AdamW (or 8-bit AdamW with stochastic rounding):
   $$\widetilde{W}^{(t+1)} = \widetilde{W}^{(t)} - \eta_t \left(\frac{\hat{m}^{(t)}}{\sqrt{\hat{v}^{(t)}} + \epsilon} + \lambda \widetilde{W}^{(t)}\right),$$
   and re-quantized into $(P^+, P^-)$ bit-planes before the next forward step.

**Exact Variance Bound (Inner Product):**  
For ternary $q_{i,j} \in \{-1,0,+1\}$ with zero-fraction $p_0 = P(q = 0)$ and zero-mean activations $\widetilde{x}_j$ of variance $\sigma_x^2$:
$$\operatorname{Var}\!\left(\sum_{j=1}^k q_{i,j}\widetilde{x}_j\right) = k(1 - p_0)\sigma_x^2 \implies \text{RMSNorm/init scaling factor} = \frac{1}{\sqrt{k(1 - p_0)}}.$$

---

## 2. Exact 1-Trillion-Parameter Physics ($N = 10^{12}$, Dense)

All numbers below are verified arithmetically for a **1T-parameter dense model** ($N = 10^{12}$). Decimal GB ($10^9\text{ B}$) is primary; GiB ($2^{30}\text{ B}$) is given in parentheses where helpful.

### 2.1 Weight Footprint & Inference Hardware Count

| Format | Effective bits/param | 1T Weight Footprint | vs. BF16 | Min H100-80GB | Min B200-192GB | Min Latency @ $B=1$ (on min H100s @ 3.35 TB/s) |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **BF16 / FP16 (baseline)** | $16.000$ | **$2{,}000.00\text{ GB}$** ($1{,}862.65\text{ GiB}$) | $1.00\times$ | 25 GPUs | 11 GPUs | $23.88\text{ ms/tok}$ |
| **FP8 (E4M3/E5M2)** | $8.000$ | **$1{,}000.00\text{ GB}$** ($931.32\text{ GiB}$) | $2.00\times$ | 13 GPUs | 6 GPUs | $22.96\text{ ms/tok}$ |
| **INT4 ($G=128$)** | $4.125$ | **$515.62\text{ GB}$** ($480.21\text{ GiB}$) | $3.88\times$ | 7 GPUs | 3 GPUs | $21.99\text{ ms/tok}$ |
| **I2_S Dual Bit-Plane ($G=128$)** | $2.125$ | **$265.62\text{ GB}$** ($247.38\text{ GiB}$) | **$7.53\times$** | **4 GPUs** | **2 GPUs** | **$19.82\text{ ms/tok}$** |
| **I2_S Dual Bit-Plane (row, $d=16384$)** | $2.001$ | **$250.12\text{ GB}$** ($232.94\text{ GiB}$) | **$8.00\times$** | **4 GPUs** | **2 GPUs** | $18.67\text{ ms/tok}$ |
| **TL2 / Base-3 (5 trits/B, $G=128$)** | $1.725$ | **$215.62\text{ GB}$** ($200.82\text{ GiB}$) | **$9.28\times$** | **3 GPUs** | **2 GPUs** | **$21.46\text{ ms/tok}$** |
| **Shannon Ternary ($\log_2 3$)** | $1.585$ | **$198.12\text{ GB}$** ($184.51\text{ GiB}$) | **$10.09\times$** | 3 GPUs | 2 GPUs | $19.71\text{ ms/tok}$ |
| **1-Bit Binary (XNOR/Hadamard, $G=128$)** | $1.125$ | **$140.62\text{ GB}$** ($130.97\text{ GiB}$) | **$14.22\times$** | **2 GPUs** | **1 GPU** | $20.99\text{ ms/tok}$ |

*Note:* 1-Bit Binary fits on a **single B200-192GB** (leaving $\sim 51\text{ GB}$ for KV cache + activations), and TL2/I2_S fit on **two B200-192GB** GPUs!

### 2.2 DRAM / HBM Energy per Token ($B = 1$, Dense 1T Active)

Assumptions (4nm-class technology, order-of-magnitude physical anchors):
- **HBM3e transfer energy:** $30\text{ pJ/B}$ ($3.75\text{ pJ/bit}$)
- **DDR5 transfer energy:** $100\text{ pJ/B}$ ($12.5\text{ pJ/bit}$)
- **Compute energy:** BF16 FMA $\approx 0.60\text{ pJ/FMA}$; INT8/16 add-only $\approx 0.02\text{ pJ/add}$; T-MAC $g=4$ LUT lookup+add $\approx 0.05\text{ pJ/lookup}$ ($0.0125\text{ pJ/param}$).

| Format | Bytes Read / Token | HBM3e Energy / Token | DDR5 Energy / Token | Compute Energy / Token | Memory : Compute Energy Ratio (HBM3e) |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **BF16 baseline** | $2{,}000.00\text{ GB}$ | **$60.00\text{ J}$** | $200.00\text{ J}$ | $0.600\text{ J}$ | **$100{:}1$** |
| **FP8** | $1{,}000.00\text{ GB}$ | **$30.00\text{ J}$** | $100.00\text{ J}$ | $\sim 0.30\text{ J}$ | $100{:}1$ |
| **I2_S ($2.125\text{ b/p}$)** | $265.62\text{ GB}$ | **$7.97\text{ J}$** | $26.56\text{ J}$ | **$0.020\text{ J}$** | **$398{:}1$** |
| **TL2 Base-3 ($1.725\text{ b/p}$)** | $215.62\text{ GB}$ | **$6.47\text{ J}$** | $21.56\text{ J}$ | **$0.0125\text{ J}$** | **$518{:}1$** |
| **1-bit + $G=128$ ($1.125\text{ b/p}$)** | $140.62\text{ GB}$ | **$4.22\text{ J}$** | $14.06\text{ J}$ | $\sim 0.010\text{ J}$ | $422{:}1$ |

**Critical physics takeaway:** Eliminating FP16 multiplication directly saves only **$\sim 0.58\text{ J/tok}$**, whereas compressing weights from $16\text{ b/p}$ to $1.725\text{–}2.125\text{ b/p}$ saves **$52.0\text{–}53.5\text{ J/tok}$** ($\sim 99\%$ of the total energy reduction at $B = 1$!).

### 2.3 Arithmetic Intensity & Roofline Break-Even

On an H100 SXM ($989\text{ TFLOP/s}$ BF16 peak, $3.35\text{ TB/s}$ HBM3e peak), ridge point $\mathcal{I}^* = 295\text{ FLOP/B}$:
- **BF16:** $0.50\text{ MACs/B}$ ($1.00\text{ OP/B}$) at $B = 1 \implies$ compute-bound only for $B \ge \mathbf{295}$.
- **I2_S ($2.125\text{ b/p}$):** $3.76\text{ MACs/B}$ ($7.53\text{ OPs/B}$) at $B = 1 \implies$ hits H100 ridge point at $B \approx \mathbf{39}$ (assuming hypothetical equivalent op throughput; real unpack-bound software kernels degrade earlier).
- **TL2 ($1.725\text{ b/p}$):** $4.64\text{ MACs/B}$ ($9.28\text{ OPs/B}$) at $B = 1 \implies$ ridge point at $B \approx \mathbf{32}$.

### 2.4 AllReduce Communication Cost Across a Cluster ($P = 128$ Ranks)

For Ring AllReduce across $P = 128$ ranks, each rank sends/receives $V = \frac{2(P-1)}{P} S = 1.9844\,S$ bytes per step:

| Gradient Payload Format | Payload $S$ (1T) | Ring Volume $V$ | Time @ $400\text{ GB/s}$ (NVLink/IB NDR) | Time @ $50\text{ GB/s}$ (400G RoCE) |
| :--- | :---: | :---: | :---: | :---: |
| **BF16 grad ($16\text{ b/p}$)** | $2{,}000.0\text{ GB}$ | $3{,}968.8\text{ GB}$ | **$9.92\text{ s}$** | $79.38\text{ s}$ |
| **FP8 grad ($8\text{ b/p}$)** | $1{,}000.0\text{ GB}$ | $1{,}984.4\text{ GB}$ | **$4.96\text{ s}$** | $39.69\text{ s}$ |
| **I2_S 2-bit grad ($2.125\text{ b/p}$, EF)** | $265.6\text{ GB}$ | $527.1\text{ GB}$ | **$1.32\text{ s}$** | $10.54\text{ s}$ |
| **1-bit Error-Feedback sign ($1.0\text{ b/p}$)** | $125.0\text{ GB}$ | $248.0\text{ GB}$ | **$0.62\text{ s}$** | $4.96\text{ s}$ |

*Caveat:* Compressing gradients to 1–2 bits **requires local Error Feedback (EF)** residuals $e_r \leftarrow g_r + e_r - \hat{g}_r$, which adds back **$2\text{ B/p}$ ($2\text{ TB}$ cluster-wide)** of optimizer memory unless fused into the AdamW momentum state.

### 2.5 Training State Memory & Compute vs. Inference

- **Dense Training Compute ($D = 20\text{T}$ tokens):** Standard rule gives $6 N D = \mathbf{1.20 \times 10^{26}}$ operations ($2ND$ fwd, $2ND$ $dX$, $2ND$ $dW$).
  - Forward ($2ND$) and $dX$ ($2ND$) use ternary bit-plane LUTs (**$66.7\%$** of total matmuls).
  - Weight gradient $dW = g_y^\top \widetilde{x}$ (**$33.3\%$** of matmuls) **cannot** be naively binarized/ternarized without severe convergence loss; it remains FP8/BF16 unless using stochastic unbiased quantization + EF.
- **Training State Memory ($N = 10^{12}$, Dense):**
  - Standard BF16 AdamW ($16\text{ B/p}$): **$16.00\text{ TB}$** ($16{,}000\text{ GB}$).
  - Ternary QAT + FP32 master + FP32 AdamW ($W_{\mathrm{fp32}} + m_{\mathrm{fp32}} + v_{\mathrm{fp32}} + G_{\mathrm{bf16}} + W_{\mathrm{I2S}} = 14.266\text{ B/p}$): **$14.27\text{ TB}$** (**only $10.8\%$ memory saved**!).
  - Ternary QAT + BF16 master (stochastic round) + 8-bit AdamW + 2-bit packed grad ($4.531\text{ B/p}$): **$4.53\text{ TB}$** ($3.5\times$ reduction — **mandatory** if training memory is constrained).

---

## 3. Mapping to SNlang / DoshLang-SNC

### 3.1 Existing Primitives vs. Required Layer-0 Additions

| Component | Status in `DoshLang-SNC` Today | Exact Repo Reference |
| :--- | :--- | :--- |
| Zero-GC Arena (`region { lane_alloc(...) }`) | **Exists** | `packages/dsko/dsko.sn` lines 174, 278, 1803, 1915 |
| `fwht_f64(ptr, n)` (AVX-512F + AVX2 + scalar) | **Exists** *(unnormalized!)* | `compiler/runtime.c:13032–13170`, `compiler/src/llvm.rs:699` |
| `tmac_build_lut_i8(x_q, lut_out, k)` | **Proposed Layer-0 builtin** | Needs addition to `compiler/runtime.c` + `llvm.rs` |
| `tmac_dot_dual_bp_avx512(p_pos, p_neg, lut, k)` | **Proposed Layer-0 builtin** | Uses AVX-512VBMI/BW `_mm512_shuffle_epi8` (`vpshufb`) |
| `i2s_dot_vpdpbusd_avx512(w_i2s, x_i8, k)` | **Proposed Layer-0 builtin** | Uses AVX-512 VNNI `_mm512_dpbusd_epi32` (`vpdpbusd`) |

> **Verified Implementation Detail:** `sn_fwht_f64_avx512` in `compiler/runtime.c:13032` computes the **unnormalized** butterfly `u ± v` with `_mm512_add_pd` / `_mm512_sub_pd` for `h >= 8`. Callers MUST fold $1/\sqrt{k}$ into the activation quantization scale $\eta_x$ (or multiply by $1/\sqrt{k}$ once outside the butterfly).

### 3.2 Idiomatic SNlang Kernel Blueprint

```sn
// P01 HR-T-MAC Linear Projection (Zero-GC region + existing fwht_f64 + proposed LUT intrinsics)
fn hr_tmac_linear_row(
    ptr x_f64,        // input activation [k], power-of-2 length (e.g. 16384)
    ptr signs_f64,    // fixed Rademacher D = ±1 [k]
    ptr w_pos_bp,     // packed 4-bit-nibble P^+ bit-plane [m, k/8] bytes
    ptr w_neg_bp,     // packed 4-bit-nibble P^- bit-plane [m, k/8] bytes
    ptr gamma_w,      // per-row/group scale [m]
    ptr y_out,        // output [m] f64
    int m,
    int k
) {
    int groups = k / 4          // micro-group g = 4 -> 16-entry LUT per group
    region {
        ptr x_rot  = lane_alloc(0, k * 8)       // contiguous f64 scratch
        ptr x_q8   = lane_alloc(0, k)           // symmetric int8 quantized
        ptr lut_lo = lane_alloc(0, groups * 16) // int8 low-byte LUT for vpshufb
        ptr lut_hi = lane_alloc(0, groups * 16) // int8 high-byte LUT for vpshufb

        // 1. Copy & Rademacher sign-flip, then Layer-0 AVX-512 FWHT (unnormalized!)
        for i in 0..k {
            store_f64(x_rot, i, load_f64(x_f64, i) * load_f64(signs_f64, i))
        }
        fwht_f64(x_rot, k)

        // 2. Dynamic INT8 quantization (folds 1/sqrt(k) into eta_x)
        float eta_x = quantize_i8_absmax_scaled(x_rot, x_q8, k, 1.0 / sqrt(k))

        // 3. Build T-MAC 16-entry partial-sum LUTs once for all m rows (amortized O(k))
        //    Proposed Layer-0 intrinsic: splits int16 sums [-508, +508] into (lut_lo, lut_hi)
        tmac_build_lut_g4_split_i8(x_q8, lut_lo, lut_hi, groups)

        // 4. Zero-multiplication inner loop over m output rows using vpshufb
        //    acc = sum_t (T_t[b_pos] - T_t[b_neg])
        for row in 0..m {
            int acc = tmac_dot_dual_bp_avx512(
                w_pos_bp + row * (k / 8),
                w_neg_bp + row * (k / 8),
                lut_lo,
                lut_hi,
                groups
            )
            store_f64(y_out, row, (acc as float) * load_f64(gamma_w, row) * eta_x)
        }
    }
}
```

**Register-Resident Inner Loop (Proposed C/LLVM Lowering):**
- **Path A (`vpshufb` T-MAC, g=4, dual bit-plane):** Load 64 bytes of `P+` nibbles and 64 bytes of `P-` nibbles (`128 B` = 256 ternary weights). For each 16-byte lane in `__m512i`, execute `_mm512_shuffle_epi8(lut_lo, nib_pos)` and `_mm512_shuffle_epi8(lut_lo, nib_neg)`, subtract, accumulate in `int16`/`int32`. **Throughput bound:** 2 `vpshufb` instructions per 16 bytes of LUT lane.
- **Path B (`vpdpbusd` I2_S, AVX-512 VNNI):** When batch size $B \ge 8$ (or on VNNI-equipped Xeon/EPYC), unpack 2-bit ternary weights into signed/unsigned bytes with constant bias offset and issue `_mm512_dpbusd_epi32` (64 byte-MACs/instruction). Beats `vpshufb` once $B$ is large enough that weight-unpack amortizes across the batch.

---

## 4. Honest Weak Spots & Attack Vectors for Wave-2 Critics

Wave-2 Critics should attack the following **concrete failure modes**:

1. **The Training Precision & Memory Wall:**  
   Ternary weights shrink *inference* by $7.5\times\text{–}9.3\times$, **not training**. Standard QAT keeps FP32 master weights + AdamW moments ($14.27\text{ TB}$ vs. $16.00\text{ TB}$ BF16 — only $10.8\%$ savings). Dropping to BF16 master + 8-bit AdamW ($4.53\text{ TB}$) risks **dead-zone stalling**, where small gradient updates round to zero before crossing the $\pm 0.5\,\gamma_w$ ternary flip threshold.
2. **STE Gradient Bias & Oscillation Near Threshold:**  
   The straight-through estimator treats a discontinuous staircase as identity, creating **systematic bias** for weights near $|\widetilde{w}| \approx 0.5\,\gamma_w$ and $1.5\,\gamma_w$. At 1T scale over $20\text{T}$ tokens, small per-layer bias compounds into optimization instability, weight-sign chattering, and degraded in-context learning / needle-in-a-haystack recall unless heavily tuned (learning-rate cooldown, weight decay decoupling).
3. **Memory-Bandwidth Bound at $B = 1$ (Compute Elimination Paradox):**  
   At $B = 1$ on HBM3e, energy is **$398{:}1$ to $518{:}1$** dominated by DRAM reads ($6.47\text{–}7.97\text{ J/tok}$) over ALU ops ($0.0125\text{–}0.020\text{ J/tok}$). A critic can rightly argue that **pure sparsity / MoE (active parameters $N_{\mathrm{act}} \ll 10^{12}$)** beats dense ternary LUTs by an order of magnitude on both Joules/token and latency/token.
4. **Dual Bit-Plane Overhead vs. Base-3 Packing:**  
   Dual bit-plane `vpshufb` (Path A) stores **2.00 bits/param** (vs. $\log_2 3 = 1.585\text{ b/p}$ Shannon limit) and wastes the $(P^+=1, P^-=1)$ state ($25\%$ code-space waste). Meanwhile, TL2/Base-3 packing ($1.60\text{ b/p}$) breaks power-of-2 SIMD lane alignment and incurs LUT-gather stalls on L1d ports if decoded naively.
5. **Stock GPU / TPU Hardware Mismatch:**  
   Modern H100/B200 Tensor Cores have native FP16/BF16/FP8 systolic MMA but **no native ternary add/sub or `vpshufb` LUT instructions**. At compute-bound prefill ($B \ge 32\text{–}64$), software bit-plane unpacking overhead cancels out arithmetic savings and runs *slower* than native FP8 Tensor Cores.
6. **Hadamard Outlier / Clipping Sensitivity & PTQ Failure:**  
   Pure Hadamard rotation *worsens* unclipped max-abs ternary MSE. It requires optimal Gaussian clipping **and QAT from scratch** — post-training quantization (PTQ) of an existing FP16 1T model directly to ternary suffers catastrophic perplexity collapse.
7. **Gradient AllReduce vs. Error-Feedback Memory:**  
   Claiming $0.62\text{ s}$ Ring AllReduce via 1-bit sign gradients omits the **$2\text{ TB}$** local error-feedback residual buffer required to prevent gradient bias divergence.
8. **SNlang `fwht_f64` Precision Overhead:**  
   The existing `sn_fwht_f64` runtime operates in **FP64** (`double`, 8 B/elem), costing $4\times$ more memory bandwidth and $2\times$ fewer SIMD lanes per vector than FP32/INT16 FWHT. A production 1T runtime must add `fwht_f32` / `fwht_i16` before `fwht_f64` becomes non-bottleneck.

---

## 5. Summary Ledger of Key 1T Metrics

| Metric | BF16 Baseline | P01: I2_S Dual Bit-Plane ($G=128$) | P01: TL2 Base-3 ($G=128$) |
| :--- | :---: | :---: | :---: |
| Weight Footprint ($N = 10^{12}$) | $2{,}000.00\text{ GB}$ | **$265.62\text{ GB}$** ($7.53\times$ smaller) | **$215.62\text{ GB}$** ($9.28\times$ smaller) |
| Min GPUs (H100-80GB / B200-192GB) | $25\text{ / }11$ | **$4\text{ / }2$** | **$3\text{ / }2$** |
| HBM3e Energy / Token @ $B=1$ | $60.00\text{ J}$ | **$7.97\text{ J}$** | **$6.47\text{ J}$** |
| Compute Energy / Token (dense 1T) | $0.600\text{ J}$ | **$0.020\text{ J}$** | **$0.0125\text{ J}$** |
| Training State Memory (FP32 AdamW) | $16.00\text{ TB}$ | $14.27\text{ TB}$ ($4.53\text{ TB}$ w/ BF16+8b AdamW) | — |
| Ring AllReduce ($P=128$, $400\text{ GB/s}$) | $9.92\text{ s}$ | $1.32\text{ s}$ (2-bit EF) / $0.62\text{ s}$ (1-bit EF) | — |
| FWHT Rotation Overhead ($d=16384$) | — | **$0.0854\%$** of dense MACs | **$0.0854\%$** of dense MACs |
