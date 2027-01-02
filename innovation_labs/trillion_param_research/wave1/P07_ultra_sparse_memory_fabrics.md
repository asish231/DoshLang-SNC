# P07 — Ultra-Sparse Routing-Only / Product-Key Memory Fabrics for 1T Parameters

> **Track:** Wave-1 Proposal P07 · 1-Trillion-Parameter Post-Matrix AI Research Marathon  
> **Repository:** `DoshLang-SNC` (proposal-only; no source code modified)  
> **Core Thesis:** Replace dense Feed-Forward Networks (FFNs) with **sub-linear $O(\sqrt{M})$ Product-Key / Hilbert-indexed passive memory banks** where **99.90%–99.985%** of a ~1-Trillion-parameter model is zero-compute indexed memory, activating only **3.8M–15.2M memory parameters** (**87.4M total non-embedding active parameters** in `P07-UltraTiny`) per token at **0.357–1.733 GFLOPs/token** (**1,154×–5,598× lower** than a dense 1T forward pass).

---

## 1. Executive Framing & Architectural Family

Conventional 1T dense Transformers couple *knowledge capacity* ($N$ parameters) linearly to *compute per token* ($2N \approx 2\text{ TFLOPs/token}$ forward, $6N \approx 6\text{ TFLOPs/token}$ train). Even coarse-grained MoE models (e.g., 8–128 experts, top-2 routing) activate $10\text{B–}150\text{B}$ parameters per token and remain bound to large GEMM kernels.

**P07 (PKM-Hilbert Fabric)** decouples capacity from compute at the limit of granularity: **single-neuron / rank-1 FFN slots** indexed in $O(\sqrt{M})$ time via Cartesian product-key routing and physically laid out along a **2D Hilbert / Morton space-filling curve** so that correlated memory slots co-locate in cache lines, DRAM rows, and NVMe 4 KB pages.

We specify two exact 1T-parameter reference points for Wave-2 analysis:

| Metric | **P07-UltraTiny** (Extreme Sparsity) | **P07-Base** (Balanced Backbone) | Dense 1T Baseline |
|---|---:|---:|---:|
| Layers $L$ (all routing+attn, $L_{\text{dense}}=0$) | 58 | 58 | ~120 |
| Residual width $d$ | 512 | 2,048 | 25,600 |
| Memory grid side $m$ ($M = m^2$ slots/layer) | 4,096 ($M = 2^{24} = 16{,}777{,}216$) | 2,048 ($M = 2^{22} = 4{,}194{,}304$) | — |
| Slot parameterization (`PEER` rank-1: $\mathbf{u}_i, \mathbf{v}_i \in \mathbb{R}^d$) | $2d = 1{,}024$ params/slot | $2d = 4{,}096$ params/slot | — |
| Routing heads $H$, top-$k$ per head ($k_{\text{tot}} = Hk$) | $H=4, k=16$ ($k_{\text{tot}}=64$) | $H=4, k=16$ ($k_{\text{tot}}=64$) | — |
| Sub-key dim $d_{\text{sub}} = d_k / 2$ (shared across $H$) | 64 ($d_k = 128$) | 128 ($d_k = 256$) | — |
| **Passive memory bank params** | **996.4B (99.985%)** | **996.4B (99.898%)** | 0 (0%) |
| Active sub-key params (shared $C_1, C_2$ per layer) | 30.41M | 30.41M | — |
| Active GQA Attention params (16Q / 4KV) | 38.01M | 608.17M | ~330B |
| Active Router query proj ($W_q: \mathbb{R}^d \to \mathbb{R}^{H d_k}$) | 15.20M | 121.63M | — |
| Tied Embedding params ($V = 128\text{k}$) | 65.54M | 262.14M | ~3.3B |
| **Grand Total Parameters** | **996.6B (~1.00T)** | **997.5B (~1.00T)** | **1,000B** |
| Active **memory-bank** params/token | **3.80M** | **15.20M** | — |
| **Total active non-emb params/token** | **87.43M** | **775.42M** | 1,000B |
| Forward FLOPs/tok (excl. LM head & ctx $S$) | **0.357 GFLOPs** (**5,598×** lower) | **1.733 GFLOPs** (**1,154×** lower) | 2,000 GFLOPs |
| Forward FLOPs/tok (incl. LM head, excl. ctx $S$) | **0.488 GFLOPs** (**4,095×** lower) | **2.258 GFLOPs** (**886×** lower) | 2,000 GFLOPs |
| Slot byte size (BF16 / INT8 / INT4) | 2,048 B / 1,024 B / 512 B | 8,192 B / 4,096 B / 2,048 B | — |
| Bank bytes read/tok (BF16 / INT8 / INT4) | 7.60 / 3.80 / **1.90 MB** | 60.81 / 30.41 / **15.20 MB** | ~2 TB (BF16) |

