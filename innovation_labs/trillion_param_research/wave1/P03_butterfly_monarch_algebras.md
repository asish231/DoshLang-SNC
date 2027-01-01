# P03: Sub-Quadratic Monarch–Butterfly & Kronecker-Sparse Algebras (MB-KSA)

**Wave-1 Research Proposal — 1-Trillion-Parameter Post-Matrix AI Marathon**
**Repository:** `DoshLang-SNC` (`snc 0.3.1`)
**Target:** Replace dense $N \times N$ linear operators with structured $O(N\log N)$ and $O(N\sqrt{N})$ factorizations enabling hidden width $N = 65{,}536+$ without $O(N^2)$ parameter or FLOP blowup.

---

## 1. Exact Mathematical Factorization

### 1.1 Algebraic Hierarchy: Unifying Butterfly, Kaleidoscope, and Monarch

Let $N = 2^m$ (target $N = 65{,}536 = 2^{16}$, ultra-wide $N = 262{,}144 = 2^{18}$). All three families sit on a single **radix-$b$ butterfly spectrum** parametrized by block size $b$ and stage count $S = \log_b N$:

$$\mathcal{B}_{N,b} = \left\{ W = \prod_{s=1}^{S} P_s^\top D^{(s)} P_s \;\middle|\; D^{(s)} = \operatorname{blockdiag}\!\big(B^{(s)}_1, \dots, B^{(s)}_{N/b}\big),\; B^{(s)}_i \in \mathbb{R}^{b \times b} \right\}$$

| Family | Radix $b$ | Stages $S = \log_b N$ | Parameters / Map | Forward FLOPs / Token | Params at $N=65{,}536$ | Sparsity vs. Dense $N^2$ |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **Radix-2 Butterfly** ($\mathcal{B}_{N,2}$) | $2$ | $16$ | $b N \log_b N = 2 N \log_2 N$ | $4 N \log_2 N$ | $2.097\text{ M}$ | **$2{,}048\times$** |
| **Radix-4 Butterfly** ($\mathcal{B}_{N,4}$) | $4$ | $8$ | $4 N \log_4 N$ | $8 N \log_4 N$ | $2.097\text{ M}$ | **$2{,}048\times$** |
| **Radix-16 Butterfly** ($\mathcal{B}_{N,16}$) | $16$ | $4$ | $16 N \log_{16} N$ | $32 N \log_{16} N$ | $4.194\text{ M}$ | **$1{,}024\times$** |
| **Balanced Monarch** ($\mathcal{M}_{N,256}$) | $\sqrt{N}=256$ | $2$ | $2 N \sqrt{N}$ | $4 N \sqrt{N}$ | $33.554\text{ M}$ | **$128\times$** |
| **Asymmetric Monarch** ($\mathcal{M}_{N,(512,128)}$) | $(512,128)$ | $2$ | $N(p+q)$ | $2N(p+q)$ | $41.943\text{ M}$ | **$102.4\times$** |
| **Dense Baseline** ($\mathbb{R}^{N \times N}$) | $N$ | $1$ | $N^2$ | $2N^2$ | $4{,}294.967\text{ M}$ | $1\times$ |

**Exact Unification:** Setting $b = \sqrt{N}$ reduces the radix-$b$ butterfly to $S = 2$ stages—which is *identically* a **Monarch matrix** (Dao et al., ICML 2022). Composing two butterflies yields the **Kaleidoscope class** $\mathcal{K}_N = \mathcal{B}_N \mathcal{B}_N^\top$ (Dao et al., ICML 2020).

---

### 1.2 Primary Operator: $r$-Rank Generalized Monarch ($\mathcal{M}_{N,p,q}^{(r)}$)

Factor $N = p \cdot q$ (balanced: $p = q = \sqrt{N} = 256$; hardware-tilted: $p = 512, q = 128$). Define the **reshape-transpose permutation** $P_{p,q} \in \{0,1\}^{N \times N}$ by:

$$\pi_{p,q}(i \cdot q + j) = j \cdot p + i, \qquad i \in \{0,\dots,p-1\},\; j \in \{0,\dots,q-1\}$$

