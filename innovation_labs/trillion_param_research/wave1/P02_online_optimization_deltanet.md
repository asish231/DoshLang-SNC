# Wave-1 Proposal P02 — Householder-DeltaNet-1T: Multi-Head Rank-$k$ Householder / Gated DeltaNet & Online Optimization-as-Layers

**Program:** 1-Trillion-Parameter Post-Matrix AI Research Marathon (`DoshLang-SNC` / `snc 0.3.1`)  
**Proposer:** P02 — Online Optimization, Test-Time Training (TTT), Gated DeltaNet & DeltaProduct  
**Status:** Wave-1 Proposal (Open for Wave-2 Adversarial Peer Review)  
**Target Scale:** **0.986T total / 116.19B active parameters** (`11.78%` sparsity)  
**Core Thesis:** Replace static $O(T^2)$ matrix-attention blocks with **online optimization layers** whose hidden state is an L1d-resident fast-weight matrix $S_t^{(h)} \in \mathbb{R}^{32 \times 32}$ updated at every token by a **gated rank-$k$ Householder delta rule** (generalizing DeltaNet, Gated DeltaNet, DeltaProduct, and TTT-Linear with optional Newton-Schulz orthogonalization), yielding **$O(1)$ recurrent state (48.00 MiB BF16 / 96.00 MiB FP32)** at $T = 1{,}048{,}576$ tokens—**1,798×–51,150× smaller** than Transformer KV caches.

---

## 1. Exact Mathematical Operator

### 1.1 From Static Attention to Online Optimization-as-Layers

Standard scaled dot-product attention stores all past $(k_i, v_i)$ pairs and solves a nonparametric Nadaraya–Watson kernel regression at every decode step, paying $O(T \cdot d)$ memory and compute per token. Instead, each sequence-mixer head $h \in \{1,\dots,H\}$ maintains a **parametric fast-weight memory** $S_t^{(h)} \in \mathbb{R}^{d_v \times d_k}$ ($d_k = d_v = 32$) that minimizes the online associative-memory objective:

$$\mathcal{L}_t^{(h)}(S) = \frac{1}{2} \left\| S k_t^{(h)} - v_t^{(h)} \right\|_2^2 + \frac{\lambda_t^{(h)}}{2} \| S \|_F^2$$

A single step of **decayed online gradient descent (GD)** with multiplicative forget gate $\alpha_t^{(h)} \in (0, 1]$ and learning rate (write strength) $\beta_t^{(h)} \in (0, 2]$ yields the **Gated Delta Rule** (Yang et al., 2024; Schlag et al., 2021):

$$S_t^{(h)} = \alpha_t^{(h)} S_{t-1}^{(h)} - \beta_t^{(h)} \left(\alpha_t^{(h)} S_{t-1}^{(h)} k_t^{(h)} - v_t^{(h)}\right) (k_t^{(h)})^\top = \alpha_t^{(h)} S_{t-1}^{(h)} \underbrace{\left(I - \beta_t^{(h)} k_t^{(h)} (k_t^{(h)})^\top\right)}_{\text{Generalized Householder matrix } H_t^{(h)}} + \beta_t^{(h)} v_t^{(h)} (k_t^{(h)})^\top$$

where keys are unit-normalized ($\|k_t^{(h)}\|_2 = 1$, enforced via $\ell_2$-norm after short causal depthwise convolution + SiLU).

**Spectral stability invariant:** Because $\|k_t^{(h)}\|_2 = 1$, the eigenvalues of $H_t^{(h)} = I - \beta_t^{(h)} k_t^{(h)}(k_t^{(h)})^\top$ are $1$ (multiplicity $d_k - 1$) and $1 - \beta_t^{(h)}$ (multiplicity $1$). Thus:
- $\beta_t \in (0, 1]$: soft projection / erasure ($H_t$ positive semi-definite, non-expansive $\|H_t\|_2 = 1$).
- $\beta_t = 1$: exact orthogonal projection onto $k_t^\perp$ (perfect key overwrite).
- $\beta_t \in (1, 2]$: **reflection** across $k_t^\perp$ (strictly unitary at $\beta_t = 2$, enabling negative eigenvalues and **state-tracking of non-abelian permutations / parity**, which standard diagonal SSMs and $\beta_t \in (0,1]$ DeltaNet cannot express).