*Note on attention sequence term:* At context length $S$, the GQA dot-product term adds $4 L d S$ FLOPs/token (for `P07-UltraTiny` at $S=4096$: $4 \times 58 \times 512 \times 4096 \approx 0.487\text{ GFLOPs}$, keeping total FLOPs $<1\text{ GFLOPs/tok}$).

---

## 2. Exact Mathematical Mechanism

Each transformer layer $\ell \in \{1, \dots, L\}$ replaces the dense SwiGLU FFN with a **Product-Key + Hilbert-Indexed Rank-1 Memory Fabric** $\mathcal{M}_\ell$ containing $M = m^2$ passive slots.

### 2.1 Sub-Linear $O(\sqrt{M})$ Cartesian Product-Key Routing

Given normalized residual token state $\mathbf{x} \in \mathbb{R}^d$, $H$ routing heads project $\mathbf{x}$ into sub-queries:
$$\mathbf{q}^{(h)} = W_q^{(h)} \operatorname{RMSNorm}(\mathbf{x}) = \begin{bmatrix}\mathbf{q}^{(h)}_1 \\ \mathbf{q}^{(h)}_2\end{bmatrix} \in \mathbb{R}^{d_k}, \qquad \mathbf{q}^{(h)}_1, \mathbf{q}^{(h)}_2 \in \mathbb{R}^{d_{\text{sub}}},\; d_{\text{sub}} = \frac{d_k}{2}.$$

Instead of storing $M = m^2$ full keys $\mathbf{K} \in \mathbb{R}^{M \times d_k}$ (which would require $O(M d_k)$ FLOPs to score), we store two **shared** sub-key codebooks per layer:
$$C_1, C_2 \in \mathbb{R}^{m \times d_{\text{sub}}}, \qquad \mathcal{K} = \bigl\{\, [c_{1,i};\, c_{2,j}] \;\big|\; (i, j) \in \{0,\dots,m-1\}^2 \,\bigr\}.$$

For each head $h \in \{1,\dots,H\}$:
1. **Factorized sub-key scoring** — $O(m d_{\text{sub}}) = O(\sqrt{M}\, d_{\text{sub}})$:
   $$\mathbf{s}^{(h)}_1 = C_1 \mathbf{q}^{(h)}_1 \in \mathbb{R}^m, \qquad \mathbf{s}^{(h)}_2 = C_2 \mathbf{q}^{(h)}_2 \in \mathbb{R}^m.$$
2. **Factorized exact Top-$k$ Cartesian selection** — $O(\sqrt{M} + k \log k)$:
   $$\mathcal{I}^{(h)}_1 = \operatorname{TopK}_k(\mathbf{s}^{(h)}_1), \qquad \mathcal{I}^{(h)}_2 = \operatorname{TopK}_k(\mathbf{s}^{(h)}_2).$$
   By monotonicity of addition, the global Top-$k$ over all $M = m^2$ pairs **must** lie in the $k^2$-element candidate box $\mathcal{I}^{(h)}_1 \times \mathcal{I}^{(h)}_2$ (here $k=16 \implies k^2 = 256$ candidates instead of $M = 16.77\text{M}$!):
   $$\mathcal{T}^{(h)} = \operatorname{TopK}_k\Bigl\{\,\bigl((i, j),\, s^{(h)}_{1,i} + s^{(h)}_{2,j}\bigr) \;\Big|\; i \in \mathcal{I}^{(h)}_1,\; j \in \mathcal{I}^{(h)}_2\,\Bigr\}.$$
