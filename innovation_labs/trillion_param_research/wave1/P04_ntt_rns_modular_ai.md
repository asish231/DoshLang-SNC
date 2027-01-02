# P04: Exact Residue Number System (RNS) + Negacyclic NTT Architecture for 1-Trillion-Parameter Post-Matrix AI

- **Proposer**: Wave-1 P04 (Number-Theoretic / Finite-Field / Modular NTT Computing)
- **Target System**: DoshLang-SNC (`compiler/runtime.c`, `packages/linalg/linalg.sn`, `SNLANG_SPEC.md`)
- **Date**: 2027-01-01
- **Status**: Wave-1 Proposal (for Wave-2 adversarial critique — no code modified)

---

## 0. Executive Thesis

We propose **`RNS-PolyNet-1T`**, a 1-trillion-parameter ($10^{12}$) post-matrix sequence/foundation architecture that replaces **dense IEEE-754 floating-point matrix multiplications** ($O(N^2)$ MACs with non-associative rounding drift) with **exact negacyclic polynomial ring convolutions** in the cyclotomic quotient ring:

$$\mathcal{R}_M = \mathbb{Z}_M[x] / (x^N + 1) \;\cong\; \prod_{k=0}^{K-1} \mathbb{Z}_{p_k}[x] / (x^N + 1)$$

using a **Residue Number System (RNS)** over $K$ coprime NTT-friendly primes $p_0, \dots, p_{K-1}$ and the **Number-Theoretic Transform (NTT)**.

**Core trade-off stated upfront**: Pure multi-limb RNS weight storage ($K=3$–$4$ 30-bit limbs) *bloats* 1T weights to **11.25–15.0 TB** (vs. 2.0 TB FP16). Therefore, a viable 1T design **must** store parameters in compact signed **INT4/INT8** ($0.5$–$1.0\text{ TB}$) and **lift on-the-fly** into $K$-lane RNS residues only inside SRAM/register-resident NTT compute tiles. In exchange, each linear mixing block drops from $N^2$ dense MACs to $N \log_2 N + N$ modular multiplications (**315×–2,048× fewer multiplications** for $N \in [4096, 32768]$ with cached evaluation-domain weights) and eliminates floating-point rounding drift and catastrophic cancellation in long-context recurrent state evolution.

---

## 1. Exact Mathematical Operator

### 1.1 Negacyclic Polynomial Ring Convolution

For token channel vectors $a, w \in \mathbb{Z}_M^N$ encoded as polynomials $a(x) = \sum_{j=0}^{N-1} a_j x^j$ and $w(x) = \sum_{j=0}^{N-1} w_j x^j$ with power-of-two ring dimension $N = 2^m$, the fundamental mixing operator is:

$$y(x) = a(x) \star w(x) \;\equiv\; a(x) \cdot w(x) \pmod{x^N + 1, \; M}$$

Equivalently, in coefficient form, $y = C_{\text{neg}}(w)\, a \pmod M$, where $C_{\text{neg}}(w) \in \mathbb{Z}_M^{N \times N}$ is a **negacyclic Toeplitz matrix**:

$$y_t = \sum_{j=0}^{t} w_{t-j} a_j \;-\; \sum_{j=t+1}^{N-1} w_{N+t-j} a_j \pmod M$$

Unlike cyclic convolution ($x^N - 1$), the negacyclic ring ($x^N + 1$) eliminates the DC-symmetry artifact and aligns with anti-periodic boundary conditions used in Ring-LWE / lattice cryptography and signed spectral filtering.

### 1.2 Chinese Remainder Theorem (CRT) & RNS Decomposition

Let $p_0, \dots, p_{K-1}$ be pairwise coprime NTT-friendly primes satisfying $2N \mid (p_k - 1)$, with total dynamic range $M = \prod_{k=0}^{K-1} p_k$. By the Chinese Remainder Theorem, every signed integer $z \in \left[-\frac{M-1}{2},\, \frac{M-1}{2}\right]$ has a unique, **carry-free** RNS representation:

$$\text{RNS}(z) = \big(z^{(0)}, z^{(1)}, \dots, z^{(K-1)}\big), \qquad z^{(k)} = z \bmod p_k$$

Addition, subtraction, and polynomial multiplication execute **completely independently across the $K$ lanes** with zero inter-lane carries:

$$y^{(k)}(x) = \text{INTT}_{p_k}\!\Big(\text{NTT}_{p_k}\big(a^{(k)}(x)\big) \odot \text{NTT}_{p_k}\big(w^{(k)}(x)\big)\Big) \pmod{p_k}$$

where $\odot$ denotes component-wise (Hadamard) product in $\mathbb{Z}_{p_k}^N$.

#### Verified NTT-Friendly Primes

All primes below were programmatically verified for primality, 2-adicity, and quadratic non-residue check $g^{(p-1)/2} \equiv -1 \pmod p$:

| Lane / Name | Prime $p_k$ | Factorization $p_k - 1$ | Bit Width | Primitive Root $g_k$ | Max Negacyclic $N$ ($2N \mid p_k-1$) |
| :--- | :---: | :---: | :---: | :---: | :---: |
| `p0` | `998244353` | $119 \cdot 2^{23}$ | 30-bit | `3` | $2^{22} = 4{,}194{,}304$ |
| `p1` | `1004535809` | $479 \cdot 2^{21}$ | 30-bit | `3` | $2^{20} = 1{,}048{,}576$ |
| `p2` | `469762049` | $7 \cdot 2^{26}$ | 29-bit | `3` | $2^{25} = 33{,}554{,}432$ |
| `p3` | `167772161` | $5 \cdot 2^{25}$ | 28-bit | `3` | $2^{24} = 16{,}777{,}216$ |
| `BabyBear` | `2013265921` | $15 \cdot 2^{27}$ | 31-bit | `31` | $2^{26} = 67{,}108{,}864$ |
| `KoalaBear` | `2130706433` | $127 \cdot 2^{24}$ | 31-bit | `3` | $2^{23} = 8{,}388{,}608$ |
| `Goldilocks` | `18446744069414584321` | $(2^{32}-1) \cdot 2^{32}$ | 64-bit | `7` | $2^{31}$ |

**Composite RNS dynamic ranges**:
- **$K=3$ (`p0, p1, p2`)**: $M_3 = 4.711 \times 10^{26}$ (**89 bits** of exact signed dynamic range — sufficient for multi-layer accumulation before rescaling without overflow).
- **$K=4$ (`p0, p1, p2, p3`)**: $M_4 = 7.903 \times 10^{34}$ (**116 bits** of exact signed dynamic range — supports full gradient accumulation and CRT exactness checks).

### 1.3 Negacyclic Twist & Harvey's Lazy Butterfly

Because $2N \mid (p_k - 1)$, each lane possesses a primitive $2N$-th root of unity $\psi_k = g_k^{(p_k-1)/(2N)} \bmod p_k$ with $\psi_k^N \equiv -1 \pmod{p_k}$. The negacyclic NTT uses a **Cooley-Tukey (CT) forward transform** fused with the $\psi_k^j$ twist, paired with a **Gentleman-Sande (GS) inverse transform** fused with $\psi_k^{-j} N^{-1}$ — eliminating both explicit bit-reversal permutations between forward/inverse calls and the separate twist pass.

Each forward butterfly takes $(u, v)$ and twiddle $\psi$ with precomputed $\psi' = \lfloor \psi \cdot \beta / p_k \rfloor$ ($\beta = 2^{32}$ for 30-bit primes, or $2^{64}$ for 64-bit Goldilocks) and executes **Shoup's / Harvey's lazy modular reduction**:

$$q = \left\lfloor \frac{v \cdot \psi'}{\beta} \right\rfloor, \qquad t = (v \cdot \psi - q \cdot p_k) \in [0, 2p_k)$$
$$u' = u + t \in [0, 4p_k), \qquad v' = u + 2p_k - t \in [0, 4p_k)$$

A single conditional subtract $x \leftarrow x - 2p_k$ keeps intermediates strictly bounded inside $[0, 2p_k)$ with **zero hardware division instructions**.

### 1.4 Rescaling Between Layers (Avoiding Coefficient Explosion)

A linear ring convolution multiplies coefficient magnitudes by up to $N \cdot \|w\|_\infty$. After $D$ unscaled layers, coefficient bit-width grows as $D \cdot (\log_2 N + b_w)$, quickly exceeding $M$. We therefore insert **RNS rescaling (approximate right-shift / division by $q_{\text{scale}}$)** using either:
1. **Exact Mixed-Radix Conversion (MRC)** for small $K \le 4$: recovers centered signed value $z \in [-M/2, M/2]$ in $O(K^2)$ lane ops and shifts $\lfloor z / 2^s \rfloor$.
2. **BEHZ / RNS-CKKS Base Extension** (for higher $K$): divides out one RNS modulus $p_{K-1}$ via fast base conversion without reconstructing the full multi-precision integer:
   $$\hat{y} \leftarrow (y - [y]_{p_{K-1}}) \cdot p_{K-1}^{-1} \pmod{p_k} \quad \forall k < K-1$$

This is mathematically exact up to $\pm 1$ LSB rounding noise when $p_{K-1}$ is chosen as the scaling factor, turning deep inference into a sequence of **exact integer convolutions + controlled base-drop rescaling**.

### 1.5 Expressivity Restoration: Multi-Block Ring-Diagonals (Monarch-NTT)

A single negacyclic convolution has only $N$ free parameters, far fewer than a dense $N \times N$ matrix ($N^2$). To reach **1T parameters** with dense-like mixing rank while preserving $O(N \log N)$ compute, each linear layer applies a **sparse mixture of $B$ diagonal-modulated ring convolutions** (akin to block-butterfly / Monarch factorization over $\mathcal{R}_M$):

$$\mathcal{F}(x) = \sum_{r=1}^{R} d^{(r)}_2 \odot \Big( w^{(r)} \star \big(d^{(r)}_1 \odot x\big) \Big) \pmod M$$

Here $d_1^{(r)}, d_2^{(r)} \in \mathbb{Z}_M^N$ are learned pointwise diagonal scalings and $w^{(r)} \in \mathbb{Z}_M^N$ are ring filters. With $R = 4$–$8$ heads per layer and $E$ Mixture-of-Experts (MoE) ring banks, parameter count scales freely to $10^{12}$ while keeping per-token active NTT work $O(R \cdot N \log N)$.

### 1.6 Quantized / Modular Gradient Approximation

Finite fields $\mathbb{Z}_p$ are **not ordered** and have **zero native metric topology** — a gradient step that wraps modulo $p$ destroys the loss surface. Training therefore operates in the **centered lifted integer ring** $\mathbb{Z} \subset \mathbb{R}$ embedded safely inside $\left[-\frac{M}{4}, \frac{M}{4}\right]$:

1. **Forward pass**: Exact NTT convolution in $\prod_k \mathbb{Z}_{p_k}[x]/(x^N+1)$, with **zero wrap-around** guaranteed by choosing $M > 4 \cdot N \cdot \|a\|_\infty \|w\|_\infty$.
2. **Modular nonlinearity (Straight-Through Modular Estimator, STME)**:
   For any piecewise-linear or LUT-approximated nonlinearity $\phi$ (e.g., centered signed ReLU / clamped SiLU after MRC rescaling):
   $$\text{fwd}: y = \phi_{\mathbb{Z}}(\text{Rescale}(z)), \qquad \text{bwd}: \frac{\partial \mathcal{L}}{\partial z} \approx \left\lfloor \frac{\partial \mathcal{L}}{\partial y} \cdot \phi'_{\mathbb{Z}}(z) \right\rfloor \in \mathbb{Z}$$
3. **Exact Ring Adjoint (Backward Pass)**:
   Because $C_{\text{neg}}(w)^T = C_{\text{neg}}(\tilde{w})$ where $\tilde{w}_0 = w_0$ and $\tilde{w}_j = -w_{N-j}$ for $j \ge 1$ (conjugate / reversed polynomial in $\mathbb{Z}_p[x]/(x^N+1)$), the **backward pass uses the exact same NTT kernel** with zero transpose overhead:
   $$\frac{\partial \mathcal{L}}{\partial a} = \tilde{w} \star \frac{\partial \mathcal{L}}{\partial y} \pmod M, \qquad \frac{\partial \mathcal{L}}{\partial w} = \tilde{a} \star \frac{\partial \mathcal{L}}{\partial y} \pmod M$$
4. **Master Weight Update**: Delayed-rescaling integer **SignSGD / Lion / quantized AdamW** accumulates gradients across micro-batches in $K=4$ (116-bit) RNS with zero precision loss before a single MRC shift updates the packed INT8/INT4 inference weights.

---

## 2. Exact 1-Trillion-Parameter Physics & Scaling

### 2.1 Operator Complexity per Token ($d_{\text{model}} = N$)

Assuming weights are pre-transformed and cached in the NTT evaluation domain (1 forward NTT on activation + 1 Hadamard product + 1 inverse NTT = $N \log_2 N + N$ modular multiplications per ring filter):

| Ring Dimension $N$ | Dense GEMM ($N^2$ MACs) | NTT Negacyclic (cached $\hat{w}$) | Arithmetic Reduction Factor |
| :---: | :---: | :---: | :---: |
| `4,096` | `16.78M` MACs | `0.053M` muls | **315.1×** |
| `8,192` | `67.11M` MACs | `0.115M` muls | **585.1×** |
| `16,384` | `268.44M` MACs | `0.246M` muls | **1,092.3×** |
| `32,768` | `1,073.74M` MACs | `0.524M` muls | **2,048.0×** |

### 2.2 1T-Parameter Memory Footprint (Exact Bit Accounting)

For $P = 10^{12}$ parameters:

| Representation | Bits / Param | Total Footprint (TB) | Total Footprint (GiB) | Assessment for 1T |
| :--- | :---: | :---: | :---: | :--- |
| FP16 / BF16 | 16 | `2.000 TB` | `1,862.6 GiB` | Standard dense baseline |
| FP8 | 8 | `1.000 TB` | `931.3 GiB` | Current frontier inference |
| **INT8 (packed, lift to RNS)** | 8 | **`1.000 TB`** | **`931.3 GiB`** | **Recommended RNS-PolyNet-1T weight storage** |
| **INT4 (packed, lift to RNS)** | 4 | **`0.500 TB`** | **`465.7 GiB`** | **Ultra-compact edge/cluster storage** |
| 30-bit RNS ($K=1$ limb) | 30 | `3.750 TB` | `3,492.5 GiB` | 1.88× larger than FP16 |
| 31-bit RNS ($K=2$ limbs) | 62 | `7.750 TB` | `7,217.7 GiB` | Training/accumulator only |
| 30-bit RNS ($K=3$ limbs) | 90 | `11.250 TB` | `10,477.4 GiB` | Prohibitive for HBM weight storage |
| 30-bit RNS ($K=4$ limbs) | 120 | `15.000 TB` | `13,969.8 GiB` | Prohibitive for HBM weight storage |

*Critical design law*: Never store 1T weights natively in expanded multi-limb RNS in HBM. Store weights in **INT4 (`0.5 TB`) or INT8 (`1.0 TB`)**, broadcast them into $K$ residues inside L1/SRAM registers right before the NTT butterfly, and discard the expanded residues after the layer completes.

### 2.3 Integer ALU Energy vs. FP16 (Horowitz ISSCC 2014, 45nm Baseline)

Using textbook **Horowitz (ISSCC 2014, 45nm CMOS)** *relative* energy-per-operation ratios (explicitly **not** measured 3nm/HBM4 silicon numbers):

| Operation | Energy / Op (45nm ref.) | Ratio vs. FP16 FMA (`1.50 pJ`) | Notes |
| :--- | :---: | :---: | :--- |
| INT8 Add | `0.03 pJ` | `0.02×` | 50× cheaper than FP16 FMA |
| INT32 Add | `0.10 pJ` | `0.067×` | 15× cheaper than FP16 FMA |
| INT8 Mult | `0.20 pJ` | `0.133×` | Cheap for INT8 weight lift / scaling |
| INT32 Mult | `3.10 pJ` | `2.07×` | **More expensive** per op than FP16 Mult (`1.10 pJ`)! |
| FP16 Add | `0.40 pJ` | `0.27×` | — |
| FP16 Mult | `1.10 pJ` | `0.73×` | — |
| FP16 FMA (Mult + Add) | `1.50 pJ` | `1.00×` | Baseline dense MAC |
| 32-bit DRAM read (45nm ref.) | `~640 pJ` | `~427×` | **Memory movement dominates compute by 2–3 orders of magnitude** |

**Honest physics check**:
- A single 30-bit Montgomery modular multiply takes **2–3 INT32 multiplies + adds** ($\approx 6$–$9\text{ pJ}$ in 45nm ref.), which is **4×–6× more expensive per multiply** than a raw FP16 FMA (`1.50 pJ`).
- **RNS-NTT only wins on total energy because of algorithmic sparsity** ($315\times$–$2{,}048\times$ fewer multiplies at $N \in [4096, 32768]$):
  $$\text{Net Compute Energy Ratio at } N=16384 \;\approx\; \frac{1{,}092\times \text{ fewer muls}}{K=3 \text{ limbs} \times 5\times \text{ per-mul energy}} \;\approx\; \mathbf{72.8\times \text{ lower ALU energy}}$$
- However, because DRAM access (~640 pJ/32b ref.) dwarfs ALU energy, **real-world wall-power savings depend overwhelmingly on cutting HBM weight reads (INT4/INT8 packed weights + MoE sparsity + SRAM fusion)** rather than ALU physics alone.

### 2.4 Zero-Drift Long-Context State

For recurrent / state-space sequence mixing of context length $T$:

$$h_t = a \star h_{t-1} + b \star x_t \pmod M$$

- In IEEE-754 FP16/BF16, repeated recurrence accumulates rounding drift, subnormal underflow, and **non-associativity** ($(x + y) + z \ne x + (y + z)$), causing different batch sizes or distributed tensor-parallel shard orders to diverge after thousands of tokens.
- In $\mathcal{R}_M$, integer ring addition and multiplication are **strictly associative, commutative, and distributive**. State replay across $T = 10^6+$ tokens is **100% bit-exact and deterministic** across heterogeneous CPU/GPU/ASIC shards.

---

## 3. Mapping to DoshLang-SNC / SNlang

### 3.1 Audit of Current `ntt_conv_i64` Baseline

Direct inspection of the repository reveals four bottlenecks in the current runtime implementation:
- `compiler/runtime.c:13224-13245` (`sn_ntt_conv_i64`): calls `malloc()` and `free()` twice per convolution (`fa`, `fb` of size `n * 8` bytes).
- `compiler/runtime.c:13190-13222` (`sn_ntt_transform`): executes **128-bit integer modulo (`((__int128)a * b) % p`)** on *every* butterfly and twiddle update — triggering slow hardware `idiv` / `__modti3` calls inside the inner loop.
- `compiler/runtime.c:13200-13201`: recomputes `sn_ntt_mod_pow(...)` at every stage instead of reading precomputed twiddle tables.
- `compiler/runtime.c:13224`: implements **cyclic** convolution ($x^N - 1$), not **negacyclic** convolution ($x^N + 1$).
- `packages/linalg/linalg.sn:864-895` (`ntt_conv_mod`): allocates `fa`/`fb` via `region { ptr fa = lane_alloc(0, n * 8) }`, then passes them to `sn_ntt_conv_i64` which *still* copies them into fresh `malloc` buffers and back.

### 3.2 Proposed SNlang Runtime Upgrade (Zero-Alloc `region` + Montgomery/Harvey)

1. **Precomputed Twiddle Plan in `region`**:
   Allocate a reusable scratch & twiddle arena once per ring dimension $(N, p_k)$ using `lane_alloc(0, ...)`:
   - `twiddle_fwd[N]`, `twiddle_fwd_shoup[N]` (Shoup quotients $\lfloor \psi^j \cdot 2^{32} / p_k \rfloor$ or Montgomery form $\psi^j R \bmod p_k$).
   - `twiddle_inv[N]`, `twiddle_inv_shoup[N]`, `n_inv_mont`.
   - `scratch_a[N]`, `scratch_b[N]` (zero `malloc`/`free` in the hot path).
2. **In-Place Montgomery / Harvey Reduction**:
   Replace `((__int128)x * w) % p` with a branchless 64-bit Montgomery `REDC` (for $p_k < 2^{31}$ or Goldilocks Solinas folding $2^{64} \equiv 2^{32} - 1 \pmod{p_{\text{G}}}$):
   ```c
   // Montgomery reduction for 30/31-bit prime p, R = 2^32, p_inv = -p^{-1} mod R
   static inline uint32_t mont_redc(uint64_t t, uint32_t p, uint32_t p_inv) {
       uint32_t m = (uint32_t)t * p_inv;
       uint32_t u = (uint32_t)((t + (uint64_t)m * p) >> 32);
       return u >= p ? u - p : u;
   }
   ```
   This eliminates 100% of hardware division instructions in the inner butterfly loop.
3. **Deterministic Multi-Modulus Orchestration via `wave { }`**:
   Per `SNLANG_SPEC.md` §27, `wave { }` enforces `E0812` purity (no I/O, no locks, no nested waves) and `E-R1` quiescent capture, folding staged `contrib(cell, ...)` payloads via the **J2 batched canonical fold** (`sn_wave_new` / `sn_wave_capture` / `sn_wave_join`) into a Tier-L semilattice cell (`lcell`). Because CRT reconstruction $x \equiv \sum_{k=0}^{K-1} y^{(k)} M_k \gamma_k \pmod M$ is **associative and commutative**, each RNS modulus lane $k$ is naturally structured as a pure wave contribution:
   ```sn
   // Illustrative SNlang surface (zero-alloc region + wave across RNS moduli)
   region {
       ptr a_buf  = lane_alloc(0, n * 8)
       ptr w_buf  = lane_alloc(0, n * 8)
       ptr tw_buf = lane_alloc(0, n * 16) // precomputed Montgomery twiddles

       // Each RNS modulus lane k is pure and carry-free
       wave {
           int lane_idx = read_W(active_lane)
           // Future intrinsic: zero-alloc negacyclic Montgomery NTT
           ntt_negacyclic_mont_i64(a_buf, w_buf, tw_buf, n, p_k, p_inv_k)
           contrib(crt_acc, lane_partial_residue, lane_idx)
       }
       // J(W) canonical fold completed here: schedule-independent CRT combine
       int combined = read_J(crt_acc)
   }
   ```
   **Honest boundary (`SNLANG_SPEC.md` §27, slice-1)**: Today in DoshLang-SNC, `wave { }` runs its body **once, single-tile**; parallel spawn-per-tile dispatch across RNS moduli is the future surface the API is shaped for. Even in slice-1, the purity and quiescent-capture checker (`E0812`, `E-R1`) statically certifies that the multi-modulus reduction has zero data races or order-dependent rounding before parallel dispatch lands.

---

## 4. Honest Weak Spots & Failure Modes for Wave-2 Critics

1. **Non-monotonic wrap-around / catastrophic modular aliasing**:
   If a single activation or gradient sum exceeds $\pm \frac{M-1}{2}$ by even `+1`, it wraps discontinuously to the opposite sign extreme ($\mp \frac{M-1}{2}$). A single undetected overflow destroys the entire token representation. Critics should stress-test overflow margins and dynamic range scaling under adversarial input distributions.
2. **Nonlinearities destroy pure RNS carry-free independence**:
   Softmax, SiLU, GELU, RMSNorm, and LayerNorm require **order comparisons, exponentials, or square roots**, none of which exist natively in $\mathbb{Z}_{p_k}$. Every nonlinearity forces a **full CRT/MRC synchronization barrier** across all $K$ lanes (breaking lane parallelism) and either a piecewise integer LUT approximation (reintroducing approximation drift!) or floating-point fallback (undermining the "zero-FP" purity claim).
3. **Division / modulo latency vs. native FP16 Tensor Cores**:
   The current `sn_ntt_transform` uses `__int128 % p` (tens of cycles per op). Even after upgrading to Montgomery/Harvey reduction, modular butterflies require ~3–5× more integer ops than a single fused FP16/BF16 FMA on modern systolic arrays / Tensor Cores that deliver multi-PFLOPS natively. Without dedicated modular NTT silicon or SRAM-fused AVX-512 IFMA / Goldilocks SIMD kernels, wall-clock throughput per watt can lose to FP16/FP8 dense/FlashAttention baselines.
4. **HBM weight bloat if weights are stored in RNS form**:
   Storing $K=3$–$4$ 30-bit limbs per parameter costs **11.25–15.0 TB** for 1T parameters (5.6×–7.5× larger than FP16). Critics should scrutinize the extra register/ALU overhead of **on-the-fly INT4/INT8 → RNS lifting** inside the critical path.
5. **Gradient differentiability & optimization dynamics**:
   Because $\mathbb{Z}_p$ has no order topology, backpropagation *cannot* differentiate natively through modular wrap-around. Training must lift back to $\mathbb{Z} \subset \mathbb{R}$ using Straight-Through Modular Estimators (STME) and careful fixed-point rescaling — making it functionally **exact fixed-point integer training accelerated by RNS-NTT**, not a true finite-field learning theory.
6. **Low-rank / structured expressivity bias of ring convolutions**:
   A single negacyclic convolution matrix $C_{\text{neg}}(w)$ has only $N$ degrees of freedom (compared to $N^2$ for dense GEMM). Matching Transformer semantic expressivity requires stacking Monarch/diagonal-modulated mixtures ($R$ heads + MoE routing), which erodes the headline 315×–2,048× speedup factor by $\frac{1}{R}$ and increases activation checkpoint memory.

---

## 5. Falsification Criteria & Wave-2 Verification Plan

1. **Kernel Speedup Gate (in DoshLang-SNC)**: Upgrade a standalone benchmark copy of `ntt_conv_i64` to zero-alloc `region` + Montgomery reduction (`p0=998244353`). Measure cycles/element vs. current `sn_ntt_conv_i64` for $N \in \{1024, 4096, 16384\}$. **Falsify if** speedup over `__int128 % p` is $< 3\times$ on x86_64.
2. **Long-Context Zero-Drift Test**: Run a $T = 100{,}000$-step linear ring recurrence in both `f32`/`f64` and $K=3$ RNS-NTT with random shard reordering. Verify $0$-bit discrepancy in RNS vs. accumulated relative drift in FP.
3. **Training Convergence Gate**: Train a small ($N=512$, $L=4$) RNS-PolyNet with INT8 weights + STME + conjugate-ring adjoint on synthetic algorithmic sequence tasks (copying, associative recall, modular addition). **Falsify if** perplexity or convergence steps degrade $> 15\%$ relative to an FP16 parameter-matched Monarch-conv baseline.

---

## References & Verified Sources

- **DoshLang-SNC codebase**:
  - `compiler/runtime.c:13178-13245` (`sn_ntt_mod_pow`, `sn_ntt_transform`, `sn_ntt_conv_i64`)
  - `packages/linalg/linalg.sn:864-895` (`ntt_conv_mod` using `region` / `lane_alloc`)
  - `SNLANG_SPEC.md` §27 (`wave { }`, `E0812` purity, `E-R1` quiescent capture, J2 batched canonical fold, slice-1 boundary)
- **Foundational literature**:
  - Harvey, D. (2014). *Faster arithmetic for number-theoretic transforms*. Journal of Symbolic Computation, 60, 113–119.
  - Bajard, J.-C., Eynard, J., Hasan, M. A., & Zucca, V. (2016). *A full RNS variant of FV like somewhat homomorphic encryption schemes* (BEHZ base extension). SAC 2016.
  - Horowitz, M. (2014). *Computing's energy problem (and what we can do about it)*. IEEE ISSCC 2014 (45nm relative ALU/DRAM energy baseline).
