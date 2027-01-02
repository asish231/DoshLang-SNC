# P05: Holographic Group-Convolutional & Lie-Group Operators (HGLG-1T)

> **Marathon Track:** 1-Trillion-Parameter Post-Matrix AI Research Marathon (Wave-1 Proposal)  
> **Proposer:** P05 — Holographic / Group-Convolutional & Lie-Group Operators  
> **Target Runtime:** DoshLang-SNC (`snc 0.3.1`), Layer-0 SIMD `fwht_f64` (`compiler/runtime.c:13158`), `region` / `lane_alloc` arenas  
> **Status:** Wave-1 First-Principles Specification (No code modified)

---

## 1. Executive Thesis

**HGLG-1T** replaces dense $d \times d$ matrix multiplications and LayerNorm/RMSNorm stabilization with **exact norm-preserving algebraic operators** over a semidirect product of:
1. **Abelian Dyadic Group Convolution** on $\mathbb{Z}_2^k$ (Holographic Reduced Representations / HRR) via the normalized Fast Walsh-Hadamard Transform $\widehat{H}_N = N^{-1/2} H_N$, and
2. **Non-Abelian Lie-Group Rotations** via **block-unit quaternions** $\mathrm{SU}(2)^{N/4}$ (Hamilton product) and **dyadic Cayley-Givens butterfly stages** in $\mathrm{SO}(N)$.

Because every linear/binding operator is strictly orthogonal ($Q^\top Q = I_N$) and every nonlinear phase gate acts on angles without altering radial magnitude, signal norms are preserved **identically on the hypersphere $\mathbb{S}^{N-1}$** ($\|y\|_2 = \|x\|_2$ up to floating-point rounding) with **zero matrix multiply** and **zero LayerNorm**.

Scaling to **1.0995T parameters ($2^{40}$)** is achieved via a **Mixture-of-Group-Experts (MoGE)** bank of $E = 16{,}384$ sparse Lie/HRR experts per layer at width $N = 65{,}536 = 2^{16}$, activating only $k = 2$ experts per token ($134.2\text{M}$ active parameters, $0.872\text{ GFLOPs/token}$ — **~2,292× fewer FLOPs/token** than a dense 1T Transformer).

---

## 2. Exact Mathematical Operator

### 2.1 Abelian HRR Binding & Unbinding on $\mathbb{Z}_2^k$ (Baseline)

Let $N = 2^k$ and let $H_N \in \{\pm 1\}^{N \times N}$ be the Sylvester-Walsh-Hadamard matrix. Define the **orthonormal involution**:
$$\widehat{H}_N = \frac{1}{\sqrt{N}} H_N, \qquad \widehat{H}_N^\top = \widehat{H}_N, \qquad \widehat{H}_N^2 = I_N.$$

The **dyadic (XOR) group convolution** binding two vectors $x, w \in \mathbb{R}^N$ is:
$$x \circledast_{\mathbb{Z}_2^k} w \;=\; \widehat{H}_N \big( (\widehat{H}_N x) \odot (\widehat{H}_N w) \big).$$

Define the **bipolar unitary binding operator** $B_w : \mathbb{R}^N \to \mathbb{R}^N$ where the spectral code $s_w = \widehat{H}_N w$ is constrained to $s_w[i] \in \{\pm 1\}$:
$$B_w(x) = \widehat{H}_N \big( s_w \odot \widehat{H}_N x \big).$$

- **Exact Orthogonality (No LayerNorm):**
  $$\|B_w(x)\|_2^2 = \|s_w \odot \widehat{H}_N x\|_2^2 = \sum_{i=0}^{N-1} s_w[i]^2 (\widehat{H}_N x)_i^2 = \|\widehat{H}_N x\|_2^2 = \|x\|_2^2.$$
- **Exact Self-Inverse Unbinding:** Since $s_w^2 = \mathbf{1}$, $B_w^{-1} = B_w^\top = B_w$, so $B_w(B_w(x)) = x$ with **zero approximation noise** for a single bound item.
- **Fundamental Limit (Abelian Commutativity):** Because $\mathbb{Z}_2^k$ is abelian, $B_{w_1} B_{w_2} = B_{w_2} B_{w_1}$ identically. Pure HRR convolution **cannot encode non-commutative syntax or role-order** (e.g., `dog bites man` vs. `man bites dog`) without symmetry breaking.