3. **Zero-matrix complexity check:**
   - Naive lookup: $M = 16{,}777{,}216$ inner products ($2 M d_k \approx 4.29\text{ GFLOPs/layer/head}$).
   - Product-key lookup: $2 m = 8{,}192$ inner products + $k^2 = 256$ scalar adds (**$2{,}048\times$ fewer scoring FLOPs**, $2 m d_{\text{sub}}$ FLOPs).

### 2.2 Hilbert-Curve Spatial Indexing (Replacing Row-Major Slot Tables)

The winning coordinate pair $(i, j) \in [0, 2^p)^2$ (where $m = 2^p$: $p=12$ for `P07-UltraTiny`, $p=11$ for `P07-Base`) is mapped to a **1D physical slot address** via a bijective space-filling curve:
$$a = \mathcal{H}_p(i, j) \in [0, 2^{2p}), \qquad \text{addr}(i, j) = \text{base}_\ell + \mathcal{H}_p(i, j) \cdot B_{\text{slot}},$$
where $B_{\text{slot}}$ is the slot byte size (e.g., 512 B for `P07-UltraTiny` INT4, or 2,048 B for `P07-Base` INT4).

**Why Hilbert over Row-Major for Product-Key Fabrics?**
The sub-key codebooks $C_1, C_2$ undergo *post-training or periodic spectral sorting* so that adjacent indices $i \pm 1$ and $j \pm 1$ have high cosine similarity ($\text{sim}(c_{1,i}, c_{1,i+1}) \approx 1$). Under that ordering, the Top-$k$ neighborhood of a query $\mathbf{q}$ forms a **compact 2D cluster** in $(i, j)$-space.
- Under **row-major** layout, a $4 \times 4$ neighborhood spans 4 memory pages separated by stride $m \cdot B_{\text{slot}}$ (e.g., $4096 \times 512\text{ B} = 2\text{ MB}$ — guaranteed TLB + DRAM row-buffer miss on every row!).
- Under **Hilbert layout** ($\mathcal{H}_p$), a $b \times b$ spatial neighborhood maps to $O(1)$ contiguous curve segments on average (Moon et al. 2001), turning $k=16$ scattered random reads into **1–3 contiguous cache-line / NVMe page bursts**.

### 2.3 Rank-1 Passive Value Retrieval (Replacing Dense FFN GEMMs)

Each retrieved slot $a = \mathcal{H}_p(i, j)$ stores a passive rank-1 gated expert pair $(\mathbf{u}_a, \mathbf{v}_a) \in \mathbb{R}^d \times \mathbb{R}^d$ (PEER-style; zero bias, zero intermediate matrix). With routing weights
$$w^{(h)}_a = \frac{\exp\!\bigl((s^{(h)}_{1,i} + s^{(h)}_{2,j})/\tau\bigr)}{\sum_{(i',j') \in \mathcal{T}^{(h)}} \exp\!\bigl((s^{(h)}_{1,i'} + s^{(h)}_{2,j'})/\tau\bigr)},$$
the layer's memory output is a pure sparse vector accumulation:
$$\operatorname{Mem}_\ell(\mathbf{x}) = \sum_{h=1}^{H} \sum_{a \in \mathcal{T}^{(h)}} w^{(h)}_a \cdot \operatorname{SiLU}\!\bigl(\langle \mathbf{u}_a, \mathbf{x} \rangle\bigr)\,\mathbf{v}_a.$$