### 1.2 Rank-$k$ Householder Product (DeltaProduct / Multi-Step Inner Loop)

A single rank-1 Householder reflection per token limits the state transition matrix to rank-1 perturbations of $\alpha_t I$. In **Householder-DeltaNet-1T**, each token emits $k = 4$ virtual key-value-step tuples $\{(k_{t,j}, v_{t,j}, \beta_{t,j}, \alpha_{t,j})\}_{j=1}^{k}$ per head via a shared low-rank adapter ($r_h = 512$):

$$S_{t,j}^{(h)} = \alpha_{t,j}^{(h)} S_{t,j-1}^{(h)} \left(I - \beta_{t,j}^{(h)} k_{t,j}^{(h)} (k_{t,j}^{(h)})^\top\right) + \beta_{t,j}^{(h)} v_{t,j}^{(h)} (k_{t,j}^{(h)})^\top, \qquad j = 1,\dots,k$$

with $S_{t,0}^{(h)} = S_{t-1}^{(h)}$ and $S_t^{(h)} = S_{t,k}^{(h)}$. Unrolling yields:

$$S_t^{(h)} = \left(\prod_{j=1}^{k} \alpha_{t,j}^{(h)}\right) S_{t-1}^{(h)} \underbrace{\prod_{j=1}^{k} \left(I - \beta_{t,j}^{(h)} k_{t,j}^{(h)} (k_{t,j}^{(h)})^\top\right)}_{\text{Rank-}k\text{ Householder product } \mathcal{H}_t^{(h)}} + \sum_{j=1}^{k} \beta_{t,j}^{(h)} \gamma_{t,j:k}^{(h)} v_{t,j}^{(h)} (k_{t,j}^{(h)})^\top \prod_{m=j+1}^{k} H_{t,m}^{(h)}$$

where $\gamma_{t,j:k}^{(h)} = \prod_{m=j+1}^{k} \alpha_{t,m}^{(h)}$. At $k = 4$ and $\beta_{t,j} \in (0, 2]$, $\mathcal{H}_t^{(h)}$ spans a rich subgroup of $O(32)$ (up to 4-plane rotations/reflections per token) while remaining **exact** in linear recurrence algebra.

### 1.3 Optional Newton-Schulz Orthogonalization (TTT-Muon-Lite Variant)

When fast-weight matrices drift toward ill-conditioning over ultra-long contexts ($T \ge 10^6$), we optionally trigger a **chunk-boundary Newton-Schulz polar projection** every $C_{\text{NS}} = 1024$ tokens (amortized cost $\approx 0.01\%$ of FLOPs):

$$X_0 = \frac{S}{\|S\|_F + \epsilon}, \qquad X_{m+1} = \frac{1}{2} X_m (3 I - X_m^\top X_m) \quad (m = 0,1,2), \qquad S \leftarrow \|S\|_F \cdot X_3$$

This drives singular values toward unity without SVD, preventing single-direction memory collapse while operating entirely in FP32 inside a $32 \times 32$ L1d tile.

### 1.4 Token Readout & Output Gating

The readout per head is a gated RMSNorm projection followed by SiLU output gating:

$$o_t^{(h)} = S_t^{(h)} q_t^{(h)}, \qquad y_t = W_O \left( \text{SiLU}(W_G x_t) \odot \text{RMSNorm}_h\!\left(\text{concat}_{h=1}^{H} o_t^{(h)}\right) \right)$$

where $q_t^{(h)}$ is $\ell_2$-normalized and produced from the same short causal depthwise convolution (kernel $w = 4$) as $k_t, v_t$.

### 1.5 Chunkwise Parallel Training (WY Representation)

Naively iterating the recurrence sequentially over $T = 1{,}048{,}576$ tokens underutilizes Tensor Cores / SIMD units. Flattening each chunk of $C = 64$ tokens × $k = 4$ Householder steps into $M = C \cdot k = 256$ **virtual steps** per chunk allows exact **WY-representation chunkwise parallelization** (Bischof & Van Loan, 1987; Yang et al., 2024):

For chunk $c$ with virtual indices $i \in \{1,\dots,M\}$, let $\Gamma_{i,j} = \prod_{m=j+1}^{i} \alpha_m$ (for $j \le i$, else $0$) and define the strictly lower-triangular Gram matrix:

$$L_c[i, j] = \begin{cases} \beta_i \, \Gamma_{i,j} \, \langle k_i, k_j \rangle & i > j \\ 0 & i \le j \end{cases}$$

The unit lower-triangular WY factor $T_c \in \mathbb{R}^{M \times M}$ satisfies:

$$T_c = (I_M + L_c)^{-1}$$

Computing the corrected WY basis:

$$W_c = T_c \, \operatorname{diag}(\beta \odot \gamma_{\text{start}}) \, K_c \in \mathbb{R}^{M \times d_k}, \qquad U_c = T_c \, \operatorname{diag}(\beta) \, V_c \in \mathbb{R}^{M \times d_v}$$

gives the **exact** inter-chunk state recurrence and intra-chunk parallel output:

$$\tilde{U}_c = U_c - W_c S_c^\top$$

$$S_{c+1} = \gamma_{\text{end}} S_c + \tilde{U}_c^\top \left(\operatorname{diag}(\gamma_{\text{to\_end}}) \, K_c\right)$$

$$O_c = \underbrace{\left(\operatorname{diag}(\gamma_{\text{start}}) \, Q_c\right) S_c^\top}_{\text{inter-chunk readout}} + \underbrace{\left((Q_c K_c^\top) \odot \Gamma_c^{\text{causal}}\right) \tilde{U}_c}_{\text{intra-chunk GEMM}}$$

Here $Q_c \in \mathbb{R}^{C \times d_k}$ is only evaluated at the last virtual step $j = k$ of each token (saving $k\times$ on readout GEMMs), and $\Gamma_c^{\text{causal}}$ masks strictly to causal virtual steps $j \le i(t)$.

**Verified chunkwise FLOPs** ($C = 64, k = 4 \implies M = 256, d_k = d_v = 32$):
- $K_c K_c^\top$: $2 M^2 d_k = 4.19\text{ MFLOPs}$
- Forward substitution for $(I + L_c)^{-1}$: $M^3 / 3 = 5.59\text{ MFLOPs}$
- $W_c, U_c$: $2 M^2 (d_k + d_v) = 8.39\text{ MFLOPs}$
- Inter-chunk state update ($\tilde{U}_c, S_{c+1}$): $4 M d_k d_v = 1.05\text{ MFLOPs}$
- Intra-chunk + inter-chunk readout: $2 C d_k d_v + 2 C M (d_k + d_v) = 2.23\text{ MFLOPs}$
- **Total per chunk per head:** **$21.45\text{ MFLOPs}$** = **$335.2\text{ KFLOPs/tok/head}$** = **$8.24\text{ GFLOPs/tok}$** across all $96 \times 256$ heads.
- That is only **3.5%** of the model's `232.37 GFLOPs/tok` active-weight forward FLOPs—and **400× cheaper** than Transformer full causal attention at $T = 1\text{M}$ (`3,298.53 GFLOPs/tok`).

---

## 2. Exact 1-Trillion-Parameter Physics

### 2.1 Architecture Configuration (Householder-DeltaNet-1T)

To reach ~1T total parameters with sub-120B active compute per token, the Householder-DeltaNet sequence mixer is paired with a fine-grained **SwiGLU Mixture-of-Experts (MoE)** FFN:

| Component | Configuration | Params / Layer | Total Params ($L=96$) | Active Params / Token |
| :--- | :--- | ---: | ---: | ---: |
| **Backbone** | $L = 96$, $d_{\text{model}} = 8192$, $H = 256$, $d_k = d_v = 32$, $k = 4$ | — | — | — |
| **Sequence Mixer** | $Q, K, V, O, G_{\text{out}}$ + depthwise conv ($w=4$) + $\alpha,\beta$ gates + rank-512 Householder adapter | 381.78M | 36.65B | 36.65B |
| **MoE FFN (SwiGLU)** | $E_{\text{routed}} = 96$, $E_{\text{shared}} = 2$, top-6 active routed, $d_e = 4096$ (`100.66M`/expert) + router | 9.866B | 947.12B | 77.38B |
| **Embeddings & Norms** | Untied vocab $V = 131{,}072$ + RMSNorms | — | 2.15B | 2.15B |
| **TOTAL** | **Householder-DeltaNet-1T** | — | **985.92B (0.986T)** | **116.19B (11.78%)** |