Note that $P_{p,q}^\top = P_{q,p} = P_{p,q}^{-1}$, and when $p=q$, $P$ is a symmetric involution ($P = P^\top = P^{-1}$).

An **$r$-rank Monarch operator** is:

$$M(x) = \sum_{m=1}^{r} P_{q,p}\, L^{(m)}\, P_{p,q}\, R^{(m)}\, x$$

where for each branch $m \in \{1,\dots,r\}$:
- $R^{(m)} = \operatorname{blockdiag}\!\big(R^{(m)}_0, \dots, R^{(m)}_{q-1}\big)$ with $R^{(m)}_j \in \mathbb{R}^{p \times p}$ (parameter count: $q p^2 = N p$),
- $L^{(m)} = \operatorname{blockdiag}\!\big(L^{(m)}_0, \dots, L^{(m)}_{p-1}\big)$ with $L^{(m)}_i \in \mathbb{R}^{q \times q}$ (parameter count: $p q^2 = N q$).

**Total parameters per $N\times N$ map:** $r \cdot N(p + q)$. For $p = q = \sqrt{N}$: $2 r N \sqrt{N}$.

#### Forward Pass (Single Branch, Batched $X \in \mathbb{R}^{B \times N}$)
View $X$ as a 3-tensor $\mathcal{X} \in \mathbb{R}^{B \times q \times p}$:
1. **Right block-GEMM** (batched over $q$ independent $p\times p$ blocks):
   $$\mathcal{U}_{b,j,k} = \sum_{a=0}^{p-1} R_{j,k,a}\, \mathcal{X}_{b,j,a} \qquad \big(2 B q p^2 = 2 B N p \text{ FLOPs}\big)$$
2. **Permutation $P_{p,q}$** (index transpose of axes $(q, p) \to (p, q)$):
   $$\mathcal{V}_{b,k,j} = \mathcal{U}_{b,j,k} \qquad \big(\mathcal{V} \in \mathbb{R}^{B \times p \times q}\big)$$
3. **Left block-GEMM** (batched over $p$ independent $q\times q$ blocks):
   $$\mathcal{W}_{b,k,i} = \sum_{j=0}^{q-1} L_{k,i,j}\, \mathcal{V}_{b,k,j} \qquad \big(2 B p q^2 = 2 B N q \text{ FLOPs}\big)$$
4. **Inverse Permutation $P_{q,p}$** (axes $(p, q) \to (q, p)$):
   $$\mathcal{Y}_{b,i,k} = \mathcal{W}_{b,k,i} \qquad \big(\text{flatten to } Y \in \mathbb{R}^{B \times N}\big)$$

#### Exact Adjoint Backward Pass
Given upstream gradient $G_Y = \partial \mathcal{L} / \partial Y \in \mathbb{R}^{B \times N}$ (reshaped to $\mathcal{G}_Y \in \mathbb{R}^{B \times q \times p}$), because $P_{q,p}^\top = P_{p,q}$ and $P_{p,q}^\top = P_{q,p}$ are orthogonal permutations:

1. **Apply $P_{p,q}$ to upstream gradient:**
   $$\mathcal{G}_W = P_{p,q}(\mathcal{G}_Y) \implies (\mathcal{G}_W)_{b,k,i} = (\mathcal{G}_Y)_{b,i,k}$$
2. **Parameter gradient $\nabla L$ and input gradient to $\mathcal{V}$:**
   $$(\nabla L)_{k,i,j} = \sum_{b=0}^{B-1} (\mathcal{G}_W)_{b,k,i}\, \mathcal{V}_{b,k,j}, \qquad (\mathcal{G}_V)_{b,k,j} = \sum_{i=0}^{q-1} L_{k,i,j}\, (\mathcal{G}_W)_{b,k,i}$$
3. **Apply $P_{q,p}$ to $\mathcal{G}_V$:**
   $$\mathcal{G}_U = P_{q,p}(\mathcal{G}_V) \implies (\mathcal{G}_U)_{b,j,k} = (\mathcal{G}_V)_{b,k,j}$$
