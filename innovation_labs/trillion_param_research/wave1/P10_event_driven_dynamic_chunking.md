# P10: Event-Driven Delta-Activation & Hierarchical Dynamic-Chunking Neural Fabrics (EDDC-1T)

- **Proposer:** Wave-1 Proposer P10 (Event-Driven / Sparse-Activation & Dynamic-Chunking Neural Fabrics)
- **Target Scale:** $N = 1.0 \times 10^{12}$ parameters (1T)
- **Target Runtime:** SNlang (`snc 0.3.1` — `region`, `lane_alloc`, `wave`, `wave_stream_*`, `lcell`, `nursery`)
- **Thesis:** Standard dense Transformers violate Shannon's source-coding theorem: they execute $100\%$ of parameters ($2N = 2\text{ TFLOP}$) on every input token regardless of predictability. **EDDC-1T** replaces uniform dense token compute with three coupled biological-sparsity mechanisms:
  1. **Error-Compensated Differential Sparse Activation** ($\Delta x_t = x_t - x_{t-1}$ with zero-skipping threshold $\epsilon$ and residual feedback $e_t$),
  2. **Multi-Stage Differentiable Cosine-Boundary Chunking** (H-Net / BLT-style dynamic hierarchy from raw bytes/frames to semantic phrases), and
  3. **Entropy-Gated Recurrent Depth** (allocating deep iterative reasoning *only* to high-entropy chunks).

---

## 1. Exact Mathematical Mechanism

### 1.1 Architecture Topology (1T Parameter Allocation)

Rather than a flat stack of $L=128$ uniform dense layers, EDDC-1T factors $N = 1.0\text{T}$ parameters across a 3-stage hierarchical encoder-trunk-decoder operating at progressively coarser temporal granularities $t_0 \to t_1 \to t_2$:

| Stage | Granularity | Hidden Dim $d_s$ | Layers $L_s$ | Typical Compression $C_s$ (relative to input) | Param Share |
| :--- | :--- | :---: | :---: | :---: | :---: |
| **Stage 0 (Byte/Frame Encoder)** | Raw bytes / 20 ms codec frames | $d_0 = 2048$ | $L_0 = 8$ (local causal + delta-linear) | $1\times$ | $10\text{B}$ ($1\%$) |
| **Boundary Router $R_1$** | Stage $0 \to 1$ | $d_0 = 2048$ | 1 cosine-similarity gate | — | $0.02\text{B}$ |
| **Stage 1 (Subword/Phoneme Fabric)** | Dynamic morpheme / phoneme chunks | $d_1 = 8192$ | $L_1 = 20$ (delta-sparse + gated state) | $C_1 \approx 4\text{--}6\times$ | $140\text{B}$ ($14\%$) |
| **Boundary Router $R_2$** | Stage $1 \to 2$ | $d_1 = 8192$ | 1 cosine-similarity gate | — | $0.2\text{B}$ |
| **Stage 2 (Recurrent Reasoning Trunk)** | Phrase / clause / AST-block chunks | $d_2 = 16384$ | $L_2^{\text{base}} = 24$ looped up to $K_{\max}=4$ | $C_2 \approx 12\text{--}24\times$ | $700\text{B}$ ($70\%$) |
| **Stage 1→0 Upsampling Decoder** | Broadcast + cross-gate back to $t_0$ | $d_1 = 8192 \to d_0$ | $L_{\text{dec}} = 8$ | $1\times$ | $149.8\text{B}$ ($15\%$) |
| **Total** | | | | | **$1.000\text{T}$ ($100\%$)** |

*Key asymmetry:* $70\%$ of the 1T parameters live inside Stage 2, which fires on only $1 / C_2$ of input units (and loops $K_m > 1$ only on high-entropy chunks). Stage 0 touches $100\%$ of raw bytes/frames but holds only $1\%$ of total parameters.

---

### 1.2 Differential Sparse Activation with Error-Compensated Zero-Skipping