*(Comparison with circular convolution on $\mathbb{Z}_N$ via FFT: $\mathbb{Z}_N$ is also abelian and requires complex arithmetic + twin-frequency phase conjugate $e^{-i\phi}$ for unbinding; $\mathbb{Z}_2^k$ via FWHT requires zero multiplies inside the butterfly and is real-valued.)*

---

### 2.2 Non-Abelian Extension: $\mathrm{SU}(2)^{N/4}$ Quaternions + Dyadic Cayley-Givens Butterflies

To break commutativity while retaining **strict isometry** ($\|y\|_2 = \|x\|_2$), we compose three non-commuting orthogonal subgroups:

#### (a) Dyadic Cayley-Givens Butterfly $Q(\Theta) \in \mathrm{SO}(N)$
For $S = \log_2 N$ stages indexed by stride $h = 2^{s-1}$ ($s = 1, \dots, S$), each stage partitions indices into $N/2$ disjoint pairs $(i+j,\; i+j+h)$ and applies a rational **Cayley-parameterized planar rotation** with unconstrained real parameter $t = \tan(\theta/2) \in \mathbb{R}$:
$$\cos\theta = \frac{1 - t^2}{1 + t^2}, \qquad \sin\theta = \frac{2t}{1 + t^2}, \qquad \begin{pmatrix} u' \\ v' \end{pmatrix} = \begin{pmatrix} \cos\theta & -\sin\theta \\ \sin\theta & \cos\theta \end{pmatrix} \begin{pmatrix} u \\ v \end{pmatrix}.$$

- **Zero Transcendentals:** Rational Cayley map avoids `sin`/`cos` calls in forward and backward passes.
- **Exact Determinant $+1$:** $\cos^2\theta + \sin^2\theta = \frac{(1-t^2)^2 + 4t^2}{(1+t^2)^2} = \frac{(1+t^2)^2}{(1+t^2)^2} = 1$, hence $G_s \in \mathrm{SO}(N)$ identically.
- **Non-Abelian Full-Rank Mixing:** Because consecutive stages couple orthogonal dyadic coordinate pairs, $G_{s+1} G_s \neq G_s G_{s+1}$. A full stack $Q(\Theta) = G_S \cdots G_2 G_1$ connects every input coordinate to every output coordinate in $S = \log_2 N$ stages ($3N \log_2 N$ FLOPs total, **no GEMM**).

#### (b) Block-Unit Quaternion Binding $U_q \in \mathrm{SU}(2)^{N/4}$
Reshape $x \in \mathbb{R}^N$ into $N/4$ quaternions $x_j = a_j + b_j \mathbf{i} + c_j \mathbf{j} + d_j \mathbf{k} \in \mathbb{H}$. Parameterize each learned filter $q_j$ by an unconstrained 3-vector $v_j \in \mathbb{R}^3$ via the **$\mathbb{R}^3 \to \mathbb{S}^3$ Cayley/stereographic map**:
$$q_j = \frac{(1 - \|v_j\|^2,\; 2 v_{j,1},\; 2 v_{j,2},\; 2 v_{j,3})}{1 + \|v_j\|^2} \in \mathrm{SU}(2) \cong \mathbb{S}^3.$$
Apply the left **Hamilton product** $x_j' = q_j \otimes_{\mathbb{H}} x_j$:
$$\|q_j \otimes_{\mathbb{H}} x_j\|_2 = \|q_j\|_2 \, \|x_j\|_2 = 1 \cdot \|x_j\|_2 = \|x_j\|_2.$$
- **Strictly Non-Commutative:** $q_1 \otimes_{\mathbb{H}} q_2 \neq q_2 \otimes_{\mathbb{H}} q_1$ encodes asymmetric ordered relations natively within every 4-tuple.
- **Inverse Unbinding:** $q_j^{-1} = q_j^*$ (quaternion conjugate; negate vector part).

#### (c) Norm-Preserving Spherical Phase Gate $\Phi_{\gamma,\beta}$
To introduce nonlinearity without leaving the hypersphere $\mathbb{S}^{N-1}$, pair coordinates into $N/2$ complex phasors $z_j = r_j e^{i\alpha_j} = x_{2j} + i x_{2j+1}$ and apply a **radial-invariant phase modulation**:
$$\Phi_{\gamma,\beta}(z_j) = r_j \, \exp\!\Big(i \big(\alpha_j + \gamma_j \cos(\alpha_j - \beta_j)\big)\Big).$$
*(Alternative cheap algebraic form: apply a data-dependent Cayley-Givens angle $t_j(x) = \gamma_j \cdot \frac{x_{2j}}{r_j + \varepsilon} + \beta_j$.)*
- **Strict Isometry:** $|\Phi_{\gamma,\beta}(z_j)| = r_j$, so $\|\Phi_{\gamma,\beta}(x)\|_2 = \|x\|_2$ **exactly**.

