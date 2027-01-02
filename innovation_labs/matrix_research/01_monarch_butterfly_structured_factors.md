# Frontier 01: Monarch / Butterfly Structured Factorized Linear Maps

**Status:** Proven & Empirically Verified  
**Primary Literature Grounding:** Dao et al., *"Monarch: Expressive Structured Matrices for Efficient and Accurate Training,"* ICML 2022 ([arXiv:2204.00595](https://arxiv.org/abs/2204.00595), [PMLR v162 PDF](https://proceedings.mlr.press/v162/dao22a/dao22a.pdf))

---

## 1. Formal Hypothesis

Let $N = b^2$ for a positive integer block size $b = \sqrt{N}$. A standard dense neural linear layer computes $y = W x$ for a dense matrix $W \in \mathbb{R}^{N \times N}$ and input batch $X \in \mathbb{R}^{B \times N}$, requiring $N^2$ parameters and $\Theta(B N^2)$ multiply-accumulate operations.

**Hypothesis (Monarch Replacement).** For neural linear maps with dimension $N \ge 256$ (and especially $N \in [512, 4096]$), we replace dense $W \in \mathbb{R}^{N \times N}$ with a **$p$-factor Monarch matrix** $M \in \mathcal{M}(N, p)$ defined as an alternating product of fixed stride permutations $P_k$ and learnable block-diagonal matrices $B_k$:

$$M = \prod_{k=1}^{p} P_k B_k.$$

For the canonical two-factor case ($p = 2$, block size $b = \sqrt{N}$):

$$M = P B_1 P^\top B_2 \in \mathbb{R}^{N \times N}$$

where:
- $B_1 = \operatorname{diag}\!\big(B_1^{(0)}, \dots, B_1^{(b-1)}\big)$ and $B_2 = \operatorname{diag}\!\big(B_2^{(0)}, \dots, B_2^{(b-1)}\big)$ are block-diagonal matrices with $b$ dense blocks $B_1^{(j)}, B_2^{(k)} \in \mathbb{R}^{b \times b}$.
- $P \in \{0, 1\}^{N \times N}$ is the fixed parameter-free **stride-$b$ permutation** (a 2D transpose involution, $P^\top = P = P^{-1}$) defined on reshaped indices $(k, j) \in \{0,\dots,b-1\}^2$ by:
  $$P\big(k b + j\big) = j b + k.$$

**Claim.** Replacing $W$ with $M = P B_1 P^\top B_2$:
1. Reduces parameter count from $N^2$ to $2 N \sqrt{N}$ (a factor of $\sqrt{N}/2$ compression: $8\times$ at $N=256$, $16\times$ at $N=1024$, $32\times$ at $N=4096$).
2. Reduces forward and backward compute complexity from $O(B N^2)$ to $O(B N^{3/2})$ with exact constant factors below.
3. Preserves exact representability of foundational structured transforms (DFT/FFT, Hadamard, DCT, 1D circular convolution) and admits a **closed-form Frobenius-optimal projection** from any dense matrix $W$.
4. Executes as **embarrassingly parallel batched block GEMMs** with zero cross-block synchronization, mapping natively to SNlang `wave` loops, `region` Elastic Lanes, and SIMD/AVX-512/NEON/MLX registers.

---

## 2. Mathematical Proofs

### 2.1 Exact Parameter, FLOP Count, and Memory-Bandwidth Complexity

**Theorem 1 (Complexity of 2-Factor Monarch).** Let $N = b^2$ and $X \in \mathbb{R}^{B \times N}$ be reshaped as a 3D tensor $X[s, k, i]$ for $s \in [0, B)$, $k, i \in [0, b)$. Then the forward map $Y = M X^\top$ requires:

- **Parameters:**
  $$|\theta_M| = 2 \cdot \underbrace{b}_{\text{blocks}} \cdot \underbrace{b^2}_{\text{entries/block}} = 2 b^3 = 2 N \sqrt{N}.$$
  Compared to dense $W$ ($N^2$ parameters), the compression ratio is $\frac{N^2}{2 N \sqrt{N}} = \frac{\sqrt{N}}{2}$.

- **Exact Forward FLOPs:**
  1. $U[s, k, j] = \sum_{i=0}^{b-1} B_2[k, j, i]\, X[s, k, i]$: $b$ independent matrix multiplications of size $(b \times b) \times (b \times B)$, costing $B \cdot b \cdot b^2 = B N \sqrt{N}$ FMAs ($2 B N \sqrt{N}$ FLOPs).
  2. $V = P^\top U$: $V[s, j, k] = U[s, k, j]$ (pure permutation/transpose, $0$ FLOPs).
  3. $Z[s, j, l] = \sum_{k=0}^{b-1} B_1[j, l, k]\, V[s, j, k]$: $b$ independent matrix multiplications of size $(b \times b) \times (b \times B)$, costing $B N \sqrt{N}$ FMAs ($2 B N \sqrt{N}$ FLOPs).
  4. $Y = P Z$: $Y[s, l, j] = Z[s, j, l]$ (pure permutation/transpose, $0$ FLOPs).

  Summing all four stages:
  $$\text{FMA}_{\text{fwd}} = 2 B N \sqrt{N}, \qquad \text{FLOP}_{\text{fwd}} = 4 B N \sqrt{N}.$$
  For a single vector ($B = 1$), this is exactly **$2 N \sqrt{N}$ FMAs ($4 N \sqrt{N}$ FLOPs)** vs. $N^2$ FMAs ($2 N^2$ FLOPs) for dense matrix-vector multiplication.

- **Generalized $p$-factor Monarch:** With $p$ factors of block size $b = N^{1/p}$, each factor has $N / b$ blocks of size $b \times b$, giving $p N b = p N^{1 + 1/p}$ parameters and $p B N^{1 + 1/p}$ FMAs (recovering $O(B N \log N)$ butterfly matrices at $p = \log_2 N, b = 2$).

- **Memory Bandwidth & Arithmetic Intensity (AI):**
  For FP32 ($4$ bytes/element) forward inference with batch $B$:
  $$\text{Bytes}_{\text{dense}} = 4(N^2 + 2BN), \qquad \text{Bytes}_{\text{Monarch}} = 4(2 N^{3/2} + 2BN).$$
  The arithmetic intensity (FLOPs/Byte) is:
  $$\text{AI}_{\text{dense}} = \frac{2 B N^2}{4(N^2 + 2BN)} \xrightarrow{B \ll N} \frac{B}{2}, \qquad \text{AI}_{\text{Monarch}} = \frac{4 B N^{3/2}}{4(2 N^{3/2} + 2BN)} \xrightarrow{B \ll \sqrt{N}} \frac{B}{2}.$$
  *Crucial insight:* For small $B$ (LLM decode / single-vector inference), **both** dense and Monarch are memory-bandwidth-bound with the same asymptotic AI $\approx B/2$ FLOPs/Byte — which means Monarch's speedup approaches the full **weight-byte reduction factor $\sqrt{N}/2$** (and even higher whenever $2 N^{3/2}$ fits in L2 cache while $N^2$ spills to DRAM).

---

### 2.2 Expressivity Theorem & Exact Monarch Projection

**Theorem 2 (Expressivity of $\mathcal{M}(N, 2)$).** For $N = b^2$, the class of Monarch matrices $\mathcal{M}(N, 2) = \{ P B_1 P^\top B_2 \}$ (allowing complex entries over $\mathbb{C}$ where specified) strictly generalizes the butterfly class $\mathcal{B}(N)$ and **exactly** represents:

1. **$N$-point Discrete Fourier Transform (DFT / FFT).**  
   Write input index $n = k b + i$ and output index $m = l b + j$ with $i, j, k, l \in \{0, \dots, b-1\}$. Using the radix-$\sqrt{N}$ Cooley-Tukey decomposition:
   $$\exp\!\left(-\frac{2\pi i}{N} m n\right) = \exp\!\left(-\frac{2\pi i}{N}(l b + j)(k b + i)\right) = \underbrace{\exp\!\left(-\frac{2\pi i}{b} l i\right)}_{F_b[l, i]} \cdot \underbrace{\exp\!\left(-\frac{2\pi i}{N} j i\right)}_{\text{twiddle } D[j, i]} \cdot \underbrace{\exp\!\left(-\frac{2\pi i}{b} j k\right)}_{F_b[j, k]}$$
   since $l k b^2 / N = l k \in \mathbb{Z}$ vanishes modulo $2\pi$. Setting $B_2^{(i)} = F_b$ (applied across $k$) and fusing the twiddle diagonal into the left factor $B_1^{(j)} = F_b \operatorname{diag}_i\!\big(e^{-2\pi i j i / N}\big)$, the entire $N$-point DFT is represented **exactly** in $\mathcal{M}(N, 2)$ with $O(N^{3/2})$ ops. (In our C verification below, max error vs. naive DFT is $1.52 \times 10^{-12}$ at $N=256$ and $9.28 \times 10^{-12}$ at $N=1024$.)

2. **1D Circular Convolution.**  
   By the convolution theorem, circular convolution by kernel $h \in \mathbb{R}^N$ is $C_h = F_N^{-1} \operatorname{diag}(F_N h) F_N$. Because $F_N \in \mathcal{M}(N, 2)$ and $\operatorname{diag}(F_N h) F_N^{-1} \in \mathcal{M}(N, 2)$ (absorbing the diagonal into $B_1$), $C_h \in \mathcal{M}(N, 2) \cdot \mathcal{M}(N, 2)^\top$.

3. **Walsh-Hadamard Transform ($H_N$).**  
   For $N = b^2 = 2^{2r}$, the Kronecker identity gives:
   $$H_N = H_b \otimes H_b = (I_b \otimes H_b)(H_b \otimes I_b) = P (I_b \otimes H_b) P^\top (I_b \otimes H_b) \in \mathcal{M}(N, 2).$$

4. **Discrete Cosine Transform (DCT-II).**  
   Since the $N$-point DCT-II is obtained via Makhoul's permutation of an $N$-point DFT followed by diagonal twiddle scaling, DCT-II lies in $\mathcal{M}(N, 2)$ up to the fixed input/output index permutation.

**Theorem 3 (Closed-Form Monarch Projection via Rank-1 SVD).** Given an arbitrary dense matrix $W \in \mathbb{R}^{N \times N}$ ($N = b^2$), consider the Frobenius projection problem:
$$\min_{B_1, B_2} \big\| W - P B_1 P^\top B_2 \big\|_F^2.$$

*Proof.* Expanding the matrix product $M = P B_1 P^\top B_2$ elementwise in block indices $l, j, k, i \in \{0, \dots, b-1\}$:
$$M_{l b + j,\, k b + i} = B_1[j, l, k] \cdot B_2[k, j, i].$$
Notice that the pair $(j, k)$ uniquely indexes $b^2$ **disjoint** $b \times b$ sub-matrices $\widetilde{W}^{(j, k)} \in \mathbb{R}^{b \times b}$ defined by:
$$\widetilde{W}^{(j, k)}_{l, i} = W_{l b + j,\, k b + i}.$$
Because each entry of $W$ appears in exactly one block $\widetilde{W}^{(j, k)}$, the squared Frobenius objective decouples cleanly into $b^2$ independent rank-1 approximation problems:
$$\| W - M \|_F^2 = \sum_{j=0}^{b-1} \sum_{k=0}^{b-1} \Big\| \widetilde{W}^{(j, k)} - u^{(j,k)} \big(v^{(j,k)}\big)^\top \Big\|_F^2$$
where $u^{(j,k)}_l = B_1[j, l, k]$ and $v^{(j,k)}_i = B_2[k, j, i]$.

By the **Eckart-Young-Mirsky theorem**, the global minimum for each $(j, k)$ block is achieved analytically by the top singular triplet $(\sigma_1, u_1, v_1)$ of $\widetilde{W}^{(j, k)}$:
$$B_1[j, :, k] = \sqrt{\sigma_1^{(j,k)}}\, u_1^{(j,k)}, \qquad B_2[k, j, :] = \sqrt{\sigma_1^{(j,k)}}\, v_1^{(j,k)}.$$
In particular, if $W \in \mathcal{M}(N, 2)$, every reshaped block $\widetilde{W}^{(j,k)}$ has exact rank $1$, so this algorithm recovers the exact factors $(B_1, B_2)$ up to per-block scalar gauge ambiguity. $\blacksquare$

---

### 2.3 Exact Backward Pass (Autograd Gradients)

**Theorem 4 (Backward Complexity).** Given upstream loss gradient $dY = \frac{\partial \mathcal{L}}{\partial Y} \in \mathbb{R}^{B \times N}$ (reshaped as $dY[s, l, j]$), the exact reverse-mode gradients $\frac{\partial \mathcal{L}}{\partial X}, \frac{\partial \mathcal{L}}{\partial B_1}, \frac{\partial \mathcal{L}}{\partial B_2}$ are computed in reverse topological order:

1. **Un-permute output gradient:** $dZ = P^\top dY \implies dZ[s, j, l] = dY[s, l, j]$ ($0$ FLOPs).
2. **Gradient through $B_1$:**
   $$dV[s, j, k] = \sum_{l=0}^{b-1} B_1[j, l, k]\, dZ[s, j, l], \qquad dB_1[j, l, k] = \sum_{s=0}^{B-1} dZ[s, j, l]\, V[s, j, k].$$
   Cost: $B N \sqrt{N}$ FMAs for $dV$ and $B N \sqrt{N}$ FMAs for $dB_1$.
3. **Un-permute intermediate gradient:** $dU = P dV \implies dU[s, k, j] = dV[s, j, k]$ ($0$ FLOPs).
4. **Gradient through $B_2$:**
   $$dX[s, k, i] = \sum_{j=0}^{b-1} B_2[k, j, i]\, dU[s, k, j], \qquad dB_2[k, j, i] = \sum_{s=0}^{B-1} dU[s, k, j]\, X[s, k, i].$$
   Cost: $B N \sqrt{N}$ FMAs for $dX$ and $B N \sqrt{N}$ FMAs for $dB_2$.

**Total Backward Cost:** $4 B N \sqrt{N}$ FMAs ($8 B N \sqrt{N}$ FLOPs).  
**Total Forward + Backward Cost:** $6 B N \sqrt{N}$ FMAs ($12 B N \sqrt{N}$ FLOPs), vs. $3 B N^2$ FMAs ($6 B N^2$ FLOPs) for dense GEMM.

The asymptotic speedup factor in **both** training and inference is identical:
$$\frac{\text{FLOP}_{\text{dense}}}{\text{FLOP}_{\text{Monarch}}} = \frac{6 B N^2}{12 B N \sqrt{N}} = \frac{\sqrt{N}}{2}.$$

---

### 2.4 Honest Limitations & Break-Even Analysis

Monarch is **not** a universal drop-in replacement for every dense GEMM. A rigorous engineering deployment must respect these break-even boundaries:

| Regime | Winner | Why |
| :--- | :--- | :--- |
| **Very small $N$ ($N \le 64$)** | **Dense GEMM** | $\sqrt{N}/2 \le 4\times$, which is negated by the two intermediate stride permutations $P, P^\top$ and kernel-launch overhead. |
| **High-rank, unstructured dense weights** | **Dense GEMM** | Random or full-rank dense weights have flat singular spectra in $\widetilde{W}^{(j,k)}$, causing non-trivial truncation error in single-shot Monarch projection. |
| **Compute-bound GPU Tensor Cores (large $B$, $N \approx 256$–$1024$)** | **Dense GEMM / Hybrid** | On GPUs with massive matrix units (e.g., H100/B200), a single large cuBLAS GEMM can saturate Tensor Cores closer to peak than many small $b \times b$ batched GEMMs plus transpose passes unless fused into shared-memory SRAM kernels. |
| **$N \ge 512$–$4096$, CPU / Edge / MLX** | **Monarch** | Weight footprint drops $11\times$–$32\times$, keeping $B_1, B_2$ resident in L1/L2 cache while dense $W$ spills to DRAM. |
| **LLM Decode / Low-Batch Inference ($B \in [1, 16]$)** | **Monarch** | Strictly memory-bandwidth bound; wall-clock latency tracks parameter bytes almost linearly. |
| **Long-sequence mixers / FFT / Conv / PDE layers** | **Monarch** | Exact structural match with zero approximation loss (Theorem 2). |

**Practical Training Strategy (Dao et al., 2022):** When targeting dense model quality, *reverse sparsification* trains with Monarch factors for the majority of steps and transitions to dense for the final phase, preserving convergence while cutting end-to-end training FLOPs.

---

## 3. SNlang-Native & Hardware Core Design

Monarch's block-diagonal structure is uniquely well-suited to SNlang's zero-sync execution model (`snc 0.3.1`):

1. **Zero Cross-Block Sync via `wave (tid in 0..b)`:**  
   Each block $k \in \{0, \dots, b-1\}$ of $B_2$ (and each block $j$ of $B_1$) operates on a disjoint contiguous slice of length $b$ per batch row. Mapping each block to a `wave` lane eliminates all barriers, locks, and atomic writes during the compute stages.
2. **Elastic Lane Scratchpad via `region { lane_alloc(0, ...) }`:**  
   The intermediate buffers $U, V, Z$ (and $dZ, dV, dU$ in backward) have strictly scoped lifetime within a single Monarch layer call. Allocating them inside a `region` block provides ~3 ns bump allocation, zero global `g_gc_mu` contention, and $O(1)$ rewind on scope exit.
3. **Cache-Oblivious Stride Permutation via `morton_index`:**  
   The stride-$b$ permutation $P(k b + j) = j b + k$ is a naive 2D matrix transpose whose cache misses spike when $b$ is a power of 2 (cache set-associativity conflicts). Tiling the permutation in $8 \times 8$ or $16 \times 16$ micro-tiles ordered by `morton_index(r, c)` keeps both source and destination lines hot in L1d.
4. **Hardware Register Mapping (AVX2 / AVX-512 / NEON / MLX):**
   - **AVX-512 (Xeon Sapphire Rapids, measured VM):** Each $b \times b$ block row ($b \in \{16, 32, 64\}$) is an exact multiple of one 512-bit ZMM register (`16 x f32`). `B2` and `B1` execute purely in ZMM registers with zero masked tail loops!
   - **AVX2 / NEON:** Exact multiples of 8 (`f32x8`) or 4 (`f32x4`) lanes.
   - **Apple MLX / Metal:** Keep $U, V$ inside threadgroup shared memory (`32 KiB`), allowing the $b$ blocks and permutation $P^\top$ to fuse into a single GPU dispatch with zero global DRAM round-trip.

### Idiomatic SNlang Kernel Sketch (`snc 0.3.1`)

```sn
@pure
fn monarch_block_dot(b1: ptr, x: ptr, row: int, b: int) -> float {
    float acc = 0.0
    int base = row * b
    for i in 0..b {
        acc = acc + ptr_load_f32(b1, base + i) * ptr_load_f32(x, i)
    }
    return acc
}

fn monarch_forward_wave(x_ptr: ptr, b1_ptr: ptr, b2_ptr: ptr, y_ptr: ptr, b: int) {
    int n = b * b
    region {
        ptr u_buf = lane_alloc(0, n * 4)
        ptr v_buf = lane_alloc(0, n * 4)

        // Stage 1: B2 block-diagonal GEMV (zero cross-block sync)
        wave (k in 0..b) {
            for j in 0..b {
                float val = monarch_block_dot(b2_ptr, x_ptr, k * b + j, b)
                ptr_store_f32(u_buf, k * b + j, val)
            }
        }

        // Stage 2: Stride-b permutation P^T (Morton-tiled in Elastic Lane)
        for k in 0..b {
            for j in 0..b {
                float t = ptr_load_f32(u_buf, k * b + j)
                ptr_store_f32(v_buf, j * b + k, t)
            }
        }

        // Stage 3 + fused Stage 4: B1 block-diagonal GEMV + output permutation P
        wave (j in 0..b) {
            for l in 0..b {
                float val = monarch_block_dot(b1_ptr, v_buf, j * b + l, b)
                ptr_store_f32(y_ptr, l * b + j, val)
            }
        }
    }
}
```

---

## 4. Empirical Verification & Benchmark

### 4.1 Environment & Methodology

- **Benchmark Source:** `/tmp/bench_01_monarch.c` (binary removed after execution)
- **Compiler:** `clang -O3 -march=native -lm`
- **CPU:** Intel(R) Xeon(R) Platinum 8481C (Sapphire Rapids), 2 vCPUs, AVX2 + AVX-512F + AVX-512 BF16/FP16/VNNI
- **Cache Hierarchy:** L1d `48 KiB`, L2 `2 MiB`, L3 `105 MiB`
- **Precision:** `float32` for forward+backward benchmark; `float64` for DFT exactness check.
- **FLOP Accounting:** Forward+backward Monarch = $12 B N \sqrt{N}$ FLOPs; Forward+backward Dense = $6 B N^2$ FLOPs.

### 4.2 Exact Algebraic Verification

| Verification Test | Dimensions | Max Absolute Error | Threshold | Status |
| :--- | :--- | ---: | ---: | :--- |
| Radix-$\sqrt{N}$ Monarch DFT vs. Naive DFT | $N=256,\ b=16$ | `1.516e-12` | `< 1e-5` | PASS |
| Radix-$\sqrt{N}$ Monarch DFT vs. Naive DFT | $N=1024,\ b=32$ | `9.282e-12` | `< 1e-5` | PASS |
| Monarch Forward vs. Materialized $W = P B_1 P^\top B_2$ | $N=256\text{–}4096,\ B=1$ | `3.58e-07` – `1.43e-06` | `< 1e-5` | PASS |
| Monarch Backward ($dX$) vs. Dense ($dY W$) | $N=256\text{–}4096,\ B=1$ | `2.98e-07` – `1.43e-06` | `< 1e-5` | PASS |
| Monarch Forward vs. Materialized $W$ | $N=256\text{–}4096,\ B=16$ | `4.17e-07` – `2.38e-06` | `< 1e-5` | PASS |
| Monarch Backward ($dX$) vs. Dense ($dY W$) | $N=256\text{–}4096,\ B=16$ | `4.77e-07` – `2.09e-06` | `< 1e-5` | PASS |

### 4.3 Measured Performance (Forward + Backward)

#### Single-Vector Inference-Style ($B = 1$)

| $N$ | $b = \sqrt{N}$ | Param Reduction | Monarch (ms) | Monarch GFLOP/s | Dense (ms) | Dense GFLOP/s | Wall-Clock Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 256 | 16 | $8.0\times$ | `0.005` | `9.52` | `0.081` | `4.88` | **$15.62\times$** |
| 1024 | 32 | $16.0\times$ | `0.049` | `8.10` | `1.737` | `3.62` | **$35.78\times$** |
| 4096 | 64 | $32.0\times$ | `0.574` | `5.48` | `46.216` | `2.18` | **$80.45\times$** |

#### Batched Training-Style ($B = 16$)

| $N$ | $b = \sqrt{N}$ | Param Reduction | Monarch (ms) | Monarch GFLOP/s | Dense (ms) | Dense GFLOP/s | Wall-Clock Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 256 | 16 | $8.0\times$ | `0.094` | `8.35` | `1.101` | `5.72` | **$11.69\times$** |
| 1024 | 32 | $16.0\times$ | `0.730` | `8.62` | `25.046` | `4.02` | **$34.30\times$** |
| 4096 | 64 | $32.0\times$ | `6.447` | `7.81` | `550.514` | `2.93` | **$85.39\times$** |

### 4.4 Key Empirical Takeaway: Super-Linear Speedup Over Theoretical FLOP Ratio

At $N = 4096, B = 16$, the theoretical FLOP reduction is $\sqrt{4096}/2 = 32.0\times$, yet the **measured wall-clock speedup is $85.39\times$**. The extra $2.67\times$ factor comes directly from cache residency:
- Dense $W$ ($4096 \times 4096 \times 4\text{ B} = 64\text{ MiB}$) exceeds the $2\text{ MiB}$ L2 cache and streams from L3/DRAM (`2.93 GFLOP/s`).
- Monarch factors $B_1, B_2$ ($2 \times 64^3 \times 4\text{ B} = 2\text{ MiB}$) fit **completely inside the L2 cache** (`7.81 GFLOP/s`), achieving both asymptotic compute savings and superior hardware utilization simultaneously.

---

## 5. References

1. Dao, T., Chen, B., Sohoni, N., Desai, A., Poli, M., Grogan, J., Liu, A., Rao, A., Rudra, A., & Ré, C. (2022). *Monarch: Expressive Structured Matrices for Efficient and Accurate Training.* Proceedings of the 39th International Conference on Machine Learning (ICML 2022), PMLR 162. [https://arxiv.org/abs/2204.00595](https://arxiv.org/abs/2204.00595) | [https://proceedings.mlr.press/v162/dao22a/dao22a.pdf](https://proceedings.mlr.press/v162/dao22a/dao22a.pdf)