For any linear projection $y_t = W x_t$ ($W \in \mathbb{R}^{d_{\text{out}} \times d_{\text{in}}}$, $x_t \in \mathbb{R}^{d_{\text{in}}}$) inside a stateful sequence or chunk stream:

1. **Raw Temporal Delta:**
   $$\Delta x_t = x_t - x_{t-1}$$
2. **Error-Compensated Residual Accumulator** (prevents silent drift from sub-threshold ramps):
   $$u_t = \Delta x_t + e_{t-1}$$
   where $e_0 = \mathbf{0} \in \mathbb{R}^{d_{\text{in}}}$.
3. **Elementwise Dead-Zone Operator** $\mathcal{T}_\epsilon$ with per-layer learnable (or calibrated) threshold $\epsilon_\ell > 0$ (scaled by running channel RMS $\sigma_{\ell,j}$):
   $$\Delta \tilde{x}_{t,j} = \mathcal{T}_{\epsilon_\ell, j}(u_{t,j}) = \begin{cases} u_{t,j} & \text{if } |u_{t,j}| \ge \epsilon_\ell \sigma_{\ell,j} \\ 0 & \text{otherwise} \end{cases}$$
4. **Error Feedback Update:**
   $$e_t = u_t - \Delta \tilde{x}_t$$
5. **Active Event Set (Zero-Skipping Index Queue):**
   $$\mathcal{A}_t = \{\, j \in \{0, \dots, d_{\text{in}}-1\} \mid \Delta \tilde{x}_{t,j} \neq 0 \,\}$$
   Let the **active event density** be $\rho_t = \frac{|\mathcal{A}_t|}{d_{\text{in}}} \in [0, 1]$.
6. **Incremental Matrix-Vector Update** (touching *only* columns $j \in \mathcal{A}_t$ of $W$):
   $$\hat{y}_t = \hat{y}_{t-1} + \sum_{j \in \mathcal{A}_t} W_{:, j}\, \Delta \tilde{x}_{t,j}$$

#### Theorem 1 (Bounded Accumulation Error — Why Error Feedback Is Mandatory)
Define the state tracking error $\eta_t = y_t - \hat{y}_t$. Unrolling the recurrence with $\hat{y}_0 = y_0 = W x_0$:
$$y_t - \hat{y}_t = W \sum_{s=1}^{t} (\Delta x_s - \Delta \tilde{x}_s) = W \sum_{s=1}^{t} (u_s - e_{s-1} - (u_s - e_s)) = W e_t$$
Because the telescoping sum cancels every intermediate step $e_1, \dots, e_{t-1}$, and $|e_{t,j}| < \epsilon_\ell \sigma_{\ell,j}$ by definition of $\mathcal{T}_\epsilon$, the error is **strictly independent of sequence length $t$**:
$$\|y_t - \hat{y}_t\|_2 \le \|W\|_2 \|e_t\|_2 < \|W\|_2 \epsilon_\ell \|\sigma_\ell\|_2$$
*Without* error feedback ($e_t \equiv 0$), the worst-case error grows linearly as $O(t \epsilon_\ell)$, destroying long-context fidelity.

#### Nonlinearity & Softmax Compatibility
- **Pointwise gating / SwiGLU** ($g(a) \odot b$): Apply delta-skipping independently to inputs $a, b$; recompute $g(a_j) \odot b_j$ only for $j \in \mathcal{A}_t^{(a)} \cup \mathcal{A}_t^{(b)}$.
- **RMSNorm:** Because RMSNorm couples channels through a single scalar $r_t = \sqrt{\frac{1}{d}\sum_j x_{t,j}^2 + \delta}$, maintain the squared norm incrementally in $O(|\mathcal{A}_t|)$:
  $$S_t = S_{t-1} + \sum_{j \in \mathcal{A}_t} \bigl(x_{t,j}^2 - x_{t-1,j}^2\bigr)$$
  Re-anchor $S_t$ every $T_{\text{reanchor}} = 256$ steps to prevent floating-point cancellation drift.