---

### 2.3 Full HGLG-1T Layer Operator (Zero Matrix Multiply, Zero LayerNorm)

For layer $\ell \in \{1, \dots, L\}$, a sparse top-$k$ router selects expert indices $\mathcal{E}_\ell(x_t) \subset \{1, \dots, E\}$ with weights $\alpha_e \ge 0$, $\sum_{e \in \mathcal{E}_\ell} \alpha_e = 1$. Each expert $e$ computes the strictly unitary composition:
$$\mathcal{U}_{\ell,e}(x) \;=\; \widehat{H}_N \Big( U_{q^{(2)}_{\ell,e}} \Big( \Phi_{\gamma_{\ell,e},\beta_{\ell,e}} \Big( \widehat{H}_N \Big( U_{q^{(1)}_{\ell,e}} \Big( B_{w_{\ell,e}}\big( Q(\Theta_{\ell,e})\, x \big) \Big) \Big) \Big) \Big) \Big).$$

**Theorem 1 (Exact Forward Norm Conservation):**  
In exact real arithmetic, every factor in $\mathcal{U}_{\ell,e}$ is an isometry on $\mathbb{R}^N$:
$$\|\mathcal{U}_{\ell,e}(x)\|_2 = \|x\|_2 \qquad \forall x \in \mathbb{R}^N.$$
*Proof:* $Q(\Theta) \in \mathrm{SO}(N)$, $B_w \in \mathrm{O}(N)$, $U_{q^{(1)}}, U_{q^{(2)}} \in \mathrm{SU}(2)^{N/4} \subset \mathrm{SO}(N)$, $\widehat{H}_N \in \mathrm{O}(N)$, and $|\Phi_{\gamma,\beta}(z_j)| = |z_j|$ pointwise. Their composition preserves $\|\cdot\|_2$ identically. $\square$

**Layer Aggregation (Residual Hyperspherical Interpolation):**  
When mixing $k = 2$ experts with the residual state $x_t$ via $\tilde{x}_t = \cos(\rho_\ell) x_t + \sin(\rho_\ell) \sum_{e \in \mathcal{E}_\ell} \alpha_e \mathcal{U}_{\ell,e}(x_t)$, cross-terms in high dimension $N$ have std $O(1/\sqrt{N})$. To eliminate cumulative drift over $L = 64$ layers, apply a single scalar projection $\hat{x}_t = \tilde{x}_t / \|\tilde{x}_t\|_2$ ($O(N)$, no mean subtraction, no affine gain/bias).

**Holographic Recurrent Memory (Sequence Mixing Without $O(T^2)$ Attention):**  
Across sequence steps $t = 1, \dots, T$, maintain a fixed-size holographic state $S_t \in \mathbb{R}^N$:
$$S_t = \cos(\eta_t)\, \mathcal{U}_{\text{mem}}(S_{t-1}) + \sin(\eta_t)\, \big( U_{q_k}(k_t) \circledast_{\mathbb{Z}_2^k} v_t \big), \qquad r_t = B_{k_t}^{-1}(S_t).$$

---

## 3. Exact 1-Trillion-Parameter Physics

### 3.1 Primary Binary-Exact 1.10T Configuration (HGLG-1T)