4. **Parameter gradient $\nabla R$ and input gradient $\nabla X$:**
   $$(\nabla R)_{j,k,a} = \sum_{b=0}^{B-1} (\mathcal{G}_U)_{b,j,k}\, \mathcal{X}_{b,j,a}, \qquad (\mathcal{G}_X)_{b,j,a} = \sum_{k=0}^{p-1} R_{j,k,a}\, (\mathcal{G}_U)_{b,j,k}$$

**Exactness Theorem (Adjoint Preservation):** The backward pass has *zero* approximation error, requires **identical** permutation topology to the forward pass ($P_{p,q}$ and $P_{q,p}$), and performs exactly $4 B N(p+q)$ FLOPs ($2\times$ forward: $2 B N(p+q)$ for $\nabla L, \nabla R$ and $2 B N(p+q)$ for $\nabla X$). For an $r$-rank sum, $\nabla X = \sum_{m=1}^r \nabla X^{(m)}$ accumulates cleanly across branches.

---

### 1.3 Expressivity Theorem vs. Dense Matrices

**Theorem 1 (Exact Kronecker Subsumption).** Every Kronecker product $W = A \otimes B$ with $A \in \mathbb{R}^{p\times p}$ and $B \in \mathbb{R}^{q\times q}$ is *exactly* representable by a single rank-1 Monarch matrix ($r=1$) via the mixed-product property:
$$A \otimes B = (A \otimes I_q)(I_p \otimes B) = P_{q,p}\, (I_q \otimes A)\, P_{p,q}\, (I_p \otimes B)$$
with $R = I_p \otimes B$ (weight-tied across $p$ blocks) and $L = I_q \otimes A$ (weight-tied across $q$ blocks).

**Theorem 2 (Kronecker-Rank Equivalence & Universal Approximation).** Any dense matrix $W \in \mathbb{R}^{pq \times pq}$ admits an exact **nearest-Kronecker / Van Loan–Pitsianis SVD** in the rearranged matrix $\widetilde{W} \in \mathbb{R}^{p^2 \times q^2}$:
$$W = \sum_{m=1}^{\rho} A^{(m)} \otimes B^{(m)}, \qquad \rho \le \min(p^2, q^2)$$
Because each Kronecker term lies strictly inside $\mathcal{M}_{N,p,q}^{(1)}$ (Theorem 1), the $r$-rank Monarch class $\mathcal{M}_{N,p,q}^{(r)}$ **strictly contains** all matrices of Kronecker-rank $\le r$.
- **Corollary 2a (Classical Structured Transforms):** DFT/FFT (Cooley–Tukey), DCT, Walsh–Hadamard, and circular/Toeplitz convolutions lie *exactly* in $\mathcal{M}_{N,\sqrt{N}}^{(1)}$ (or $\mathcal{M}_{N,\sqrt{N}}^{(2)}$ for real-valued FFT).
- **Corollary 2b (Dense Recovery Crossover):** An $r$-rank Monarch matrix has $2 r N \sqrt{N}$ parameters. It matches dense parameter count $N^2$ at $r_{\text{cross}} = \sqrt{N}/2 = 128$ (for $N=65{,}536$). At our 1T-parameter operating point $r = 16$, we retain **8× sparsity** while spanning a strictly richer manifold than Kronecker-rank-16 (since $L^{(m)}_i$ and $R^{(m)}_j$ are untied across blocks, giving $p+q$ times more degrees of freedom per rank term than a pure Kronecker product!).
- **Corollary 2c (Circuit Expressivity of Butterfly):** By Dao et al. (ICML 2020), the product of $O(\log N)$ butterfly layers $\mathcal{B}_N \mathcal{B}_N^\top$ represents *every* linear map computable by a depth-$d$, size-$s$ arithmetic circuit with at most $O(s \log^2 s)$ parameters.

**Theorem 3 (Optimal Projection / Distillation).** Given any pre-trained dense matrix $W \in \mathbb{R}^{N\times N}$, the Frobenius-optimal rank-1 Monarch approximation $\arg\min_{M \in \mathcal{M}_{N,p,q}^{(1)}} \|W - M\|_F^2$ is solved *in closed form* (no iterative SGD required) by taking the top-1 singular vector pair of each $q\times p$ block in the permuted view $\widetilde{W}$.