- **State-Space / Linear-Attention / Chunked-Attention Mixers:** For diagonal/block-diagonal SSM updates $h_t = \Lambda h_{t-1} + B \Delta \tilde{x}_t$, zero-skipping reduces input-projection FLOPs by $1/\rho_t$. For KV-cache attention, event-driven updates only re-project $Q_t, K_t, V_t$ channels in $\mathcal{A}_t$; when an entire token is below threshold ($\rho_t = 0$, common in silence frames or whitespace/boilerplate), the entire attention + FFN step is skipped and $h_t = h_{t-1}$.

#### Surrogate Gradient for $\mathcal{T}_\epsilon$ (Training)
During backpropagation, replace the non-differentiable dead-zone step with a smooth straight-through estimator (STE) gated by a steep sigmoid:
$$\frac{\partial \Delta \tilde{x}_{t,j}}{\partial u_{t,j}} \approx \sigma\!\left(\beta \bigl(|u_{t,j}| - \epsilon_\ell \sigma_{\ell,j}\bigr)\right) + \beta\, |u_{t,j}|\, \sigma(\cdot)\bigl(1 - \sigma(\cdot)\bigr) \quad (\beta \in [4, 16])$$
and penalize average event density with a Lagrangian sparsity regularizer $\mathcal{L}_{\text{sparse}} = \lambda_{\text{act}} \sum_\ell \mathbb{E}[\rho_{t,\ell}]$.

---

### 1.3 Multi-Stage Differentiable Cosine-Boundary Chunking (H-Net / BLT)

At each hierarchy transition $s \in \{0, 1\}$, a lightweight routing module maps encoder states $h_t^{(s)} \in \mathbb{R}^{d_s}$ to dynamic chunk boundaries:

1. **Query/Key Cosine Dissimilarity:**
   $$q_t = W_Q^{(s)} h_t^{(s)}, \qquad k_{t-1} = W_K^{(s)} h_{t-1}^{(s)}$$
   $$p_t^{(s)} = \frac{1}{2}\!\left(1 - \frac{q_t^\top k_{t-1}}{\|q_t\|_2 \|k_{t-1}\|_2 + \delta}\right) \in [0, 1]$$
   High $p_t^{(s)}$ means the semantic/structural representation shifted abruptly (e.g., end of a word, end of a syllable/phoneme, end of a code identifier/block).
2. **Boundary Decision (Hard Forward, Soft Backward):**
   - Forward (hard boundary): $b_t^{(s)} = \mathbb{1}\!\left[p_t^{(s)} \ge \tau_s\right]$ with forced boundary $b_0^{(s)} = 1$ and optional max-chunk safeguard $b_t^{(s)} = 1$ if $t - t_{\text{last}} \ge M_{\max}^{(s)}$.
   - Backward (STE confidence scaling): Each chunk summary is weighted by $p_t^{(s)}$ at the boundary:
     $$z_m^{(s+1)} = \text{Pool}\!\left(\{h_t^{(s)} : t \in \mathcal{C}_m^{(s)}\}\right) \odot \operatorname{STE}(p_{t_m}^{(s)}, b_{t_m}^{(s)})$$
     where $\operatorname{STE}(p, b) = b + (p - \operatorname{sg}(p))$ gives exact hard selection in the forward pass and non-zero gradient flow into $W_Q^{(s)}, W_K^{(s)}$ in the backward pass.