### 2.2 Active State Size at $T = 1{,}048{,}576$ (1M) Context vs. Transformer KV Cache

Batch size $B = 1$, BF16 weights/cache unless noted. Fast-weight state is strictly **$O(1)$ in sequence length $T$**:

- **Elements per layer:** $256 \times 32 \times 32 = 262{,}144$
- **Total fast-weight elements across 96 layers:** $25{,}165{,}824$ (**25.17M fast-weight parameters**)
- **Per-head state footprint:** $2\text{ KiB}$ (BF16) / $4\text{ KiB}$ (FP32) — **100% L1d-cache resident**

| Architecture (all $L=96, d=8192$, $T=1\text{M}$, $B=1$) | State / KV Footprint | Ratio vs. P02 (BF16 + Conv) | Scaling in $T$ |
| :--- | ---: | ---: | :---: |
| **P02 Householder-DeltaNet-1T (BF16 + conv ring)** | **61.50 MiB** (48.00 MiB $S$ + 13.50 MiB conv) | **1×** | $O(1)$ |
| **P02 Householder-DeltaNet-1T (FP32 + conv ring)** | **109.50 MiB** (96.00 MiB $S$ + 13.50 MiB conv) | 1.8× | $O(1)$ |
| DeepSeek-style MLA-576 ($d_c = 512, d_{\text{rope}} = 64$, BF16) | 108.00 GiB | **1,798× larger** | $O(T)$ |
| GQA-8 ($n_{kv} = 8, d_h = 128$, BF16) | 384.00 GiB | **6,394× larger** | $O(T)$ |
| Full MHA ($n_h = 64, d_h = 128$, BF16) | 3,072.00 GiB (3.0 TiB) | **51,150× larger** | $O(T)$ |

### 2.3 Decode FLOPs & Energy per Token at $T = 1\text{M}$ ($B = 1$)

**Explicit energy-model assumptions** (representative 3nm / HBM3e estimates):
- Compute: `0.35 pJ / FLOP` (`0.70 pJ / BF16 FMA`)
- HBM3e DRAM transfer: `5.0 pJ / byte`
- On-chip SRAM / L1d transfer: `0.15 pJ / byte`

| Architecture ($T = 1\text{M}$, $B = 1$) | Active-Weight FLOPs | Sequence / KV FLOPs | Total FLOPs/tok | Energy / Token | Reduction vs. Baseline |
| :--- | ---: | ---: | ---: | ---: | :---: |
| **P02 (BF16 weights, $S$ in SRAM/L1d)** | 232.37 GFLOPs | **0.554 GFLOPs** (0.24%) | **232.92 GFLOPs** | **1,243.39 mJ/tok** | **1×** |
| **P02 (BF16 weights, $S$ in HBM)** | 232.37 GFLOPs | 0.554 GFLOPs | 232.92 GFLOPs | 1,243.87 mJ/tok | — |
| **P02 (FP4 weights, $S$ in SRAM/L1d)** | 232.37 GFLOPs | 0.554 GFLOPs | 232.92 GFLOPs | **372.00 mJ/tok** | (3.3× over BF16) |
| MLA-576-1T (BF16 weights + KV HBM) | 232.37 GFLOPs | 3,298.53 GFLOPs | 3,530.90 GFLOPs | 2,977.49 mJ/tok | **2.4× higher** |
| GQA-8-1T (BF16 weights + KV HBM) | 232.37 GFLOPs | 3,298.53 GFLOPs | 3,530.90 GFLOPs | 4,459.25 mJ/tok | **3.6× higher** |
| Full MHA-1T (BF16 weights + KV HBM) | 232.37 GFLOPs | 3,298.53 GFLOPs | 3,530.90 GFLOPs | 18,890.34 mJ/tok | **15.2× higher** |

**Key physical insight:** At 1T scale with sparse MoE (`116.19B` active), the inner-loop online optimization accounts for **only 0.24%** of decode FLOPs (`0.554 / 232.92 GFLOPs`). Energy per token at $T = 1\text{M}$ is dominated by **streaming the 116B active weights from HBM** (`~1,162 mJ/tok` in BF16, `~290 mJ/tok` in FP4). Therefore, **pairing P02 with sub-4-bit/ternary/LUT FFN compression (e.g., Wave-1 P01/P03) compounds multiplicatively**, while the $O(1)$ state completely eliminates the KV-cache wall.