---

## 2. Exact 1-Trillion-Parameter Physics

All calculations below assume a standard Transformer-equivalent block accounting of **$12$ square linear-map equivalents per layer** ($W_Q, W_K, W_V, W_O = 4$; SwiGLU MLP $W_{\text{up}}, W_{\text{gate}}, W_{\text{down}}$ at $4\times$ width $\approx 8$), **BF16 precision** ($2\text{ B/param}$, $2\text{ B/activation}$), and **NVIDIA H100 SXM5** reference hardware ($989\text{ TFLOP/s}$ BF16 peak, $3.35\text{ TB/s}$ HBM3 bandwidth, **ridge point $= 295.2\text{ FLOP/byte}$**).

### 2.1 Architecture Sizing Table (At $\approx 10^{12}$ Parameters)

| Architecture | Width $N$ | Block $(p, q)$ | Rank $r$ | Layers $L$ | Params / Map | Map Sparsity | Total Params | Fwd FLOPs / Tok | Train FLOPs / Tok ($6P$) |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **Dense 1T Baseline** | $25{,}600$ | dense | — | $127$ | $655.4\text{ M}$ | $1\times$ | $998.8\text{ B}$ | $1.998\text{ T}$ | $5.993\text{ T}$ |
| **Dense Matched-Width** | $65{,}536$ | dense | — | $19$ | $4.295\text{ G}$ | $1\times$ | $979.3\text{ B}$ | $1.959\text{ T}$ | $5.876\text{ T}$ |
| **P03-A: Balanced Monarch ($r=16$)** *(Primary)* | $65{,}536$ | $(256, 256)$ | $16$ | $155$ | $536.9\text{ M}$ | **$8.0\times$** | $998.6\text{ B}$ | $1.997\text{ T}$ | $5.991\text{ T}$ |
| **P03-B: Balanced Monarch ($r=8$)** | $65{,}536$ | $(256, 256)$ | $8$ | $310$ | $268.4\text{ M}$ | **$16.0\times$** | $998.6\text{ B}$ | $1.997\text{ T}$ | $5.991\text{ T}$ |
| **P03-C: Deep Pure Monarch ($r=1$)** | $65{,}536$ | $(256, 256)$ | $1$ | $2{,}483$ | $33.55\text{ M}$ | **$128.0\times$** | $999.8\text{ B}$ | $2.000\text{ T}$ | $5.999\text{ T}$ |
| **P03-D: Ultra-Wide Pure Monarch ($r=1$)** | $262{,}144$ | $(512, 512)$ | $1$ | $310$ | $268.4\text{ M}$ | **$256.0\times$** | $998.6\text{ B}$ | $1.997\text{ T}$ | $5.991\text{ T}$ |

**Key Architectural Insight:** For a fixed $1\text{T}$ parameter budget, *every* dense-block factorization consumes the **same $2\text{ TFLOPs/token}$** forward ($6\text{ TFLOPs/token}$ training) because every parameter executes exactly $2$ FLOPs (1 multiply-add) per token. The monumental win is **width scaling**: P03-A delivers **$2.56\times$ wider hidden dimension** ($N=65{,}536$ vs. $25{,}600$) at **usable depth $L=155$** (vs. $L=19$ for dense matched-width, which is too shallow for compositional reasoning). Equivalently, at fixed width $N=65{,}536$ and fixed depth $L=155$, dense would require **$8.0\text{T}$ parameters and $16\text{ TFLOPs/token}$**—an **$8\times$ compute and memory reduction**.

### 2.2 Memory Footprint & Arithmetic Intensity (The Roofline Truth)

**1T Parameter Memory Footprint:**
- **Inference (BF16, 2 B/param):** $2.00\text{ TB}$ ($\ge 25 \times 80\text{ GB}$ H100s).
- **Inference (FP8, 1 B/param):** $1.00\text{ TB}$ ($\ge 13 \times 80\text{ GB}$ H100s).
- **Training (AdamW mixed-precision, 16 B/param):** $16.00\text{ TB}$ ($\ge 200 \times 80\text{ GB}$ H100s; $62.5\text{ GB/GPU}$ under ZeRO-3/FSDP across $256$ H100s).