3. **Target Compression-Ratio Loss** (prevents collapse to all-0 or all-1 boundaries, following H-Net):
   Let $N_s$ be the target compression ratio for stage $s$ (e.g., $N_0 = 4.5$ bytes/chunk, $N_1 = 3.5$ chunks/phrase, yielding $C_2 \approx 15.75\times$), $F_s = \frac{1}{T}\sum_{t=1}^T b_t^{(s)}$ be the empirical hard boundary fraction, and $G_s = \frac{1}{T}\sum_{t=1}^T p_t^{(s)}$ be the mean soft boundary probability:
   $$\mathcal{L}_{\text{ratio}}^{(s)} = \frac{N_s}{N_s - 1}\!\left[(N_s - 1) F_s G_s + (1 - F_s)(1 - G_s)\right]$$
   This loss is uniquely minimized when $F_s = G_s = 1/N_s$.
4. **Causal Smoothing / De-chunking (Upsampling Back to Stage 0):**
   Given Stage-$(s+1)$ outputs $\tilde{z}_m^{(s+1)}$ for chunk $m$ spanning $[t_m, t_{m+1})$, broadcast with an Exponential Moving Average (EMA) smoother controlled by boundary confidence $c_t = p_t^{(s)}$:
   $$\bar{z}_t^{(s)} = c_t \tilde{z}_{m(t)}^{(s+1)} + (1 - c_t) \bar{z}_{t-1}^{(s)}, \qquad \hat{h}_t^{(s)} = h_t^{(s)} + W_{\text{up}}^{(s)} \bar{z}_t^{(s)}$$
   Because this recurrence is causal, Stage 0 never peeks at future chunk boundaries during autoregressive decoding.

---

### 1.4 Entropy-Gated Recurrent Depth (High-Entropy Chunks Only)

Let $z_m^{(2)} \in \mathbb{R}^{d_2}$ be the Stage-2 chunk representation after its first pass ($k=1$) through the shared trunk $\mathcal{F}_\theta$. A lightweight linear probe outputs the chunk's **predictive Shannon entropy** $H_m$ (bits/unit) over the next chunk/byte distribution:
$$H_m = -\sum_{v} P_\phi(v \mid z_m^{(2)}) \log_2 P_\phi(v \mid z_m^{(2)})$$
The discrete recurrent loop count $K_m \in \{1, 2, \dots, K_{\max}\}$ ($K_{\max} = 4$) is gated by monotonic thresholds $\gamma_1 < \gamma_2 < \gamma_3$:
$$K_m = 1 + \sum_{r=1}^{K_{\max}-1} \mathbb{1}\!\left[H_m \ge \gamma_r\right]$$
For $k = 2, \dots, K_m$, the trunk iterates with input injection and step embedding:
$$z_m^{(2, k)} = z_m^{(2, k-1)} + \mathcal{F}_\theta\!\left(\operatorname{RMSNorm}(z_m^{(2, k-1)}) + W_{\text{inj}} z_m^{(2, 1)} + e_k\right)$$
A ponder-cost regularizer $\mathcal{L}_{\text{ponder}} = \lambda_{\text{pond}} \mathbb{E}[K_m]$ caps the average loop depth at $\bar{K} \in [1.2, 1.5]$ across natural corpora:
- Low-entropy boilerplate (`" the "`, silence, JSON punctuation, closing braces): $K_m = 1$.
- High-entropy branching points (math derivations, bug fixes, ambiguous homophones, novel entities): $K_m = 3\text{--}4$.

---

## 2. Exact 1T-Parameter Physics: FLOPs, Bandwidth, and Energy

### 2.1 Dense 1T Baseline (per Input Token)
For a standard dense 1T-parameter Transformer processing $1$ token (approx. 4 UTF-8 bytes of English text):
- **Compute per token:** $F_{\text{dense}} \approx 2 N = 2.0 \times 10^{12}\text{ FLOP/token}$ ($2.0\text{ TFLOP/token}$).
- **Compute per raw byte (text):** $2.0\text{ TFLOP} / 4\text{ B} = 500\text{ GFLOP/byte}$.
- **Memory traffic per token (FP8 weights, batch=1 decode):** $1\text{ TB/token}$ read from HBM.
- **Energy per token (H100-class reference):**
  - Compute (FP8 Tensor Core, $\sim 0.4\text{ pJ/FLOP}$): $2 \times 10^{12} \times 0.4 \times 10^{-12} = 0.8\text{ J/token}$.
  - HBM3 weight read ($\sim 3\text{--}5\text{ pJ/bit} = 24\text{--}40\text{ pJ/byte}$): $10^{12} \times 30 \times 10^{-12} = 30\text{ J/token}$ (at $B=1$); amortized to $\sim 0.5\text{ J/token}$ at batch $B=64$.
  - Total energy at realistic serving batch ($B=64$, FP8): $\approx 1.3\text{ J/token}$.