| Hyperparameter | Symbol | Exact Value | Rationale |
|---|---:|---:|---|
| Layers | $L$ | $64 = 2^6$ | Sufficient depth for hierarchical non-abelian composition |
| Holographic Width | $N$ | $65{,}536 = 2^{16}$ | Fits single FP64 buffer (`512 KiB`) in 2 MiB L2 cache; $M_{\max} \approx 1{,}755$ items |
| Experts per Layer (MoGE) | $E$ | $16{,}384 = 2^{14}$ | Scales parameters to 1T without dense $N \times N$ matrices |
| Active Experts per Token | $k$ | $2$ | Sparse conditional routing |
| Butterfly Stages / Expert | $S$ | $16 = \log_2 N$ | Full-rank dyadic mixing ($8N$ angles/expert) |
| Quaternion Bind Banks / Expert | $K_q$ | $2$ | $U_{q^{(1)}}, U_{q^{(2)}}$ ($2N$ raw params/expert) |
| Bipolar HRR Bind Slots / Expert | $K_b$ | $4$ | Role/filler spectral codes ($4N$ params/expert) |
| Phase Gate Vectors / Expert | $K_\phi$ | $2$ | $\gamma, \beta$ ($2N$ params/expert) |
| **Params per Expert** | $P_e$ | $16N = \mathbf{1{,}048{,}576} = 2^{20}$ | $(8 + 2 + 4 + 2) N$ |
| **Total MoGE Parameters** | $P_{\text{MoGE}}$ | $\mathbf{1{,}099{,}511{,}627{,}776} = 2^{40}$ | **1.0995T (exact power of 2)** |
| Active Params / Token | $P_{\text{act}}$ | $134{,}217{,}728$ (**134.2M**) | $0.0122\%$ of total params |

*Overhead (outside MoGE trunk):*
- Token Embedding/Unembedding (holographic codebook $V = 128{,}000 \times 256$ projected via shared orthogonal butterfly): **$32.8\text{M}$ params** (vs. $8.39\text{B}$ if full dense $V \times N$).
- Router per layer ($E = 16{,}384 \times r = 64$ FWHT-projected signature): **$67.1\text{M}$ params**.

---

### 3.2 Superposition Crosstalk & SNR Capacity vs. Width $N$

For $M$ unit-norm quasi-orthogonal key-value pairs $(k_m, v_m)$ bound and superposed into $S = \frac{1}{\sqrt{M}} \sum_{m=1}^M (k_m \circledast v_m) \in \mathbb{R}^N$:
- **Signal amplitude** upon unbinding $k_j^{-1} \circledast S$: $1$
- **Crosstalk noise variance:** $\sigma_{\text{noise}}^2 = \frac{M - 1}{N} \approx \frac{M}{N}$ (**amplitude std** $= \mathbf{O(\sqrt{M/N})}$)
- **Linear Power SNR:** $\mathrm{SNR}_{\text{lin}} = \frac{N}{M - 1}$ ($\mathrm{SNR}_{\text{dB}} = 10 \log_{10}(N / M)$)

For reliable nearest-neighbor cleanup against a vocabulary $V = 128{,}000$, the Gaussian union bound $V \exp(-\mathrm{SNR}_{\text{lin}} / 2) \le p_{\text{err}}$ requires $\mathrm{SNR}_{\text{lin}} \ge 2 \ln(V / p_{\text{err}})$:

| Width $N$ | Buffer (FP64) | $M_{\max}$ ($p_{\text{err}}=10^{-2}$, 15.15 dB) | $M_{\max}$ ($p_{\text{err}}=10^{-3}$, 15.72 dB) | $M_{\max}$ ($p_{\text{err}}=10^{-6}$, 17.09 dB) | $\sqrt{M_{\max}/N}$ ($p_{\text{err}}=10^{-3}$) |
|---:|---:|---:|---:|---:|---:|
| $4{,}096$ | $32\text{ KiB}$ | $125$ | $110$ | $80$ | $0.164$ |
| $16{,}384$ | $128\text{ KiB}$ | $501$ | $439$ | $320$ | $0.164$ |
| **$65{,}536$** | **$512\text{ KiB}$** | **$2{,}002$** | **$1{,}755$** | **$1{,}281$** | **$0.164$** |
| $262{,}144$ | $2{,}048\text{ KiB}$ | $8{,}009$ | $7{,}021$ | $5{,}125$ | $0.164$ |
| $1{,}048{,}576$ | $8{,}192\text{ KiB}$ | $32{,}037$ | $28{,}086$ | $20{,}500$ | $0.164$ |

**Key Scaling Law:** Holographic memory capacity scales **strictly linearly** with width $N$ ($M_{\max} \approx 0.0268\, N$ at $V = 128\text{K}, p_{\text{err}} = 10^{-3}$). Reaching a 128K-token exact lossless context in a *single* unsegmented vector $S_t$ would require $N \approx 4.8\text{M}$ width — impractical without multi-slot banking.

---

### 3.3 Exact Compute / Token Breakdown

Per active expert at $N = 65{,}536$ ($S = 16$):