**Arithmetic Intensity (AI) Analysis — Single Monarch Factor ($N=65{,}536$, BF16):**

For batch size $B$ tokens, weights $W = 2 N(p+q)$ bytes are read once, while activations move $6BN$ elements unfused (read $X$, write/read $U$, write/read $V$, write $Y$) or $4BN$ elements fused ($P$ fused into block-GEMM epilogue):

$$\text{AI}(B) = \frac{2 B \cdot N(p+q)}{2 N(p+q) + c_{\text{act}} \cdot B N \cdot b_{\text{act}}} \xrightarrow{B \to \infty} \frac{p+q}{c_{\text{act}} \cdot b_{\text{act}}}$$

| Batch $B$ (Tokens) | Dense $N=65{,}536$ AI (F/B) | Monarch $(256,256)$ Unfused AI | Monarch $(256,256)$ Fused AI | H100 Roofline Regime (Ridge $=295.2$) |
| :---: | :---: | :---: | :---: | :--- |
| $1$ | $1.0$ | $1.0$ | $1.0$ | Memory-bound (weight stream) |
| $16$ | $16.0$ | $13.5$ | $14.2$ | Memory-bound |
| $64$ | $63.9$ | $36.6$ | $42.7$ | Memory-bound |
| $256$ | $254.0$ | $64.0$ | $85.3$ | Memory-bound |
| $1{,}024$ | $993.0$ | $78.8$ | $113.8$ | **Monarch hits HBM ceiling** |
| $4{,}096$ | $3{,}640.9$ | $83.6$ | $124.1$ | **Monarch capped at $42\%$ peak** |

**Asymptotic Roofline Ceiling by Block Geometry ($N = 65{,}536$):**

| Block $(p, q)$ | Params/Map | Sparsity | AI BF16 Fused ($4N$) | AI BF16 SRAM-Mid ($2N$) | AI FP8 Fused ($4N$) | Mid-Tensor / Token (BF16) |
| :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| $(256, 256)$ | $33.55\text{ M}$ | $128.0\times$ | $128.0\text{ F/B}$ | $256.0\text{ F/B}$ | $256.0\text{ F/B}$ | $128\text{ KB}$ |
| $(512, 128)$ | $41.94\text{ M}$ | $102.4\times$ | $160.0\text{ F/B}$ | **$320.0\text{ F/B}$** | **$320.0\text{ F/B}$** | $128\text{ KB}$ |
| $(1024, 64)$ | $71.30\text{ M}$ | $60.2\times$ | $272.0\text{ F/B}$ | **$544.0\text{ F/B}$** | **$544.0\text{ F/B}$** | $128\text{ KB}$ |