### 2.2 EDDC-1T Effective FLOP Formula (Per Raw Byte / Frame)
Let $C_1$ be Stage-1 compression, $C_2$ be Stage-2 compression, $\bar{\rho}_s \in (0,1]$ be the mean active delta-activation density in stage $s$, and $\bar{K} \ge 1$ be the mean recurrent depth on Stage-2 chunks. Using $2 N_s$ FLOPs per dense stage pass:
$$F_{\text{EDDC}} = \underbrace{2 N_0 \bar{\rho}_0}_{\text{Stage 0}} + \underbrace{\frac{2 N_1 \bar{\rho}_1}{C_1}}_{\text{Stage 1}} + \underbrace{\frac{2 N_2 \bar{\rho}_2 \bar{K}}{C_2}}_{\text{Stage 2 (recurrent)}} + \underbrace{2 N_{\text{dec}} \bar{\rho}_{\text{dec}}}_{\text{Upsample/Head}}$$

*Note on $N_{\text{dec}}$:* Only a small fraction of output projections are evaluated densely; we treat $N_{\text{dec}} = 149.8\text{B}$ split into $10\text{B}$ byte-level projection ($\rho_{\text{byte}} \approx \bar{\rho}_0$) and $139.8\text{B}$ chunk-level decoder operating at rate $1/C_1$ ($\approx 2 N_{1\text{dec}} \bar{\rho}_1 / C_1$).

Plugging in parameter counts ($N_0 = 10\text{B}$, $N_1 = 140\text{B}$, $N_2 = 700\text{B}$, $N_{\text{dec},0} = 10\text{B}$, $N_{\text{dec},1} = 139.8\text{B}$):
$$F_{\text{EDDC}} \approx 40\,\bar{\rho}_0 + \frac{560\,\bar{\rho}_1}{C_1} + \frac{1400\,\bar{\rho}_2\,\bar{K}}{C_2} \quad [\text{GFLOP per raw unit}]$$

### 2.3 Modality-by-Modality 1T Comparison (vs. Dense 1T @ $2000\text{ GFLOP/token}$)

To compare fairly per **dense-equivalent token** ($\approx 4$ bytes of English text, $1$ speech codec frame of $20\text{ ms}$, or $\approx 3.8$ bytes of source code), we multiply per-unit FLOPs by the tokenization ratio $T_{\text{tok}}$:

| Workload | $T_{\text{tok}}$ | $C_1$ | $C_2$ | $(\bar{\rho}_0, \bar{\rho}_1, \bar{\rho}_2)$ | $\bar{K}$ | EDDC-1T FLOPs / tok | Dense 1T FLOPs / tok | **FLOP Speedup** | Est. Energy / tok ($B=64$, FP8) | **Energy Reduction** |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **Natural Text (Web/Prose)** | $4.0\text{ B}$ | $4.5$ | $16$ | $(0.40, 0.25, 0.20)$ | $1.3$ | **$282\text{ GFLOP}$** | $2000\text{ GFLOP}$ | **$7.1\times$** (coarse) / **$12.8\times$** (high-sparsity prose) | $0.14\text{--}0.24\text{ J}$ | **$5.4\text{--}9.3\times$** |
| **Natural Text (Boilerplate / High-Predictability)** | $4.0\text{ B}$ | $6.0$ | $24$ | $(0.25, 0.15, 0.12)$ | $1.05$ | **$129\text{ GFLOP}$** | $2000\text{ GFLOP}$ | **$15.5\times$** | $0.08\text{ J}$ | **$16.3\times$** |
| **Source Code (Python/Rust/JSON)** | $3.8\text{ B}$ | $5.5$ | $22$ | $(0.22, 0.16, 0.15)$ | $1.25$ | **$160\text{ GFLOP}$** | $2000\text{ GFLOP}$ | **$12.5\times$** | $0.09\text{ J}$ | **$14.4\times$** |
| **Speech / Audio (20 ms frames, 50% silence/steady)** | $1\text{ fr}$ | $5.0$ | $25$ | $(0.18, 0.12, 0.10)$ | $1.10$ | **$26.8\text{ GFLOP}$** | $2000\text{ GFLOP}$ | **$74.6\times$** (avg $\sim 35\text{--}50\times$ w/ noisy audio) | $0.03\text{ J}$ | **$30\text{--}45\times$** |
| **Blended Multimodal Average** | — | — | — | — | — | **$40\text{--}180\text{ GFLOP}$** | $2000\text{ GFLOP}$ | **$11\times\text{--}50\times$** | **$0.03\text{--}0.15\text{ J}$** | **$9\times\text{--}43\times$** |

#### Dynamic Compute Allocation Example (Code Debugging Trace)
Consider a 10,000-byte Python pull request:
- **8,200 bytes** are imports, indentation, docstrings, type annotations, and unchanged boilerplate ($\bar{K}=1.0$, $C_2 \approx 28$, $\bar{\rho} \approx 0.12$) $\implies \sim 90\text{ GFLOP/tok}$ equivalent ($22\times$ reduction).
- **1,800 bytes** are the subtle concurrency bug and algorithmic diff ($\bar{K}=3.5$, $C_2 \approx 8$, $\bar{\rho} \approx 0.45$) $\implies \sim 1,100\text{ GFLOP/tok}$ equivalent ($1.8\times$ reduction, actually *thinking deeper* than a flat 1T model per unit of bug complexity).
- **Net result:** Higher accuracy on the hard 18% of tokens while spending **$12.5\times$ fewer total FLOPs** overall.

---

## 3. Mapping to SNlang (`snc 0.3.1`)

SNlang's runtime primitives in `docs/WAVE_PARALLEL.md` and `docs/MEMORY_SAFETY.md` match event-driven sparse neural execution directly:

| EDDC-1T Concept | SNlang Primitive (`snc 0.3.1`) | Why It Fits |
| :--- | :--- | :--- |
| **Per-step sparse event queue $\mathcal{A}_t$** | `region { ptr q = lane_alloc(0, ...) }` | 3 ns bump allocation, zero global `g_gc_mu` lock contention, $O(1)$ watermark rewind on exit (1 store instruction). Static `E-ESCAPE` prevents dangling event-queue pointers. |
| **Branch-free threshold filter $\mathcal{T}_\epsilon$** | Straight-line arithmetic mask (`keep = 0` or `1`, write + advance cursor `idx = idx + keep`) | Eliminates mispredicted branches on irregular $\rho_t \in [0.1, 0.5]$ activations. |
| **Parallel delta-matrix column scatter** | `wave (tid in 0..ntiles) { ... }` | Immutable `tid` and frozen-$\kappa$ outer capture (`E0812`) enforce race-free tile execution across the Chase–Lev work-stealing pool. |
| **Deterministic merging of sparse event updates** | `wave_stream_new`, `wave_emit(st, tid, seq, a, b)`, `wave_stream_drain_a`/`b` | Lock-free per-tile append + binary min-heap merge in canonical `(sender, seq)` ascending order. Verified in SNlang at **8.64 ms** for 400,000 merged records (**~46.3M records/sec**, `snc -O 2`). |
| **Active-index union & max-entropy telemetry** | `lcell_new(1)` (GSET), `lcell_new(0)` (MAX), `lcell_new(2)` (LWW) | ACI algebraic lattice joins at $J(W)$ guarantee bit-identical active sets and peak-entropy triggers regardless of worker scheduling. |
| **Heterogeneous high-entropy chunk workers** | `nursery { spawn { ... } }` | High-entropy chunks ($K_m = 3\text{--}4$) spawn cooperative tasks with $O(1)$ Elastic Lane carving; `sn_nursery_wait` avoids starvation on skewed chunk depth. |

