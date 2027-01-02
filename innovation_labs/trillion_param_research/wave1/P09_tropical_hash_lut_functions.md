# P09: Tropical / Piecewise-Linear & Learned-Hash LUT Functions (MADDNESS / T-MAC)

**Role:** Wave-1 Proposer P09 — 1-Trillion-Parameter Post-Matrix AI Research Marathon  
**Target:** `DoshLang-SNC` (`compiler/runtime.c`, Elastic Lanes / `region` / `frozen` memory model)  
**Canonical Name:** **TH-LUT-1T** (Tropical Hash–Lookup-Table 1-Trillion Architecture)  
**Core Thesis:** Replace dense Euclidean matrix multiplication $(\mathbb{R}, +, \times)$ with **Learned Decision-Tree Hash Indexing + Tropical (Max-Plus) Semiring Composition** $(\mathbb{T} = \mathbb{R}\cup\{-\infty\}, \max, +)$ executed entirely via **in-register SIMD byte-shuffle LUTs (`vpshufb` / `vpermb`), saturating integer addition (`vpaddsb`), and signed max (`vpmaxsb`) — zero hardware multipliers in the token forward pass.**

---

## 1. Exact Mathematical Operator

### 1.1 The Tropical (Max-Plus) Semiring
Following Zhang, Naitzat & Lim (ICML 2018, [arXiv:1805.07091](https://arxiv.org/abs/1805.07091)) and Hashemi, Pasque, Teska & Yoshida (NeurIPS 2025, [arXiv:2505.17190](https://arxiv.org/html/2505.17190v1)), define the max-plus tropical semiring:

$$\mathbb{T} := (\mathbb{R} \cup \{-\infty\},\; \oplus,\; \odot)$$

with:
- **Tropical addition:** $x \oplus y := \max(x, y)$ (idempotent: $x \oplus x = x$; identity: $\mathbb{0}_{\mathbb{T}} = -\infty$)
- **Tropical multiplication:** $x \odot y := x + y$ (identity: $\mathbb{1}_{\mathbb{T}} = 0$)
- **Tropical quotient:** $x \oslash y := x - y$
- **Distributivity:** $a \odot (b \oplus c) = a + \max(b, c) = \max(a + b, a + c) = (a \odot b) \oplus (a \odot c)$

For a tropical matrix $A \in \mathbb{T}^{m \times k}$ and vector $x \in \mathbb{T}^{k}$, the tropical matrix–vector product is:

$$(A \odot_{\text{mat}} x)_i = \bigoplus_{j=1}^{k} (A_{ij} \odot x_j) = \max_{j=1}^{k} (A_{ij} + x_j).$$

Every layer composed of $\oplus, \odot$ is a **continuous piecewise-linear (CPWL) tropical rational map** whose linear regions form a polyhedral complex. Stacking $L$ layers yields exponentially many linear regions in $L$ (Zhang et al., 2018).

### 1.2 Learned Decision-Tree Hash Indexing (Generalized MADDNESS)
MADDNESS (Blalock & Guttag, ICML 2021, [PMLR v139](https://proceedings.mlr.press/v139/blalock21a/blalock21a.pdf)) eliminates the encode-time multiply of Product Quantization by partitioning $\mathbb{R}^d$ into $C$ disjoint subspaces of width $g = d/C$ (canonically $g = 4$ or $8$) and assigning each subvector $x^{(c)} \in \mathbb{R}^g$ to one of $K = 2^B$ buckets ($B = 4 \Rightarrow K = 16$ so an entire table fits inside one 128-bit XMM register or duplicated in a 256-bit YMM register).

For codebook $c \in \{1,\dots,C\}$, define a **balanced binary decision tree of depth $B = 4$** with learnable coordinate indices $\mathbf{j}^{(c)} = (j_1, \dots, j_{15})$ (one split index per internal node; or shared per depth level as in MADDNESS Algorithm 1 with $(j_1,\dots,j_4)$) and thresholds $\mathbf{v}^{(c)} = (v_1, \dots, v_{15})$:

- **Hard inference hash** $h_c : \mathbb{R}^g \to \{0, \dots, K-1\}$:
  $$b_t = \mathbb{I}\!\left[x^{(c)}_{j_{i_t}} > v^{(c)}_{i_t}\right], \qquad i_{t+1} = 2 i_t + b_t, \qquad h_c(x^{(c)}) = i_B - 2^B \in \{0, \dots, 15\}.$$
  Cost: exactly **$B = 4$ scalar comparisons + bit shifts** per subspace; **zero multiplications**.

- **Differentiable soft-hash (training surrogate):** Replace each hard step $\mathbb{I}[z > 0]$ with a temperature-annealed sigmoid $\sigma(z / \tau)$ (with $\tau : \tau_0 \to \tau_{\min}$ during training). For each leaf $k \in \{0,\dots,15\}$ whose root-to-leaf path consists of edges $(i_t, s_{k,t})$ with $s_{k,t} \in \{0,1\}$:
  $$p_c(k \mid x^{(c)}; \tau) = \prod_{t=1}^{B} \sigma\!\left(\frac{(2s_{k,t}-1)\,(x^{(c)}_{j_{i_t}} - v^{(c)}_{i_t})}{\tau}\right), \qquad \sum_{k=0}^{K-1} p_c(k \mid x^{(c)}; \tau) = 1.$$
  In the limit $\tau \to 0^+$, $p_c(\cdot \mid x^{(c)}; \tau) \to \mathbf{e}_{h_c(x^{(c)})}$ (one-hot leaf selection).

### 1.3 Unified Tropical Hash–LUT (TH-LUT) Layer Operator
For output neuron $m \in \{1,\dots,M\}$ and learnable tropical codebook table $T^{(c)} \in \mathbb{T}^{M \times K}$, each subspace contributes either:
1. **Tropical aggregation (max-plus FFN / algorithmic layer):**
   $$y_m^{\text{trop}} = \bigoplus_{c=1}^{C} \Big(\, T^{(c)}_{m,\, h_c(x^{(c)})} \odot q_c(x^{(c)}) \,\Big) = \max_{c=1}^{C} \Big(\, T^{(c)}_{m,\, h_c(x^{(c)})} + q_c(x^{(c)}) \,\Big),$$
   where $q_c(x^{(c)}) = \log\!\big(p_c(h_c(x^{(c)}) \mid x^{(c)})\big)$ during training (or a learned additive residual offset $\delta_c(x^{(c)})$ quantized to INT8 during inference; setting $\delta_c = 0$ yields a pure table-lookup tropical layer).
2. **Smooth LogSumExp training relaxation:** Replace hard $\max$ with the smooth tropicalization operator:
   $$\mathrm{LSE}_\gamma(z_1,\dots,z_C) = \gamma \log \sum_{c=1}^{C} \exp(z_c / \gamma) \xrightarrow{\gamma \to 0^+} \max_{c=1}^{C} z_c.$$
   Combining soft-hash leaf probabilities and $\mathrm{LSE}_\gamma$ yields the fully differentiable training operator:
   $$\tilde{y}_m = \mathrm{LSE}_{\gamma, c=1}^{C} \!\left(\; \mathrm{LSE}_{\gamma, k=0}^{K-1} \!\Big( T^{(c)}_{m,k} + \gamma \log p_c(k \mid x^{(c)}; \tau) \Big) \;\right).$$
3. **Affine-quantized LUT form (T-MAC compatibility):** Following Wei et al. (EuroSys '25, [arXiv:2407.00088](https://arxiv.org/abs/2407.00088)), we decouple the dynamic range via per-table scale $\alpha > 0$ and offset $\beta$ so table entries reside in signed 8-bit (`int8_t`, $[-127, 127]$ with $-128$ reserved as $\mathbb{0}_{\mathbb{T}} = -\infty$) or packed 4-bit nibbles:
   $$y_m = \alpha \cdot \mathrm{LUT\_TropMax}_{c}\!\big(\hat{T}^{(c)}_{m,\, h_c(x^{(c)})} + \hat{\delta}_c\big) + \beta.$$
   At **bit-serial T-MAC mode** (for hybrid linear-tropical layers), each $b$-bit quantized weight index directly indexes a 16-entry activation-precomputed table $\text{LUT}[n, k/g, i] = \sum_{j=0}^{g-1} s_{i,j} A[n, k+j]$ with $s_0 = -1, s_1 = +1$ (per Wei et al., §3.1), requiring zero multiplies inside the inner loop.

### 1.4 Tropical Attention (Zero-Softmax, Zero-Multiply Sequence Mixing)
Following Hashemi et al. (2025, [arXiv:2505.17190](https://arxiv.org/html/2505.17190v1)), input activations are mapped into the tropical projective torus $\mathbb{TP}^{d-1}$ via $\Phi_\lambda(X) = \log(\mathrm{ReLU}(X)) - \lambda$ (or a direct learnable piecewise-linear shift for integer inference). For queries $Q$, keys $K$, and values $V$ produced by TH-LUT projections, attention scores use the **Hilbert projective tropical metric** (zero dot products!):
$$S_{i,j} = -d_{\mathbb{H}}(q_i, k_j) = -\Big(\max_{r}(q_{i,r} - k_{j,r}) - \min_{r}(q_{i,r} - k_{j,r})\Big),$$
followed by tropical matrix–vector aggregation:
$$\mathrm{TropAttn}(Q, K, V)_i = \max_{j \le i} \big(S_{i,j} + v_j\big).$$
Both $S_{i,j}$ and aggregation use only `sub`, `max`, `min`, and `add`.

---

## 2. Exact 1-Trillion-Parameter Physics

### 2.1 Parameter Budget & Concrete TH-LUT-1T Topology
To avoid apples-to-oranges comparisons between dense 1T models and sparse-routed 1T models, we report **both** dense-active and routed-sparse regimes anchored to one exact topology:

| Component | Exact Dimensions | Parameter Count |
|---|---|---|
| Layers $L$ | $57$ Transformer-Tropical blocks | — |
| Model width $d$ | $8192$ | — |
| Subspace group size $g$, codebooks $C$, leaves $K$ | $g=4 \Rightarrow C = 2048$, $K = 16$ ($B=4$) | — |
| Routed TH-LUT Experts/layer $E$ (active $k_{\text{act}} = 2$) | $E = 32$, 2 stages ($M=8192$ each) | $57 \times 32 \times 2 \times (8192 \times 2048 \times 16) = \mathbf{979.25\text{B}}$ |
| Tropical Hash-Tree splits (per stage, depth-4 tree) | $15$ thresholds/codebook (shared across $M$) | $57 \times 32 \times 2 \times 2048 \times 15 = \mathbf{0.11\text{B}}$ |
| Tropical Attention projections ($Q,K,V,O$) | $57 \times 4 \times 8192^2$ | $\mathbf{15.30\text{B}}$ |
| Token Embedding + LM Head + Tropical Routers | $V \approx 128\text{k} \times 8192 \times 2$ + routers | $\mathbf{\approx 2.1\text{B}–5.3\text{B}}$ |
| **Total TH-LUT-1T Parameters** | | **$\approx 1.000\text{T}$ ($0.997\text{T}–1.000\text{T}$ exact)** |
| **Active Parameters / Token ($k_{\text{act}} = 2/32$)** | 2 experts + all attention | **$61.2\text{B}$ LUT + $15.3\text{B}$ attn $\approx 76.5\text{B}$** |

*(For a strictly dense 1T comparison where every token touches all $1.00\times 10^{12}$ entries, see the "Dense 1T" rows below.)*

### 2.2 Energy per Token (Anchored to Horowitz ISSCC 2014, 45 nm CMOS)
Baseline per-operation energy (Horowitz, ISSCC 2014, 45 nm 0.9 V; cited via [Embeddskills / Sze table](https://embeddskills.com/blog/ai-chips-electricity-consumption/)):
- **8-bit integer add / compare (`vpaddsb` / `vpmaxsb`):** $0.03\text{ pJ}$
- **8-bit integer multiply:** $0.20\text{ pJ}$ ($6.7\times$ add)
- **32-bit float multiply:** $3.70\text{ pJ}$ ($123.3\times$ 8-bit add)
- **32-bit SRAM read (8 KB array):** $5.0\text{ pJ}$ ($1.25\text{ pJ/B}$)
- **32-bit off-chip DRAM read:** $640\text{ pJ}$ ($160\text{ pJ/B} = 20\text{ pJ/bit}$)
- **Modern HBM3E read:** $\approx 6.86\text{ pJ/bit} = 54.88\text{ pJ/B}$

| Regime (Batch = 1 decode, 1 token) | Weight / Table Footprint | Compute Energy (45 nm ref) | Memory Energy (HBM3E @ 54.88 pJ/B) | Compute Share of Total |
|---|---|---|---|---|
| **Dense 1T FP16** (MAC) | $2.00\text{ TB}$ | $3.70\text{ J}$ (FP32 accum ref) | **$109.76\text{ J}$** ($320.0\text{ J}$ DRAM) | $3.3\%$ |
| **Dense 1T INT8** (MAC) | $1.00\text{ TB}$ | $0.20\text{ J}$ | **$54.88\text{ J}$** | $0.36\%$ |
| **Dense 1T TH-LUT INT8** (`max`+`add`) | $1.00\text{ TB}$ | **$0.06\text{ J}$** | **$54.88\text{ J}$** | $0.11\%$ |
| **Dense 1T TH-LUT INT4** (`max`+`add`) | $0.50\text{ TB}$ | **$0.06\text{ J}$** | **$27.44\text{ J}$** | $0.22\%$ |
| **Routed TH-LUT-1T INT8** ($62.5\text{B}$ active) | $62.5\text{ GB}$ active | **$0.00375\text{ J}$** | **$3.43\text{ J}$** | $0.11\%$ |
| **Routed TH-LUT-1T INT4** ($62.5\text{B}$ active) | $31.25\text{ GB}$ active | **$0.00375\text{ J}$** | **$1.72\text{ J}$** | $0.22\%$ |
| **T-MAC 1-bit Linear-LUT** (1T active weights) | $125\text{ GB}$ (1-bit + scales) | **$0.03\text{ J}$** (add-only) | **$6.86\text{ J}$** | $0.44\%$ |

**First-Principles Physics Takeaway:** Eliminating multiplies drops arithmetic energy by **$61.7\times$** (FP32 mul $3.7\text{ pJ}$ → INT8 max-plus $0.06\text{ pJ}$) or **$3.3\times$** (INT8 mul → INT8 max-plus). However, at batch = 1, **memory movement dominates by $>99\%$**. The true 1T energy win comes from **two structural consequences of TH-LUT**: (1) **bit-width collapse** (INT4 packed 4-bit nibbles / 1-bit T-MAC weights shrink DRAM traffic $4\times\text{–}16\times$ vs FP16), and (2) **in-register LUT reuse** across tiled outputs/tokens ($M_{tm}$ tiling per Wei et al., 2025). On a 1-node 64-core server CPU with $500\text{ GB/s}$ DDR5 bandwidth, Routed TH-LUT-1T INT4 ($31.25\text{ GB}$ active) is capped at **$500 / 31.25 = 16.0\text{ tokens/s}$** purely by memory bandwidth — compute is essentially free.

### 2.3 SIMD `vpshufb` / `vpermb` Register Throughput
A $K=16$ INT8 lookup table occupies **16 bytes** — exactly one 128-bit XMM lane, or two identical copies packed into a 256-bit YMM register.

| Microarchitecture | Core Instruction | Lookups / Inst | Peak / Core @ 3.0 GHz | Peak / 64 Cores @ 3.0 GHz | Practical Max-Plus Loop (`pshufb`+`paddsb`+`pmaxsb`) |
|---|---|---|---|---|---|
| **x86-64 AVX2** (256-bit YMM) | `vpshufb` | 32 (INT8) | $96.0\text{ G/s}$ | **$6.14\text{ T-lookups/s}$** | $\approx 2.05\text{ T-trop-ops/s}$ |
| **x86-64 AVX-512 VBMI** (512-bit ZMM) | `vpermb` | 64 (INT8) | $192.0\text{ G/s}$ | **$12.29\text{ T-lookups/s}$** | $\approx 4.10\text{ T-trop-ops/s}$ |
| **ARM NEON / SVE** | `tbl` (`vtbl`) | 16 (NEON) | $48.0\text{ G/s}$ | $3.07\text{ T-lookups/s}$ | $\approx 1.02\text{ T-trop-ops/s}$ |

**Dual-mode T-MAC reference:** Wei et al. (EuroSys '25, [arXiv:2407.00088](https://arxiv.org/pdf/2407.00088)) report **$2\text{–}4\times$ end-to-end speedup** ($3.6\times$ avg, up to $6.6\times$ kernel speedup) and **$60\text{–}70\%$ energy reduction** vs `llama.cpp` on low-bit LLMs (e.g., $2.8\times$ on Llama-2-7B 2-bit; $11.1\text{ tok/s}$ on Raspberry Pi for BitNet-b1.58). In AVX2, table construction uses `vpblendvb` → `vpermd` → `vpshufb` to swizzle into contiguous lane order before streaming queries across the tile.

### 2.4 Dynamic Programming & Algorithmic Reasoning Power
Because $(\mathbb{T}, \max, +)$ is literally the **Bellman optimality semiring**, a TH-LUT stack has native inductive bias for exact combinatorial optimization without exponential softmax blurring:
- **Shortest paths / Bellman–Ford / Floyd–Warshall:** Exact single-step recurrence $D^{(t+1)}_{ij} = \min_k(D^{(t)}_{ik} + W_{kj})$ (dual min-plus tropical semiring via negated weights).
- **Viterbi / Sequence Alignment / Knapsack / Coin Change:** Every step is a $\max_k(\text{state}_k + \text{reward}_{k})$.
- **Theorem (Hashemi et al., 2025, Theorem 3.2):** Multi-head Tropical Attention is a universal approximator of max-plus dynamic programming circuits; stacking finite blocks simulates arbitrary max-plus DAGs. Empirically demonstrated strong OOD length and adversarial generalization on 11 combinatorial benchmarks (Floyd–Warshall, QuickSelect, 3SUM, Balanced Partition, Convex Hull, Subset Sum, 0/1 & Fractional Knapsack, SCC, Bin Packing, Min Coin Change).

---

## 3. Mapping to `DoshLang-SNC` (`compiler/runtime.c` & Elastic Lanes)

Inspecting `compiler/runtime.c` in this repository reveals two existing Layer-0 primitives that map directly to TH-LUT-1T with zero new allocator abstractions:

### 3.1 SIMD Runtime Dispatch (`compiler/runtime.c:12870–12885`)
`compiler/runtime.c` already defines atomic-cached CPU feature dispatch:
- `g_sn_simd_level` (`0=scalar, 1=avx2+fma, 2=avx512f+fma`) and `sn_detect_simd_level()` using `__builtin_cpu_supports`.
- We extend the dispatch table with **level 3 = `avx512vbmi`** (`vpermb` for 64-byte full-register LUT) while reusing the exact GotoBLAS panel-packing convention (`sn_pack_a_panel` / `sn_pack_b_panel`, lines 12887–12916) to pack 4-bit codebook indices contiguously into 32-byte/64-byte SIMD lanes.

Proposed microkernel signature (mirrors `sn_ukernel_f64_6x8_avx2` at line 12980):
```c
/* Proposed extension in compiler/runtime.c — NOT written yet (read-only proposal) */
__attribute__((__target__("avx2")))
static void sn_ukernel_thlut_i8_avx2(
    const uint8_t *lut_16,   /* 16-entry INT8 codebook table (duplicated in YMM) */
    const uint8_t *idx_4b,   /* Packed 4-bit hash indices: 2 indices per byte */
    const int8_t  *bias_q,   /* Optional quantized tree/query offset (0 for pure LUT) */
    int8_t        *out_max,  /* Running tropical accumulator (init -128 = -inf) */
    int64_t        n_codebooks,
    int64_t        m_out_tile /* Tile of M=32 output neurons per register */
) {
    __m256i nibble_mask = _mm256_set1_epi8(0x0F);
    __m256i acc = _mm256_loadu_si256((const __m256i *)out_max);
    for (int64_t c = 0; c < n_codebooks; c++) {
        __m128i t16 = _mm_loadu_si128((const __m128i *)(lut_16 + c * 16));
        __m256i lut = _mm256_broadcastsi128_si256(t16);
        __m256i p   = _mm256_loadu_si256((const __m256i *)(idx_4b + c * 16));
        __m256i idx_lo = _mm256_and_si256(p, nibble_mask);
        __m256i val_lo = _mm256_shuffle_epi8(lut, idx_lo);   /* vpshufb: 32 parallel LUT reads */
        __m256i delta  = _mm256_set1_epi8(bias_q[c]);
        __m256i cand   = _mm256_adds_epi8(val_lo, delta);    /* vpaddsb: tropical multiply (⊙) */
        acc            = _mm256_max_epi8(acc, cand);         /* vpmaxsb: tropical add (⊕) */
    }
    _mm256_storeu_si256((__m256i *)out_max, acc);
}
```
*Note:* Because `vpshufb` uses bit 7 of the index byte to zero the output, masking with `0x0F` guarantees valid `[0..15]` indexing and lets us pack two 4-bit indices per byte (shrinking index traffic $2\times$ using `srli_epi16` + `and_si256`).

### 3.2 `region` / `frozen` Bit-Packed Tables via Elastic Lanes (`compiler/runtime.c:12330–12488`)
`DoshLang-SNC`'s Elastic Lane runtime already supports:
- **`sn_lane_alloc_zeroed(lane_id, bytes, align)`** (line 12382): $O(1)$ bump-pointer allocation with power-of-two `align` up to `65536` bytes — allowing **exact 64-byte cacheline / 4096-byte page alignment** for packed 4-bit codebook tables and zero heap fragmentation.
- **`frozen` immutability (`l->frozen_depth > 0`)**: Loaded TH-LUT weight tables (31.25–500 GB mmap'd or pinned pages) are sealed in a `frozen` region so the compiler proves read-only sharing across all worker tasks with zero mutexes or refcounts.
- **Per-token scratch in `region` / TLS nursery lanes (`1..7`)**: Per-token precomputed activation LUTs (T-MAC mode) and DP/attention scratch buffers live in transient nursery-loaned lanes (`sn_nursery_loan_lane` exclusivity backstop at line 12337) and reclaim in **one store** when the token wave finishes. Lane `0` stays reserved for the compiler's `region`/`frozen` lowering.

---

## 4. Honest Weak Spots for Wave-2 Critics

1. **Sparse 0/1 subgradients destroy perplexity in language modeling.** Both `max` (passing gradient to a single winner $c^*$) and hard binary decision-tree splits ($\mathbb{I}[x_j > v]$) produce **near-zero or 1-hot gradients**. Without heavy annealing ($\mathrm{LSE}_\gamma$ + soft-hash $\sigma(\cdot/\tau)$) and hybrid residual/norm highways, perplexity lags smooth dot-product Transformers sharply on natural language (where dense weighted averages capture fuzzy semantic superposition).
2. **Hash table training instability & dead leaves.** Under gradient descent, decision-tree thresholds $v_{i_t}$ can drift outside the activation support, leaving whole codebook leaves dead (receiving zero updates forever) or collapsing all tokens onto 2–3 leaves (effective bit-width collapses from 4 bits to $\sim 1.5$ bits). Requires periodic K-means/ridge re-calibration (as in MADDNESS §4.2) or straight-through load-balancing losses.
3. **Random/irregular memory access defeats hardware prefetchers.** Unlike dense sequential GEMM, random expert/leaf gather across a 31–500 GB table causes TLB misses and cacheline amplification (reading a 64 B cacheline to use 1 byte). Only **in-register** 16-entry tables (`vpshufb`) solve this; scaling $K$ from 16 to 256 or 4096 breaks register residence and collapses back to L2/L3/DRAM latency-bound stalls.
4. **Representational capacity vs. continuous weights (1T entries ≠ 1T smooth DoF).** A 4-bit INT4 tropical LUT has only 16 discrete output levels per entry, and `max` discards the magnitude of all non-winning subspaces. On high-entropy open-domain modeling, a 1T-entry **sparse discrete table** can have strictly worse effective rank and interpolation quality per byte than a continuous FP8/INT8 low-rank matrix — unless paired with continuous residual streams or hybrid linear-tropical heads.
5. **Quantized dynamic range & `-inf` saturation traps.** Reserving `-128` as $\mathbb{0}_{\mathbb{T}} = -\infty$ inside saturating `vpaddsb` risks **false absorption** (a real negative sum clamping to `-127`/`-128`) or silent overflow to `+127` in deep 57-layer tropical compositions without per-layer recentering (tropical normalization: $x \leftarrow x - \max_r x_r$).
6. **Hardware ecosystem mismatch (GPU Tensor Cores ignore `vpshufb`).** While x86 AVX2/AVX-512 and ARM SVE excel at byte-shuffle LUTs, current datacenter GPUs (H100/B200) derive $>90\%$ of peak throughput from systolic FP8/FP16 matrix cores and offer weak native throughput for arbitrary byte-level `max`+`lut` gathers — creating a sharp **training vs. inference hardware split**.

---

## 5. References (Verified Primary Sources)
- Blalock, D. & Guttag, J. (2021). *Multiplying Matrices Without Multiplying* (MADDNESS). ICML 2021 / PMLR 139:992–1004. [PDF](https://proceedings.mlr.press/v139/blalock21a/blalock21a.pdf)
- Wei, J. et al. (2025). *T-MAC: CPU Renaissance via Table Lookup for Low-Bit LLM Deployment on Edge*. EuroSys '25. [arXiv:2407.00088](https://arxiv.org/abs/2407.00088)
- Zhang, L., Naitzat, G. & Lim, L.-H. (2018). *Tropical Geometry of Deep Neural Networks*. ICML 2018 / PMLR 80. [arXiv:1805.07091](https://arxiv.org/abs/1805.07091)
- Hashemi, B., Pasque, K., Teska, C. & Yoshida, R. (2025). *Tropical Attention: Neural Algorithmic Reasoning for Combinatorial Algorithms*. NeurIPS 2025. [arXiv:2505.17190](https://arxiv.org/html/2505.17190v1)
- Horowitz, M. (2014). *1.1 Computing's Energy Problem (and what we can do about it)*. ISSCC 2014 (45 nm energy baseline reproduced in [Embeddskills / Sze table](https://embeddskills.com/blog/ai-chips-electricity-consumption/))
- `DoshLang-SNC` local source inspected: `compiler/runtime.c` (`sn_detect_simd_level`, `sn_pack_a_panel`, `sn_pack_b_panel`, `sn_ukernel_f64_6x8_avx2`, `sn_lane_alloc`, `sn_lane_alloc_zeroed`).