**Critical Physics Finding:** A naive BF16 balanced Monarch $(256,256)$ layer is **permanently memory-bound on H100** even as $B \to \infty$ ($\text{AI}_\infty = 128 < 295.2$). Crossing the H100 ridge point requires *at least one of*:
1. **SRAM / L2-resident intermediate $U,V$** (only $128\text{ KB/token}$ in BF16—fits trivially inside L2/SRAM!) raising AI to $256\text{ F/B}$ (balanced) or $320\text{ F/B}$ (asymmetric $(512,128)$).
2. **FP8 activations** ($1\text{ B/act}$), doubling $\text{AI}_\infty$ directly to $256\text{ F/B}$ (balanced) or $320\text{ F/B}$ (asymmetric).
3. **Radix-2/4/16 butterflies are far worse on HBM:** at $B=1$, radix-2 butterfly has $0.50\text{ F/B}$ and moves $4.19\text{ MB}$ of activations per token per map ($8\times$ more permutation traffic than Monarch's $0.52\text{ MB}$ unfused).

### 2.3 Permutation / Transpose Overhead & Cluster Parallelism

For Tensor Parallelism degree $K$ (sharding $q$ blocks of $R$ and $p$ blocks of $L$ across $K$ GPUs, assuming $K \mid \gcd(p,q)$):
- **Dense Megatron-TP:** Requires a ring `AllReduce` per linear layer moving $2 \frac{K-1}{K} B N$ elements/GPU.
- **Monarch-TP:** The middle permutation $P_{p,q}$ becomes a structured `AllToAll` moving only $\frac{K-1}{K} \frac{BN}{K}$ elements/GPU — **$2K\times$ less communication volume per permutation**!

| TP Degree $K$ | Dense `AllReduce` / GPU ($B=1$, BF16) | Monarch `AllToAll` / GPU ($B=1$, BF16) | Volume Reduction |
| :---: | :---: | :---: | :---: |
| $8$ | $229.4\text{ KB}$ | $14.34\text{ KB}$ | **$16.0\times$** |
| $16$ | $245.8\text{ KB}$ | $7.68\text{ KB}$ | **$32.0\times$** |
| $64$ | $258.0\text{ KB}$ | $2.02\text{ KB}$ | **$128.0\times$** |

**Cluster Strategy for 1T Training (256–1024 H100s):**
- **Within-node (NVLink, $K=8$):** Monarch-TP over the $q=256$ blocks ($32$ blocks/GPU of size $256\times 256$). NVLink $900\text{ GB/s}$ absorbs the $14.34\text{ KB/token}$ `AllToAll` in $<0.02\text{ }\mu\text{s}$ payload time (latency-dominated at small $B$; overlapped across $r=16$ branches via async streams at large $B$).
- **Across-node (InfiniBand):** Pipeline Parallelism (PP) across the $L=155$ layers + FSDP/ZeRO-3 sharding the $16\text{ TB}$ AdamW state cleanly ($62.5\text{ GB/GPU}$ at $256$ GPUs).

---

## 3. Mapping to SNlang (`region`, `morton`/`hilbert`, `wave`, AVX-512)

`DoshLang-SNC` (`snc 0.3.1`) provides native compiler primitives that match Monarch–Butterfly execution almost 1-to-1:

### 3.1 Zero-GC Elastic Lane Scratchpads (`region { lane_alloc(0, N) }`)
Each token's intermediate tensors $\mathcal{U}, \mathcal{V} \in \mathbb{R}^{q \times p}$ occupy exactly **$128\text{ KB}$** (BF16) or **$256\text{ KB}$** (FP32)—well within SNlang's per-thread demand-committed elastic lane arena (up to $256\text{ MB}$/lane, $\approx 3\text{ ns}$ bump allocation, $O(1)$ watermark rewind on exit, zero `g_gc_mu` lock contention).
- Compile-time **`E-ESCAPE`** and **`E-GC-IN-LANE`** prevent dangling pointers or GC contamination across Monarch stages.
- For batched forward/backward ($B \le 512$), the entire intermediate workspace stays **pinned in a single `region`**, eliminating heap fragmentation and OS page faults across all $L=155$ layers.

### 3.2 Cache-Oblivious Tile Layout (`morton list<T, dims=[256, 256]>`)
Monarch's block dimensions $p = q = 256 = 2^8$ satisfy SNlang's compile-time **`E-SFC`** square power-of-two invariant natively:
- Storing each $R^{(m)}_j$ and $L^{(m)}_i$ block in **`morton list<float, dims=[256, 256]>`** preserves 2D spatial locality across L1/L2/L3 caches and TLB entries for both forward ($R x$) and adjoint transpose ($R^\top g$) traversals without maintaining dual row/column copies.
- On x86_64 with BMI2, SNlang lowers `morton_index(x, y)` / `morton_x` / `morton_y` to single-cycle hardware **`PDEP` / `PEXT`** instructions.
- **Note on `W-SFC-T5B`:** Microkernels iterate strictly along the $Z$-order curve (`morton_scan_get`) rather than naive row-major nested loops to avoid cache thrashing warnings.
- **Hilbert Curves for Block-Sparse Outer Routing:** When combining Monarch with dynamic block-sparsity (dropping low-salience $(i, j)$ block interactions across $r$ branches), `hilbert map<int, int>` with `hilbert_box_first` / `hilbert_box_next` indexes active tile rectangles in strictly ascending continuous curve order (`E-SFC-ORDER`).

### 3.3 Deterministic Parallelism (`wave (tid in 0..q)`)
Each Monarch stage executes $q = 256$ completely disjoint $p \times p$ block matrix-vector/matrix-matrix products—zero inter-block data dependency:
- `wave (tid in 0..q)` partitions the $q$ blocks lock-free across CPU cores, writing disjoint output slices inside the pre-allocated lane buffer.
- Cross-branch gradient norm tracking or max-activation telemetry (for FP8 scaling factors) folds deterministically via SNlang **`lcell_new(0)`** (high-water-mark max-register semilattice $\sqcup = \max$), guaranteeing bit-identical scaling regardless of thread arrival order.

### 3.4 AVX-512 Small-Block Microkernel Architecture
A $256 \times 256$ FP32 block decomposes recursively in Morton order into **$16 \times 16$ micro-tiles** ($1\text{ KB}$ each):
- **Register allocation (32 ZMM registers × 512 bits = 16 FP32 lanes):**
  - `zmm0..zmm15`: hold a full $16 \times 16$ output accumulator tile ($16 \times 16 \times 4\text{ B} = 1\text{ KB}$) across the entire $K = 256$ reduction loop.
  - `zmm16..zmm23`: stream $16 \times 4$ panels of operand $R_j$ (loaded stride-1 from Morton leaf blocks).
  - `zmm24..zmm31`: broadcast/stream panels of input slice $\mathcal{X}_{:,j,:}$ (from lane scratchpad).
- **Fused Transpose Epilogue:** During the store of the $16 \times 16$ accumulator tile from `zmm0..zmm15` into $\mathcal{V}$ inside the `region` scratchpad, register-level AVX-512 lane permutations (`vunpcklps`/`vunpckhps` + `vshufps` + `vperm2f128`) perform the **in-register $16\times 16$ micro-transpose** before writing to memory—**eliminating the standalone $P_{p,q}$ memory pass entirely**!
- **Peak Microkernel Throughput:** $16 \times 16 \times 2 = 512\text{ FLOPs}$ per $16$-step outer-product tile $\implies 32\text{ FLOP/cycle}$ theoretical FMA peak per dual-FMA AVX-512 core.

### 3.5 Sketch of Idiomatic SNlang Kernel Structure

```snlang
// Conceptual SNlang layout for one balanced Monarch layer (p = q = 256)
// Verified against snc 0.3.1 rules: no semicolons, braces required, @pure inside wave
@pure
fn monarch_block_idx(int j, int k, int q) -> int {
    return morton_index(j, k) // Single-cycle BMI2 PDEP on x86_64
}

fn monarch_fwd_layer(
    ptr x_buf,        // Input [B, N]
    ptr y_buf,        // Output [B, N]
    ptr r_blocks,     // q=256 Morton-ordered [256, 256] blocks
    ptr l_blocks,     // p=256 Morton-ordered [256, 256] blocks
    int p, int q
) -> int {
    int n_bytes = p * q * 4 // 256 KB per token (FP32)
    region {
        ptr mid_uv = lane_alloc(0, n_bytes) // 3 ns bump alloc, O(1) rewind on exit
        // Stage 1: R block-GEMM + fused in-register transpose into mid_uv
        wave (tid in 0..q) {
            // Each tid computes R[tid] @ X[:, tid, :] and scatters to mid_uv
            int offset = tid * p * 4
            int _ = offset
        }
        // Stage 2: L block-GEMM + inverse transpose into y_buf
        wave (tid in 0..p) {
            int offset = tid * q * 4
            int _ = offset
        }
    } // Automatic O(1) watermark reset; E-ESCAPE guarantees no pointer leak
    return 0
}
```

*(Note: Full AVX-512 intrinsic lowering requires LLVM vector backend support or C FFI microkernel stubs; SNlang handles the outer `region` lifetime, `morton` layout, and lock-free `wave` orchestration.)*

---

## 4. Honest Weak Spots for Wave-2 Critics

1. **HBM Bandwidth Wall & Roofline Mismatch:**
   As proven in §2.2, balanced Monarch $(256,256)$ in BF16 hits an **asymptotic arithmetic intensity ceiling of $128\text{ FLOP/byte}$** (fused) or **$85.3\text{ FLOP/byte}$** (unfused)—less than **half** of the H100 SXM5 ridge point ($295.2\text{ FLOP/byte}$). If intermediate tensors spill to HBM (e.g., naive PyTorch/CUDA without custom fused SRAM/FP8 kernels), real MFU will stall at **$25\%\text{–}43\%$** compared to $55\%\text{–}65\%$ for dense GEMM.

2. **Expressivity Loss on Unstructured / High-Entropy Maps:**
   Monarch excels on smooth, spectral, convolutional, and low-Kronecker-rank linear operators, but its parameter count at $r=1$ is $128\times$ smaller than dense. On **random unstructured lookup tables, factual memorization (MLP key-value stores), and high-entropy token embeddings**, pure Monarch suffers measurable perplexity degradation unless $r$ is raised (e.g., $r=16$, eroding sparsity to $8\times$) or paired with sparse/dense residual bypasses.

3. **Permutation & `AllToAll` Latency Sensitivity at Small Batch / Decode:**
   During autoregressive decode ($B = 1$), each token executes $2 r$ permutations per linear map across $12 \times 155 = 1{,}860$ maps ($3{,}720 r$ total permutations!). Even with $2K\times$ lower `AllToAll` byte volume than dense `AllReduce`, **network latency and kernel launch overhead** dominate at $B=1$. Without aggressive graph capture (CUDA Graphs / SNlang static fused dispatch), butterfly/monarch decode can be *slower* than dense at equal active parameter count.

4. **Non-Uniform Gradient Dynamics & Initialization:**
   Products of structured factors ($L \cdot P \cdot R$) introduce bilinear saddle points and variance coupling between $L$ and $R$. Standard Kaiming/Xavier initialization applied independently to $L$ and $R$ can destabilize depth $L=155+$ unless scaled by $(pq)^{-1/4}$ per factor or paired with Pre-RMSNorm and spectral/orthogonal block initialization.

5. **Radix-2/4 Butterfly Kernel Viability:**
   While radix-2 Butterfly has the best asymptotic sparsity ($2{,}048\times$), its $16$ sequential tiny $2\times 2$ stages yield $\text{AI}(B=1) = 0.50\text{ F/B}$ and $8\times$ higher activation traffic than Monarch—making it **non-viable on tensor-core GPUs** without custom SRAM-only fusion or dedicated wafer-scale/systolic hardware.

6. **SNlang Compiler Lowering Gap:**
   `snc 0.3.1` natively supports `region`, `morton`/`hilbert`, `wave`, and `lcell`, but does **not** currently expose explicit AVX-512 intrinsics (`_mm512_fmadd_ps`, `vperm2f128`) or native BF16/FP8 tensor types in user-facing SNlang syntax; the $16\times 16$ microkernel must either lower via LLVM auto-vectorization or link an external SIMD/CUDA kernel library.

---

## 5. Summary of Key Decisions & Wave-2 Verification Targets

- **Recommended 1T Config:** **P03-A** — $N = 65{,}536$, $(p,q) = (256, 256)$, rank $r = 16$, $L = 155$ layers ($998.6\text{ B}$ params, $1.997\text{ T}$ fwd FLOPs/tok, $8\times$ sparser per map than dense $65{,}536^2$).
- **Primary Bottleneck to Attack in Wave-2:** Closing the AI gap from $128\text{ F/B} \to 320+\text{ F/B}$ via asymmetric $(512, 128)$ tiling + FP8 activations + L2/SRAM-pinned `region` intermediates.
- **Key Open Experiment:** Perplexity-vs-FLOPs Pareto curve comparing P03-A ($r=16, N=65{,}536$) against P03-B ($r=8, L=310$) and Dense Baseline ($d=25{,}600, L=127$) on a factual-recall + long-context benchmark mix.