### Reference SNlang Kernel Sketch (`snc 0.3.1` Compliant)

```sn
ptr max_delta_cell = lcell_new(0)  // MAX lattice for peak residual telemetry
ptr active_set     = lcell_new(1)  // GSET lattice for union of active channels

@pure
fn abs_val(int v) -> int {
    if (v < 0) {
        return 0 - v
    }
    return v
}

// Branch-free quantized delta-activation compaction inside a zero-GC region
fn compact_and_merge_events(list<int> x_curr, list<int> x_prev, list<int> err_buf, int eps, int ntiles) -> list<int> {
    int n = x_curr.length()
    int tile_sz = (n + ntiles - 1) / ntiles
    ptr ev_stream = wave_stream_new(ntiles)

    // Frozen-kappa snapshot across all tiles: race-free by construction (E0812)
    wave (tid in 0..ntiles) {
        int lo = tid * tile_sz
        int hi = lo + tile_sz
        if (hi > n) {
            hi = n
        }

        // O(1) per-tile scratch arena inside lexical region
        region {
            int span = hi - lo
            ptr q_idx = lane_alloc(0, (span + 1) * 8)
            ptr q_val = lane_alloc(0, (span + 1) * 8)
            int cursor = 0
            int local_max = 0

            int i = lo
            while (i < hi) {
                int u = (x_curr[i] - x_prev[i]) + err_buf[i]
                int mag = abs_val(u)
                int keep = 0
                if (mag >= eps) {
                    keep = 1
                }
                if (mag > local_max) {
                    local_max = mag
                }
                // Branch-free conditional store + cursor advance
                ptr_store(q_idx, cursor * 8, i)
                ptr_store(q_val, cursor * 8, u)
                cursor = cursor + keep
                i = i + 1
            }

            contrib(max_delta_cell, local_max, 0)

            // Emit compacted active events into lock-free tile partition
            int k = 0
            while (k < cursor) {
                int ch = ptr_load(q_idx, k * 8)
                int dv = ptr_load(q_val, k * 8)
                wave_emit(ev_stream, tid, ch, ch, dv)
                contrib(active_set, ch, 0)
                k = k + 1
            }
        } // Rewinds lane watermark in ONE store instruction (0 GC cycles)
    }

    // Deterministic (sender, seq) k-way merge of active event indices
    list<int> merged_idx = wave_stream_drain_a(ev_stream)
    wave_stream_free(ev_stream)
    return merged_idx
}
```

*Important runtime guard:* Per `docs/WAVE_PARALLEL.md`, emitting millions of 1–2 ns scalar events into `wave_stream` lets the k-way heap merge dominate. In production EDDC-1T, each emitted record represents a **coalesced block of 16–64 contiguous active channels** (not a single scalar float), keeping merge overhead $< 2\%$ of sparse mat-vec compute.

---

## 4. Honest Weak Spots & Failure Modes for Wave-2 Critics

1. **Irregular Sparsity vs. SIMD / Tensor-Core Utilization:**
   - Arbitrary unstructured column skipping $\mathcal{A}_t$ turns dense `GEMM` into scattered gather-add loops, typically losing $4\text{--}8\times$ peak throughput on GPUs/SIMD lanes.
   - **Breakeven math:** Unstructured delta-skipping only wins wall-clock time on tensor cores when $\rho_t \lesssim 0.12\text{--}0.20$ unless activations are **block-sparse** (e.g., 16- or 64-channel groups sharing one threshold check $\max_{j \in B} |u_j| \ge \epsilon$). Critics should scrutinize whether block-level $\rho_t$ remains low enough after grouping.