### 2.4 Scaling Path to 1T (and 10T) Total Parameters

1. **Compute-matched scaling:** Sequence-mixer cost grows linearly with $L \cdot d_{\text{model}} \cdot (5 d_{\text{model}} + k \cdot d_k)$ while inner-loop state scales as $L \cdot H \cdot d_k d_v$ — decoupled from $T$.
2. **Parallelism layout (128× H200 / B200 class):**
   - Tensor/head parallel across $H = 256$ heads (zero cross-head communication inside the delta rule!).
   - Expert parallel across $E_{\text{routed}} = 96$ experts.
   - **Context Parallelism (CP)** reduces to passing a **single $48\text{ MiB}$ BF16 state tensor** between adjacent pipeline/CP stages per chunk—completely eliminating Transformer Ring-Attention's $O(T)$ KV ring traffic.

---

## 3. Mapping to SNlang (`snc 0.3.1`)

Householder-DeltaNet-1T maps cleanly onto SNlang's verified zero-GC memory and deterministic concurrency primitives (`docs/WAVE_PARALLEL.md`, `docs/MEMORY_SAFETY.md`):

### 3.1 `region` Elastic Lanes: L1d-Resident $32 \times 32$ Heads

Each head's fast-weight matrix $S_t^{(h)} \in \mathbb{R}^{32 \times 32}$ is **4 KiB in FP32** (2 KiB in BF16). On x86-64/ARM64 (32–48 KiB L1d per core), a thread executing a head's chunk scan keeps:
- $S_t^{(h)}$ (`4 KiB` FP32)
- $k_{t,1..4}, v_{t,1..4}, q_t$ (`~1.2 KiB`)
- WY scratch buffer (`~16 KiB` for sub-block $B = 32$)

**entirely inside a zero-GC `region { lane_alloc(0, N) }` Elastic Lane** (~3 ns bump allocation, $O(1)$ rewind on block exit, zero `g_gc_mu` contention, static `E-ESCAPE` & `E-GC-IN-LANE` safety).

### 3.2 `wave (tid in 0..H)` Head-Parallel & `nursery` Chunk Scan

Because all $H = 256$ heads are **embarrassingly independent** during the online optimization update:
- **Decode & Intra-Chunk WY Factorization:** `wave (tid in 0..256)` maps each head `tid` to an independent Chase–Lev work-stealing worker tile. Outer weight/activation pointers are captured read-only under `E0812`, ensuring race-free execution with zero locks.
- **Inter-Chunk State Scan:** `nursery { spawn { ... } }` partitions chunk-boundary state handoffs across worker lanes using $O(1)$ loaned child Elastic Lanes ($\nu$ lanes) reclaimed deterministically at the nursery join barrier.
- **Deterministic Telemetry / Norm Monitoring:** Optional `lcell_new(0)` (MAX lattice) monitors $\max_h \|S_t^{(h)}\|_F$ across all 256 heads deterministically at `read_J(max_norm)` to trigger the Newton-Schulz polar rescaling only when a layer actually drifts.

```sn
// Conceptual SNlang kernel skeleton for one Householder-DeltaNet layer (snc 0.3.1)
ptr g_max_norm = lcell_new(0)  // MAX lattice: tracks max ||S^(h)||_F across heads

@pure
fn householder_rank4_step(ptr s_ptr, ptr k_ptr, ptr v_ptr, ptr a_ptr, ptr b_ptr, int d) -> int {
    // Performs 4 sequential rank-1 Householder updates inside L1d-resident 32x32 FP32 buffer
    // S <- alpha_j * S * (I - beta_j * k_j k_j^T) + beta_j * v_j k_j^T
    return 0
}

fn deltanet_layer_forward(ptr state_base, ptr k_all, ptr v_all, ptr a_all, ptr b_all, int n_heads) -> int {
    wave (tid in 0..n_heads) {
        region {
            ptr scratch = lane_alloc(0, 4096)  // L1d-resident 32x32 FP32 tile (zero GC)
            // Copy head state slice into L1d lane, run k=4 Householder delta steps, write back
            int norm_q = householder_rank4_step(scratch, k_all, v_all, a_all, b_all, 32)
            contrib(g_max_norm, norm_q, 0)
        }
    }
    int worst_norm = read_J(g_max_norm)  // Trigger Newton-Schulz polar step if > threshold
    return worst_norm
}
```