**FLOPs per retrieved slot:**
- Input dot product $\langle \mathbf{u}_a, \mathbf{x} \rangle$: $2d$ FLOPs
- Scalar gate $\operatorname{SiLU}(\cdot)$ and weight $w_a^{(h)}$: $O(1)$ FLOPs
- Scaled accumulation into residual $\mathbf{v}_a$: $2d$ FLOPs
- **Total:** $4d$ FLOPs/slot $= 2 \times (2d)$ FLOPs/slot. Across $L=58$ layers and $k_{\text{tot}}=64$ slots/layer:
  - `P07-UltraTiny` ($d=512$): $58 \times 64 \times 2{,}048 = \mathbf{7.60\text{ MFLOPs/token}}$ of memory compute.
  - `P07-Base` ($d=2048$): $58 \times 64 \times 8{,}192 = \mathbf{30.41\text{ MFLOPs/token}}$ of memory compute.

*(Pure PKM variant sets $\mathbf{u}_a \equiv \mathbf{e}$ so only $\mathbf{v}_a \in \mathbb{R}^d$ is fetched — halving memory bytes and FLOPs at the cost of removing input-dependent gating inside the slot.)*

---

## 3. Exact 1T-Parameter Physics

### 3.1 Storage Footprint & Hardware Tiering (RAM / NVMe / SSD)

Because the passive bank is strictly read-only at inference and has **0.9964T parameters** in both reference configs:

| Precision | Bytes/param | Total 1T Passive Bank | `P07-UltraTiny` Slot Size | `P07-Base` Slot Size |
|---|---:|---:|---:|---:|
| FP32 (master/optimizer) | 4 B | 3,985.7 GB (3,712 GiB) | 4,096 B | 16,384 B |
| BF16 / FP16 | 2 B | **1,992.9 GB (1,856 GiB)** | 2,048 B | 8,192 B |
| INT8 / FP8 | 1 B | **996.4 GB (928 GiB)** | 1,024 B | 4,096 B |
| INT4 / NF4 | 0.5 B | **498.2 GB (464 GiB)** | **512 B** | **2,048 B** |

**Three-Tier Physical Memory Hierarchy (Single Workstation to 1-Node Server):**
- **Tier 0 — HBM / SRAM / L3 Cache (~1–4 GB):** Active backbone (`87.4M`–`775M` params), shared sub-keys $C_1, C_2$ (`30.4M` params = `60.8 MB` BF16), and a **hot Hilbert-segment cache** (top 0.1%Zipfian slots serve ~30–40% of token lookups).
- **Tier 1 — Host DDR5 / CXL DRAM (512 GB – 1 TB):** Holds the entire **INT4 (`498 GB`)** or **INT8 (`996 GB`)** passive bank pinned in hugepages (`2 MB` TLB entries). At **1.90 MB/tok** (`P07-UltraTiny` INT4) across 8-channel DDR5 (~300 GB/s theoretical, ~150 GB/s random-page effective), bandwidth ceiling is **~78,000 tok/s** batched — though **latency-bound** at batch-1 (see §5).
- **Tier 2 — Striped PCIe Gen5 NVMe Array (for BF16 2 TB or laptop 64 GB RAM):** Memory-mapped Hilbert-ordered bank files (`slot_size` aligned to 4 KB pages). With `8×` PCIe Gen5 NVMe (~50 GB/s sequential, ~4–8 GB/s random 4 KB QD32):
  - `P07-UltraTiny` (`1.90 MB/tok` INT4) needs ~3,712 individual 512 B reads (or ~1,000–2,000 coalesced 4 KB pages under Hilbert clustering).
  - *Honest ceiling:* At 1,000 random 4 KB IOPS/token across 58 sequential layers, batch-1 latency is dominated by $58 \times t_{\text{NVMe}} \approx 58 \times 80\text{ µs} \approx 4.6\text{ ms/layer}$ (**~2–4 tok/s** batch-1 without cross-layer prefetching). Layer-ahead **speculative routing** (predicting $\mathbf{q}_{\ell+1}$ from $\mathbf{x}_\ell$) hides SSD latency inside batch $\ge 32$.

### 3.2 Arithmetic Intensity (The Roofline Truth)

For each retrieved slot of $P_{\text{slot}} = 2d$ parameters:
$$\text{AI}_{\text{bank}} = \frac{2 P_{\text{slot}}\text{ FLOPs}}{b_{\text{param}} P_{\text{slot}}\text{ bytes}} = \frac{2}{b_{\text{param}}}\;\text{FLOP/byte}.$$