| Stage | Formula | FLOPs / Expert | Share |
|---|---|---:|---:|
| Cayley-Givens Butterfly ($16$ stages) | $16 \times (N/2) \times 6$ | $48N = 3.146\text{M}$ | $46.2\%$ |
| $2\times$ In-Place FWHT (`fwht_f64`) | $2 \times N \log_2 N$ (add/sub only) | $32N = 2.097\text{M}$ | $30.8\%$ |
| $2\times$ Quaternion $\mathrm{SU}(2)^{N/4}$ | $2 \times (N/4) \times 28$ | $14N = 0.918\text{M}$ | $13.5\%$ |
| Norm-Preserving Phase Gate $\Phi$ | $6N$ | $6N = 0.393\text{M}$ | $5.8\%$ |
| Bipolar HRR Spectral Binds ($4$ slots) | $4N$ | $4N = 0.262\text{M}$ | $3.8\%$ |
| **Total per Active Expert** | **$104N$** | **$6.816\text{M}$** | **$100\%$** |

- **Total Active FLOPs / Token ($L = 64, k = 2$):**
  $$128 \times 6{,}815{,}744 = \mathbf{872.4\text{M FLOPs/token}} \approx \mathbf{0.872\text{ GFLOPs/token}}.$$
- **Comparison:**
  - Dense 1T Transformer ($2P \approx 2{,}000\text{ GFLOPs/token}$): **~2,292× reduction** in compute/token.
  - Sparse 1T MoE (40B active $\approx 80\text{ GFLOPs/token}$): **~92× reduction** in compute/token.

---

### 3.4 Memory Footprint & Roofline Arithmetic Intensity

For $P_{\text{MoGE}} = 2^{40} = 1{,}099{,}511{,}627{,}776$ parameters:

| Precision | Total Footprint (Weights) | Active Bytes / Token ($k=2$) | Arithmetic Intensity (FLOP/B) | Regime |
|---|---:|---:|---:|---|
| FP32 | $4.398\text{ TB}$ | $536.9\text{ MB}$ | $1.63$ | Strictly BW-bound |
| **BF16 / FP16** | **$2.199\text{ TB}$** | **$268.4\text{ MB}$** | **$3.25$** | **Strictly BW-bound** |
| FP8 | $1.100\text{ TB}$ | $134.2\text{ MB}$ | $6.50$ | BW-bound |
| INT4 | $0.550\text{ TB}$ | $67.1\text{ MB}$ | $13.00$ | BW-bound |

*Caveat:* At batch size $B = 1$, every token pays full HBM streaming latency for $134.2\text{M}$ expert params at **3.25 FLOP/B** (far below the 150–300 FLOP/B ridge point of modern accelerators). Throughput scales only when batching routes many tokens to the same experts.

---

### 3.5 Comparison Across Alternative 1T Scaling Points

| Config | $L$ | $N$ | $E$ | $k$ | Total Params | Active Params | Active FLOPs/tok | FP8 Mem |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **HGLG-1T (Primary)** | **64** | **65,536** | **16,384** | **2** | **1.100T ($2^{40}$)** | **134.2M** | **0.872 GFLOPs** | **1.100 TB** |
| Balanced (Config D) | 80 | 65,536 | 16,384 | 2 | 1.031T | 125.8M | 0.980 GFLOPs | 1.031 TB |
| Ultra-Wide (Config B) | 96 | 262,144 | 4,096 | 2 | 1.340T | 654.3M | 5.18 GFLOPs | 1.340 TB |
| Monolithic (No MoE) | 128 | 1,048,576 | 1 | 1 | **0.0019T (1.9B!)** | 1.879B | 15.17 GFLOPs | 1.9 GB |

*Critical insight:* **Without MoGE**, pure $O(N \log N)$ operators **cannot reach 1T parameters** at any tractable width ($N = 1\text{M}, L = 128$ yields only $1.9\text{B}$ parameters). Sparse expert banks (or massive associative memory tables) are mathematically mandatory to hit $10^{12}$ parameters without dense matrices.

---

## 4. Mapping to SNlang (`fwht_f64`, `region`, Zero-Alloc Group Transforms)