*(Note: illustrative skeleton following verified `snc 0.3.1` rules—no semicolons, mandatory braces, read-only outer capture, `region` non-escape, and `contrib`/`read_J` lattice discipline.)*

---

## 4. Honest Weak Spots & Open Questions for Wave-2 Critics

1. **State Capacity Saturation (Lossy Retrieval vs. Exact Recall):**  
   A $32 \times 32$ matrix has at most $32$ orthogonal key slots per head ($256 \times 32 = 8{,}192$ orthogonal slots per layer). At $T = 1\text{M}$ tokens, **verbatim needle-in-a-haystack / exact phone-number recall** degrades sharply whenever $> 32$ distinct unhashed keys collide inside one head.  
   *Mitigation to stress-test:* Hybridize 1 in 8 layers with sparse/sliding-window exact attention (Jamba/Samba/Hymba pattern), or increase $d_k$ asymmetrically on "retrieval heads".

2. **Non-Linear Inner-Loop Memory I/O (TTT-MLP / Newton-Schulz):**  
   While linear-in-$S$ Gated DeltaNet admits the exact $O(C)$ WY parallel scan, **richer nonlinear inner loops** (e.g., Titans / TTT-MLP with SiLU or LayerNorm inside the inner loss) break associativity and cannot be collapsed into $(I + L_c)^{-1}$, forcing sequential chunk-level backpropagation and exploding activation-checkpoint memory during training.

3. **Training Overhead of Triangular Inversion & Stability of $\beta_t \in (1, 2]$:**  
   The WY forward-substitution $(I_M + L_c)^{-1}$ at $M = 256$ has low arithmetic intensity on Tensor Cores relative to large GEMMs, and $\beta_t \approx 2$ (pure reflections) can amplify BF16 rounding noise over $10^6$ sequential updates without periodic FP32 accumulation or Newton-Schulz projection.

4. **MoE Weight-Streaming Bottleneck Masks Mixer Savings at $B = 1$:**  
   At 1T total / 116B active, BF16 active-weight reads consume `~1,162 mJ/tok` regardless of sequence mixer. Without pairing P02 with extreme weight quantization (FP4/ternary/LUT) or higher batch sizes ($B \ge 32$), the real-world wall-clock speedup over MLA-576 is modest below $T \approx 256\text{K}$ tokens.

5. **Gradient Pathology Across Long Horizons ($T \ge 1\text{M}$):**  
   Even with $\alpha_t \in (0, 1]$ gating and Householder norm preservation, BPTT across $15{,}625$ chunks ($1\text{M} / 64$) risks either vanishing gradients (if $\alpha_t < 1 - 10^{-4}$) or unstable spectral amplification (if $\beta_t > 1$ interacts with unnormalized updates).

---

## 5. References & Grounding

- Yang, S., Kautz, J., & Hatamizadeh, A. (2024). *Gated Delta Networks: Improving Mamba2 with Delta Rule.* arXiv:2412.06464.
- Siems, J., Carstensen, T., Zela, A., Hutter, F., Pontil, M., & Grazzi, R. (2025). *DeltaProduct: Increasing the Expressivity of DeltaNet Through Products of Householders.* arXiv:2502.10297.
- Sun, Y. et al. (2024). *Learning to (Learn at Test Time): RNNs with Expressive Hidden States (TTT).* arXiv:2407.04620.
- Behrouz, A., Zhong, P., & Mirrokni, V. (2024). *Titans: Learning to Memorize at Test Time.* arXiv:2501.00663.
- Bischof, C., & Van Loan, C. (1987). *The WY Representation for Products of Householder Matrices.* SIAM J. Sci. Stat. Comput.
- Repository Docs: `docs/WAVE_PARALLEL.md`, `docs/MEMORY_SAFETY.md`, `innovation_labs/ECOSYSTEM_AND_AI_COMPUTE_ROADMAP.md`.