| Precision | Bytes/param ($b_{\text{param}}$) | Bank AI (FLOP/byte) | H100 Roofline Ridge Point (~295 FLOP/B) | Utilization Regime |
|---|---:|---:|---:|---|
| BF16 | 2.0 | **1.0 FLOP/B** | ~295 FLOP/B | **~295× memory-bound** |
| INT8 | 1.0 | **2.0 FLOP/B** | ~295 FLOP/B | **~148× memory-bound** |
| INT4 | 0.5 | **4.0 FLOP/B** | ~295 FLOP/B | **~74× memory-bound** |

Unlike dense GEMMs (where batching $B$ tokens multiplies AI by $B$), **individual memory slots are rarely hit by multiple tokens in the same micro-batch** ($P(\text{collision}) \approx B \cdot k_{\text{tot}} / M \approx 10^{-3}$ for $B=256, M=16.7\text{M}$). Therefore, **AI stays flat at 1–4 FLOP/byte even during large-batch training.**

### 3.3 Load-Balancing, Router Collapse & Dead-Slot Math

With $M = 2^{24} = 16.77\text{M}$ slots per layer, standard auxiliary load-balancing loss fails silently because empirical batch utilization over $B$ tokens covers at most $B \cdot H k \ll M$ slots (e.g., at $B = 64\text{k}$ tokens, $B \cdot 64 = 4.19\text{M} < M$).

Define the marginal selection probability along each axis $r \in \{1, 2\}$ of the product key:
$$p_{r}(i) = \frac{1}{B H} \sum_{b=1}^{B} \sum_{h=1}^{H} \mathbb{I}\!\bigl[i \in \mathcal{I}^{(b,h)}_r\bigr], \qquad \sum_{i=0}^{m-1} p_r(i) = k.$$

**Factorized Balance Theorem:** Because the joint routing distribution decomposes over the Cartesian grid, maximizing the joint entropy $H(p_{1,2}) \le \log M = 2 \log m$ is tightly lower-bounded by independently balancing the **two $m$-sized sub-key axes**:
$$\mathcal{L}_{\text{bal}} = \lambda \sum_{r \in \{1,2\}} m \sum_{i=0}^{m-1} \bar{p}_r(i) \cdot \bar{w}_r(i),$$
where $\bar{p}_r(i)$ is the dispatch fraction and $\bar{w}_r(i)$ is the mean softmax routing mass onto sub-key $i$.
- **Why this works at $M = 16.7\text{M}$:** Each sub-key $i \in [0, m)$ has expected hit count $E[n_i] = \frac{B H k}{m}$. For $B=4096, H=4, k=16, m=4096$: $E[n_i] = \mathbf{64\text{ hits/sub-key/batch}}$ — completely statistically well-conditioned, eliminating the variance explosion of flat $M$-way balancing!
- **Dead-Slot Risk (Multiplicative Collapse):** Even if marginal axes are uniform ($p_1(i) = k/m, p_2(j) = k/m$), correlated sub-queries can leave off-diagonal quadrants empty. Define the **effective slot coverage**:
  $$M_{\text{eff}} = \exp\!\bigl(H(p_{1,2})\bigr), \qquad \text{Dead Fraction} = 1 - \frac{|\{a : n_a > 0\}|}{M}.$$
  If $\mathbf{q}_1, \mathbf{q}_2$ collapse to rank-$r$ correlation, $M_{\text{eff}}$ drops from $m^2$ to $O(m^{1+\alpha})$ ($\alpha < 1$). Mitigation:
  1. **Orthogonal / Sinkhorn sub-key whitening:** Periodic BatchNorm / RMSNorm + random orthogonal rotation on $(\mathbf{q}_1, \mathbf{q}_2)$ so marginals stay isotropic.
  2. **Loss-free dynamic bias (DeepSeek-V3 style):** Maintain a passive offset $b_{r,i}$ incremented by $-\gamma \operatorname{sign}(n_{r,i} - \bar{n})$ inside `lcell` counters (see §4) without polluting the gradient graph.
  3. **Slot resurrection:** Slots with zero hits over $T_{\text{dead}}$ steps are re-initialized from noisy perturbations of the top-1% hottest slots (with halved routing bias).