### 4.1 Verified SNlang Primitives Used
From the DoshLang-SNC repository (inspected read-only):
- **`fwht_f64(ptr buf, int n)`** → lowers to `@sn_fwht_f64(ptr, i64)` (`compiler/src/llvm.rs:699`, `compiler/runtime.c:13158-13176`):
  - Enforces power-of-2 guard `(n & (n - 1)) != 0`.
  - Dispatches at runtime to AVX-512 (`sn_fwht_f64_avx512`, `h >= 8` using `_mm512_add_pd`/`_mm512_sub_pd`) or AVX2 (`sn_fwht_f64_avx2`, `h >= 4` using `_mm256_add_pd`/`_mm256_sub_pd`).
  - **Zero multiplications** inside the butterfly, **zero heap allocations**.
  - **Important:** `sn_fwht_f64` computes the **unnormalized** $H_N x$; the $1/\sqrt{N}$ factor (or $1/N$ across a forward-inverse pair) must be fused into the spectral multiply loop.
- **`ntt_conv_i64`** (`compiler/src/llvm.rs:700`): Available for exact integer/modular cyclic group convolution over $\mathbb{Z}_p$ when testing finite-field HRR variants.
- **`region { lane_alloc(0, bytes) }`**: Bump-allocated arena with $O(1)$ bulk rewind on scope exit — **zero GC pause**.
- **`ptr_load_f64(buf, offset_bytes)` / `ptr_store_f64(buf, offset_bytes, val)`**: Direct typed FP64 memory access (byte offset `i * 8`, matching `packages/linalg/linalg.sn:569`).

### 4.2 Zero-Allocation Kernel Sketch (HGLG Expert Forward)

```snlang
// In-place orthonormal HGLG expert forward inside a zero-GC `region` arena.
// All pointers are pre-allocated FP64 buffers of length N = 65536 (512 KiB each).
fn hglg_expert_inplace(
    ptr x_buf,        // input/output state (len N, byte size N*8)
    ptr t_angles,     // S*N/2 Cayley-Givens params (t = tan(theta/2))
    ptr spec_w,       // N bipolar {-1, +1} HRR spectral codes (pre-scaled by 1/N)
    ptr q1_vec,       // N/4 * 3 Cayley quaternion generators (or pre-normalized 4-tuples)
    ptr q2_vec,       // N/4 * 3 second quaternion bank
    ptr gamma_beta,   // 2N spherical phase-gate params
    int n             // must be power of 2 (e.g. 65536)
) {
    // 1. Dyadic Cayley-Givens butterfly stack (S = log2(N) stages, exact SO(N))
    int h = 1
    int stage_off = 0
    while (h < n) {
        int i = 0
        while (i < n) {
            int j = 0
            while (j < h) {
                int idx_u = i + j
                int idx_v = idx_u + h
                float t = ptr_load_f64(t_angles, (stage_off + (i >> 1) + j) * 8)
                float t2 = t * t
                float inv = 1.0 / (1.0 + t2)
                float c = (1.0 - t2) * inv
                float s = (2.0 * t) * inv
                float u = ptr_load_f64(x_buf, idx_u * 8)
                float v = ptr_load_f64(x_buf, idx_v * 8)
                ptr_store_f64(x_buf, idx_u * 8, c * u - s * v)
                ptr_store_f64(x_buf, idx_v * 8, s * u + c * v)
                j += 1
            }
            i += (h << 1)
        }
        stage_off += (n >> 1)
        h = (h << 1)
    }

    // 2. Unitary HRR binding on Z_2^k via Layer-0 SIMD fwht_f64 (0 allocs, 0 butterfly muls)
    fwht_f64(x_buf, n)
    int k = 0
    while (k < n) {
        // spec_w already folds the 1/N involution normalization
        ptr_store_f64(x_buf, k * 8, ptr_load_f64(x_buf, k * 8) * ptr_load_f64(spec_w, k * 8))
        k += 1
    }
    fwht_f64(x_buf, n)

    // 3. Block-unit quaternion Hamilton product U_q1 (non-abelian SU(2)^{N/4})
    //    followed by phase gate + second FWHT/SU(2) stage (omitted for brevity;
    //    identical in-place ptr_load_f64 / ptr_store_f64 pattern).
}

fn hglg_token_step(ptr x_in, int n) {
    region {
        ptr work = lane_alloc(0, n * 8)   // 512 KiB at N=65536, fits in 2 MiB L2!
        // ... copy/route active experts into `work` ...
        // hglg_expert_inplace(work, ...)
    } // O(1) arena rewind; zero GC pressure
}
```