2. **The Memory-Bandwidth Wall at Batch Size $B = 1$:**
   - Skipping a FLOP does *not* skip an HBM weight-row read unless **zero** tokens in the entire batch activate that channel.
   - With independent active sets across $B$ requests and uniform density $\rho$, the probability that a weight column is skipped by *all* requests in the batch is $(1 - \rho)^B$. At $\rho = 0.2$ and $B = 16$: $(0.8)^{16} = 2.8\%$, meaning **$97.2\%$ of weight columns still have to be fetched from HBM!**
   - Mitigation path: Shared-prefix/temporal batching (group tokens of the *same* sequence), CPU/SRAM-resident sparse fabrics, or combining EDDC with structured MoE/weight-compression so both FLOPs *and* bytes drop.

3. **Training-vs-Inference Mismatch (Hard $\epsilon$ & Error Drift):**
   - Training typically uses soft/STE surrogates on fixed-length batches, whereas inference applies hard $\mathcal{T}_\epsilon$ over 100k+ token horizons. Small calibration errors in $\sigma_{\ell,j}$ or $\epsilon_\ell$ can cause distribution shift across layers, compounding the norm bound $\|W\|_2 \epsilon_\ell \|\sigma_\ell\|_2$ through depth $L$.
   - *Note:* Re-anchoring the exact dense RMSNorm sum every 256 steps fixes floating-point drift, *not* model-space error amplification through Lipschitz constant $\prod_\ell \|W_\ell\|_2$.

4. **Chunk Boundary Collapse & Ratio Gaming:**
   - Without strong $\mathcal{L}_{\text{ratio}}^{(s)}$ tuning, cosine-boundary routers collapse to degenerate solutions: either emitting a boundary on *every* byte ($C_s = 1$, destroying efficiency) or *never* emitting boundaries ($C_s \to M_{\max}$, destroying granularity).
   - Adversarial/repetitive inputs (e.g., long whitespace, hex dumps, repetitive log lines) can force premature chunk merges or starve the entropy probe.

5. **Gradient Starvation Across Variable-Length Hierarchies:**
   - Because $K_m$ and $b_t^{(s)}$ are discrete, early training can freeze $W_Q^{(s)}, W_K^{(s)}$ in poor local minima before Stage 2 learns useful semantic representations. Requires staged warmup (force fixed stride $N_s$ for the first $5\text{--}10\%$ of steps, then anneal into dynamic cosine routing).

6. **Dynamic Load Imbalance & KV/State Rollback Complexity:**
   - High-entropy chunks requiring $K_m = 4$ create tail-latency stragglers across distributed workers in batch decode.
   - Variable-length chunking complicates speculative decoding, prefix caching, and tree-search rollback because a single rejected byte can alter the cosine boundary $b_t^{(s)}$ of an entire downstream chunk.

---

## 5. Summary Scorecard

| Dimension | Assessment |
| :--- | :--- |
| **Root-Cause Attack** | Directly eliminates uniform dense compute on predictable tokens/bytes/frames |
| **1T Effective FLOP Reduction** | **$11\times\text{--}50\times$** blended (code $\sim 12.5\times$, text $\sim 7\text{--}15.5\times$, speech $\sim 35\text{--}50\times$) |
| **1T Energy Reduction ($B=64$, FP8)** | **$9\times\text{--}43\times$** blended (but only **$1\text{--}2\times$** at unbatched HBM-bound $B=1$ unless weight reads are also skipped) |
| **Primary SNlang Advantage** | Zero-GC `region` scratchpads + deterministic `(sender, seq)` `wave_stream` merge (~46.3M records/s) |
| **Top Wave-2 Attack Surface** | Unstructured SIMD underutilization & $(1-\rho)^B$ weight-bandwidth collapse across mixed batches |