---

## 4. Mapping to SNlang (`DoshLang-SNC`)

We map the fabric directly onto **implemented** SNlang primitives while flagging exact **slice-1 vs. slice-2** boundaries from `SNLANG_SPEC.md`:

| Fabric Component | SNlang Primitive (Verified in Repo) | Role & Compile-Time Guarantee | Slice-1 Boundary / Extension Needed |
|---|---|---|---|
| **2D Product-Key → Physical Slot Index** | `morton_index(i, j)` / `morton_x(k)` / `morton_y(k)` (`std`/SFC runtime, BMI2 PDEP/PEXT on x86-64, ~2 ns soft-path on arm64) | Pure bit-interleave address computation; contiguous square power-of-two grid (`E-SFC`), zero-fixup `to_bytes`/`from_bytes` serialization | Slice-1 `morton list<int, dims=[n1,n2]>` stores `int` only; 1T fabric needs a **packed byte-block / FP8 / INT4 slot payload** extension (or flat byte arena indexed by `hilbert_code` / `morton_index`). |
| **Sparse Segment Range Query (Cluster Prefetch)** | `hilbert map<int, int>` (`hilbert_new(order)`, `hilbert_get`, `hilbert_box_first`, `hilbert_box_next`) | Sorted-lane Hilbert order IS the index; Tropf–Herzog segment advance yields 26–122× range-query speedup vs. linear scan (`bench/RESULTS_SFC.md`) | Slice-1 is `d=2`, `int→int` with append-in-order insert (`E-SFC-ORDER`). Proposed `hilbert_code(order, i, j)` intrinsic + **rebuild-epoch policy** for periodic spectral re-sorting of $C_1, C_2$. |
| **Per-Token Scratchpad & Staging** | `region { ... }` elastic lane arena (~1 ns inline / 4 ns call-pair `O(1)` reset) | Holds $\mathbf{s}_1, \mathbf{s}_2 \in \mathbb{R}^m$, top-$k^2$ candidate buffer, and gathered slot pointers; `E-ESCAPE` proves no slot pointer outlives the token step | Already **Stable**; zero GC pause, zero heap fragmentation during token streaming. |
| **Distributed Load Counters & Hit Telemetry** | `lcell` (Tier-L join-semilattice: `0=max`, `1=gset`, `2=lww`) + `wave { ... }` deterministic J2 batched fold | Confluent, lock-free tracking of per-subkey peak temperature (`max`), visited dead-slot set (`gset`), and latest routing bias (`lww`); **bit-identical reduction** regardless of thread arrival order (`E0812` wave purity check) | Exact counter *decrement* is forbidden by `E-LRET` (Grothendieck theorem on idempotent joins); periodic load-balance decay uses **epoch-resetting** new `lcell` snapshots instead of in-place retraction. |

### Minimal SNlang Architectural Sketch

```sn
// P07 per-layer routing & confluent telemetry skeleton (conceptual SNlang)
ptr subkey_peak = lcell_new(0)     // carrier 0 = max (hot-slot temperature)
ptr visited_ids = lcell_new(1)     // carrier 1 = gset (coverage / dead-slot audit)

fn route_and_gather_layer(ptr bank_bytes, int order, int i0, int j0, int i1, int j1) {
    region {
        // Scratchpad arena: O(1) watermark rewind on scope exit (~1 ns)
        // Candidate box [i0..i1] x [j0..j1] over Hilbert-ordered passive bank
        wave {
            // Deterministic, order-independent telemetry fold (J2 at J(W))
            int slot_code = morton_index(i0, j0)  // or proposed hilbert_code(order, i0, j0)
            contrib(visited_ids, slot_code, 1)
            contrib(subkey_peak, 1, 0)
        }
        // Gather contiguous curve segment bytes from bank_bytes[slot_code * B_slot ...]
        // Accumulate sum_a w_a * silu(dot(u_a, x)) * v_a in registers
    }
}
```