### 4.3 Missing Layer-0 Runtime Intrinsics Needed (Future Engineering)
Currently `compiler/runtime.c` accelerates `fwht_f64` and `ntt_conv_i64`, but does **not** yet have AVX-512 intrinsics for:
1. `sn_cayley_givens_f64(ptr x, ptr t, int64_t n)` — fused vectorized butterfly rotation for `h >= 8` (without this, step 1 runs in scalar loops and dominates wall time).
2. `sn_quat_mul_f64(ptr x, ptr q, int64_t n_quads)` — 4-wide Hamilton product without cross-lane shuffle stalls.
3. **Real FP16/BF16 storage kernels** — `fwht_f64` operates strictly on `double` (8 B/elem). Storing 1.10T params in FP64 would consume **8.8 TB** (4× BF16), so production HGLG-1T requires BF16/FP8-resident parameter streaming unpacked into FP32/FP64 registers inside L1/L2.

---

## 5. Honest Weak Spots & Attack Vectors for Wave-2 Critics

1. **$O(\sqrt{M/N})$ Superposition Crosstalk (Hard Information-Theoretic Ceiling):**  
   Bundling $M$ items into a single $N$-dimensional holographic state injects additive noise with std $\sqrt{(M-1)/N}$. At $N = 65{,}536$, reliable single-vector retrieval caps at **$M_{\max} \approx 1{,}755$ items** ($p_{\text{err}} = 10^{-3}$). Long-context modeling (32K–1M tokens) **cannot** rely on a single flat HRR accumulator; it requires decay/forgetting ($\eta_t$), multi-slot paging, or hierarchical chunking — which undermines the "single vector replaces KV cache" pitch.
2. **Abelian Commutativity vs. Non-Abelian Cost:**  
   Pure HRR ($\mathbb{Z}_2^k$ or $\mathbb{Z}_N$) is commutative ($a \circledast b = b \circledast a$) and fails on order-sensitive reasoning. Our $\mathrm{SU}(2)^{N/4}$ + Givens butterfly fix breaks commutativity, **but** accounts for **60% of expert FLOPs** ($48N + 14N = 62N$ of $104N$) and requires **two new SIMD runtime intrinsics** (`sn_cayley_givens_f64`, `sn_quat_mul_f64`) not yet present in `compiler/runtime.c`.
3. **Expressivity Gap vs. Dense Projections (No Rank-$d$ Arbitrary Linear Maps):**  
   A single $S = \log_2 N$-stage Givens butterfly has only $\frac{N}{2}\log_2 N \approx 524\text{K}$ degrees of freedom compared to $N^2 \approx 4.3\text{B}$ for a dense orthogonal matrix — a **$8{,}192\times$ manifold dimensionality reduction**. Moreover, strict isometry ($\|y\|_2 = \|x\|_2$) forbids **singular value attenuation / rank collapse** (e.g., projecting irrelevant features to zero). Purely unitary layers struggle with sharp feature suppression unless relaxed to contractive/gated residual mixes.
4. **Severe HBM Bandwidth Bottleneck (3.25 FLOP/B Arithmetic Intensity):**  
   With $134.2\text{M}$ active parameters and only $872.4\text{M}$ FLOPs/token, HGLG-1T sits deep in the memory-bound regime ($3.25\text{ FLOP/B}$ in BF16 vs. 150–300 FLOP/B hardware ridge point). Without very large batch sizes or structured weight sharing, the massive FLOP reduction will **not** translate into proportional wall-clock speedup on GPU/HBM hardware.
5. **FP64 Drift & Gradient Stability Through $L = 64$ Orthogonal Layers:**  
   Although exact arithmetic guarantees $\|y\|_2 = \|x\|_2$, each Cayley division $\frac{1}{1+t^2}$ and `fwht_f64` butterfly accumulates rounding error. Over $L = 64$ layers in BF16/FP16 (without FP32 accumulation), norm drift can reach several percent, requiring periodic scalar renormalization $x / \|x\|_2$. Worse, the rational Cayley map has **vanishing gradients** as $|t| \to \infty$ ($\frac{d\theta}{dt} = \frac{2}{1+t^2} \to 0$), slowing learning of large-angle rotations ($\theta \approx \pi$).
6. **Routing Collapse at $E = 16{,}384$ Experts:**  
   Scaling MoGE to $16{,}384$ experts per layer (with a tiny $r=64$ router) introduces extreme load-imbalance risk and dead experts during training. Standard auxiliary load-balancing losses may be insufficient without hierarchical/tree routing.