---

## 5. Honest Weak Spots for Wave-2 Critics

To avoid blind spots, we explicitly enumerate the **5 hardest attack vectors** against P07:

1. **Random-Access DRAM / AllToAll Latency (The #1 Bottleneck):**
   - A `P07-UltraTiny` forward pass issues $58 \times 64 = 3{,}712$ slot lookups per token. Even with Hilbert clustering reducing distinct 4 KB pages by 2×–4×, across a multi-node cluster `AllToAll` scatter-gather of $3.8\text{M–}15.2\text{M}$ bytes per layer is latency-dominated. Unlike coarse MoE (1–2 experts/token), you cannot easily hide 3,712 tiny irregular fetches behind a single large GEMM.
   - *Open question for Wave-2:* Can **per-layer cross-token micro-batching** or **speculative 1-layer-ahead prefetch** amortize DRAM row-buffer & NVMe queue depth?

2. **Terrible Arithmetic Intensity During Training (1–4 FLOP/byte):**
   - Dense Transformers hit >150–300 FLOP/byte on H100 Tensor Cores. P07's passive bank hits **1.0 FLOP/byte (BF16)** to **4.0 FLOP/byte (INT4)** — leaving **98%+ of Tensor Core FLOPs idle** during backward/optimizer updates.
   - Furthermore, AdamW optimizer state (`m`, `v`) for 1T FP32 params takes **8 TB** of extra memory (12 TB total with FP32 master weights) unless trained with **sparse/stateless SGD, Adafactor, or low-rank/EMA slot updates**.

3. **Dead Slots & Multiplicative Axis Collapse:**
   - Balancing the two marginal axes $C_1, C_2$ does **not** guarantee full 2D grid coverage. If $\mathbf{q}_1$ and $\mathbf{q}_2$ correlate, diagonal bands saturate while 70%–90% of the $16.77\text{M}$ slots remain permanently dead (zero gradient, wasted terabytes of RAM/SSD).

4. **Expressivity Ceiling of Ultra-Tiny Backbone (`P07-UltraTiny`, $d=512$):**
   - Passive rank-1 slot retrieval excels at **factual key-value recall** (memorization, long-tail entities, syntax templates), but **multi-step algorithmic reasoning** lives in the residual stream width $d$ and dense composition depth. At $d=512$, the communication bottleneck between layers may throttle compositional reasoning far below what 1T total parameters would suggest (hence our `P07-Base` $d=2048$ comparison point).

5. **Hilbert-Index Drift During Training:**
   - Hilbert locality only works if adjacent sub-key indices $(i, i\pm 1)$ remain semantically similar. During gradient descent, sub-keys drift in $\mathbb{R}^{d_{\text{sub}}}$, destroying Hilbert clustering unless we pay the **expensive periodic global rebuild / re-sort cost** of moving 1 TB of passive bank vectors along a new curve permutation (which directly collides with SNlang's slice-1 `E-SFC-ORDER` append-only rule).

---

## 6. Falsifiable Wave-2 Hypotheses & Next-Step Experiments

1. **Locality Audit:** Measure unique 4 KB pages touched per token at $k=16$ for random vs. row-major vs. `morton_index` vs. Hilbert ordering after spectral sorting of $C_1, C_2$. Success threshold: **$\ge 2.5\times$ fewer unique DRAM/NVMe pages** than row-major.
2. **Dead-Slot Stress Test:** Track $M_{\text{eff}} / M$ over 10B tokens on a scaled-down 1B (`m=256`) prototype comparing naive aux-loss vs. factorized marginal loss + `lcell` dynamic bias.
3. **Capacity vs. Width Curve:** Compare `P07-UltraTiny` ($d=512, M=2^{24}$) vs. `P07-Base` ($d=2048, M=2^{22}$) at **iso-FLOPs/token** on factual recall (MMLU/TriviaQA-style) vs. synthetic multi-hop reasoning.
