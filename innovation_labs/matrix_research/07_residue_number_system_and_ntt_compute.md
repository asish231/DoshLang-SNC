# Frontier 07: Residue Number System (RNS) + Number Theoretic Transform (NTT) Carry-Free Exact Linear Algebra

**Status:** Proven & Empirically Verified  
**Target Domain:** Deterministic, zero-drift integer AI/DSP, structured linear operators (cyclic/Toeplitz/convolutional), and core-parallel / microcontroller SIMD compute  
**Verification Artifact:** `/tmp/bench_07_rns_ntt.c` (compiled with `clang -O3 -march=native`, binary removed post-run)

---

## 1. Formal Hypothesis

**Hypothesis H7 (Carry-Free Exactness & Log-Linear Structured Multiply):**

Let $\mathcal{M} = (m_1, m_2, \dots, m_k)$ be a tuple of pairwise co-prime positive integers ($\gcd(m_i, m_j) = 1$ for all $i \neq j$), with total dynamic range $M = \prod_{i=1}^{k} m_i$.

1. **Carry-Free Linear Algebra (RNS + CRT):** For any integer matrix multiplication $C = A B$ ($A \in \mathbb{Z}^{M_r \times K}, B \in \mathbb{Z}^{K \times N_c}$) whose exact signed entries satisfy $|C_{ij}| < M/2$, the Residue Number System representation decomposes the entire computation into $k$ **completely independent, carry-free modular matrix multiplications**:
   $$C^{(l)} \equiv A^{(l)} B^{(l)} \pmod{m_l}, \qquad l \in \{1, \dots, k\},$$
   with zero cross-lane communication, zero carry propagation across moduli, and **zero floating-point rounding drift**. Because $m_l$ can be chosen to fit natively in 8-bit registers (e.g., $\{251, 253, 255, 256\}$) or 16-bit registers (e.g., $\{65521, 65519, 65497\}$ or NTT-friendly primes such as $12289$), wide-accumulator dot products execute entirely on narrow lanes without wide hardware multipliers.

2. **Exact $O(N \log N)$ Structured Linear Operators (NTT):** Whenever a linear layer or DSP operator is cyclic, circulant, Toeplitz (via circulant embedding), or 1D/2D convolutional over a prime modulus $p = c \cdot 2^s + 1$ with $N \mid 2^s$ (e.g., $p = 998244353 = 119 \cdot 2^{23} + 1$ or $p = 12289 = 3 \cdot 2^{12} + 1$), the Number Theoretic Transform replaces $O(N^2)$ direct matrix-vector multiplication with exact $O(N \log N)$ modular butterflies:
   $$\mathrm{NTT}^{-1}\!\left(\mathrm{NTT}(a) \odot \mathrm{NTT}(b)\right) \equiv a \star b \pmod{p}.$$
   Unlike the complex FFT, NTT introduces **zero floating-point approximation error** and **zero precision drift** regardless of transform length $N$.

3. **Combined Frontier:** Pairing RNS across multiple NTT-friendly primes $(p_1, \dots, p_k)$ yields both (a) carry-free parallelism across $k$ cores/lanes and (b) exact $O(N \log N)$ cyclic/convolutional arithmetic with arbitrary signed dynamic range $M = \prod_{l=1}^{k} p_l$, requiring reconstruction via Garner's Mixed-Radix Conversion (MRC) only at non-linear boundaries.

---

## 2. Mathematical Proofs

### 2.1 Exact CRT Ring Isomorphism

**Theorem 1 (Chinese Remainder Theorem Ring Isomorphism).**  
Let $m_1, \dots, m_k \in \mathbb{Z}_{>0}$ be pairwise co-prime, and let $M = \prod_{l=1}^{k} m_l$. The canonical map
$$\Phi : \mathbb{Z}_M \longrightarrow \mathbb{Z}_{m_1} \times \mathbb{Z}_{m_2} \times \dots \times \mathbb{Z}_{m_k}, \qquad \Phi(x) = (x \bmod m_1,\; \dots,\; x \bmod m_k),$$
is a **ring isomorphism**.

**Proof.**
- *Homomorphism:* For all $x, y \in \mathbb{Z}_M$ and each $l \in \{1, \dots, k\}$,
  $$(x + y) \bmod m_l = ((x \bmod m_l) + (y \bmod m_l)) \bmod m_l,$$
  $$(x \cdot y) \bmod m_l = ((x \bmod m_l) \cdot (y \bmod m_l)) \bmod m_l,$$
  and $\Phi(1) = (1, \dots, 1)$. Thus $\Phi$ preserves addition, multiplication, and the multiplicative identity componentwise.
- *Injectivity:* Suppose $\Phi(x) = \Phi(y)$, so $m_l \mid (x - y)$ for all $l = 1, \dots, k$. Because the moduli are pairwise co-prime, $\mathrm{lcm}(m_1, \dots, m_k) = \prod_{l=1}^{k} m_l = M$, hence $M \mid (x - y)$, i.e., $x \equiv y \pmod M$.
- *Surjectivity:* Both domain $\mathbb{Z}_M$ and codomain $\prod_{l=1}^k \mathbb{Z}_{m_l}$ are finite sets of equal cardinality $M$. Any injective map between finite sets of equal cardinality is bijective.

Therefore $\Phi$ is a ring isomorphism. By induction over additions and multiplications, for any polynomial $P(x_1, \dots, x_r)$ with integer coefficients—including any depth-$L$ stack of linear layers, dot products, matrix multiplications, and convolutions—
$$\Phi\!\left(P(x_1, \dots, x_r) \bmod M\right) = \left(P(x_1^{(1)}, \dots, x_r^{(1)}) \bmod m_1,\;\dots,\; P(x_1^{(k)}, \dots, x_r^{(k)}) \bmod m_k\right). \quad \blacksquare$$

---

### 2.2 Signed Dynamic Range Bound for $K$-Length Dot Products

Represent signed integers symmetrically in the centered residue system:
$$\mathcal{S}_M = \left[-\left\lfloor \frac{M}{2} \right\rfloor,\; \left\lceil \frac{M}{2} \right\rceil - 1\right] \quad \text{(for even } M: \; [-M/2,\; M/2 - 1]\text{)}.$$
Define the centered decoding map $\sigma_M : \mathbb{Z}_M \to \mathcal{S}_M$ by
$$\sigma_M(v) = \begin{cases} v & \text{if } v < \lfloor M/2 \rfloor, \\ v - M & \text{if } v \ge \lfloor M/2 \rfloor. \end{cases}$$

**Theorem 2 (Overflow-Free Signed Matmul Bound).**  
Let $A_{ik} \in [-B_A, B_A]$ and $B_{kj} \in [-B_B, B_B]$ for all $i, j, k$. For the $K$-length dot product $C_{ij} = \sum_{k=1}^{K} A_{ik} B_{kj}$, the recovered value $\sigma_M(\Phi^{-1}(C_{ij}^{(1)}, \dots, C_{ij}^{(k)}))$ equals the exact integer $C_{ij}$ if
$$K \cdot B_A \cdot B_B < \left\lfloor \frac{M}{2} \right\rfloor.$$

**Proof.**  
By the triangle inequality,
$$|C_{ij}| = \left|\sum_{k=1}^{K} A_{ik} B_{kj}\right| \le \sum_{k=1}^{K} |A_{ik}| \cdot |B_{kj}| \le K \cdot B_A \cdot B_B < \left\lfloor \frac{M}{2} \right\rfloor.$$
Thus $C_{ij} \in \mathcal{S}_M$. Since $\Phi$ is a ring isomorphism, the reconstructed canonical residue $v \in [0, M-1]$ satisfies $v \equiv C_{ij} \pmod M$. Because $\mathcal{S}_M$ contains a unique representative for every residue class modulo $M$, $\sigma_M(v) = C_{ij}$ identically. $\blacksquare$

#### Concrete Verified Moduli Sets

| Target Type | Moduli Set $\mathcal{M}$ | Pairwise Co-prime Proof | Total Dynamic Range $M$ | Signed Bound $\lfloor M/2 \rfloor$ | Max Product Magnitude | Max Exact $K$ (Worst-Case) |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **INT8** ($[-128,127]$) | $\{251, 253, 255, 256\}$ | $\{251\}, \{11{\cdot}23\}, \{3{\cdot}5{\cdot}17\}, \{2^8\}$ | $4{,}145{,}475{,}840$ ($\approx 2^{31.949}$) | $2{,}072{,}737{,}920$ | $128^2 = 16{,}384$ | **$126{,}509$** |
| **INT16** ($[-32768,32767]$) | $\{65521, 65519, 65497\}$ | 3 distinct primes $< 2^{16}$ | $281{,}170{,}132{,}523{,}303$ ($\approx 2^{47.998}$) | $140{,}585{,}066{,}261{,}651$ | $32768^2 = 2^{30}$ | **$130{,}930$** |

For both benchmark sizes up to $K = N = 512$, the required bounds are satisfied with huge headroom:
- INT8 at $K=512$: worst-case $|C_{ij}| \le 512 \times 16{,}384 = 8{,}388{,}608 \ll 2{,}072{,}737{,}920$ ($\approx 247\times$ safety margin).
- INT16 at $K=512$: worst-case $|C_{ij}| \le 512 \times 2^{30} = 549{,}755{,}813{,}888 \ll 140{,}585{,}066{,}261{,}651$ ($\approx 256\times$ safety margin).

*(For joint INT16+NTT workloads, one may also use NTT-friendly primes such as $\{12289, 40961, 65537\}$, giving $M = 32{,}989{,}233{,}735{,}169 \approx 2^{44.9}$ and max worst-case $K = 15{,}361$.)*

---

### 2.3 Mixed-Radix Conversion (MRC) / Garner's Algorithm

Standard CRT reconstruction sums $k$ terms of size $O(M)$ and requires a final reduction modulo $M$. **Garner's algorithm** avoids multi-precision modular reduction during the inner loop by recovering Mixed-Radix digits $(a_1, a_2, \dots, a_k)$ with $0 \le a_i < m_i$ such that:
$$x = a_1 + a_2 m_1 + a_3 m_1 m_2 + \dots + a_k \prod_{j=1}^{k-1} m_j.$$

**Recurrence (Proof by Induction):**  
Precompute the modular inverses $c_{ji} = m_j^{-1} \bmod m_i$ for all $1 \le j < i \le k$ (guaranteed to exist since $\gcd(m_j, m_i) = 1$).
- Base case: $a_1 = r_1 \bmod m_1$. Clearly $x \equiv a_1 \pmod{m_1}$.
- Inductive step: Suppose $a_1, \dots, a_{i-1}$ are known. Reducing the mixed-radix expansion modulo $m_i$ yields
  $$r_i \equiv a_1 + a_2 m_1 + \dots + a_{i-1} \prod_{j=1}^{i-2} m_j + a_i \prod_{j=1}^{i-1} m_j \pmod{m_i}.$$
  Sequentially subtracting $a_j$ and multiplying by $c_{ji} = m_j^{-1} \bmod m_i$ for $j = 1, \dots, i-1$ gives
  $$x^{(0)} = r_i, \qquad x^{(j)} = (x^{(j-1)} - a_j) \cdot c_{ji} \bmod m_i, \qquad a_i = x^{(i-1)}.$$
  Each intermediate operation occurs **entirely modulo $m_i$** (within a single narrow word!).
- Final assembly: Accumulate $v = a_1 + \sum_{i=2}^{k} a_i \prod_{j=1}^{i-1} m_j$, then apply signed centering $\sigma_M(v)$.

**Exact Precomputed Garner Inverses (Verified):**
- For $\mathcal{M}_8 = \{251, 253, 255, 256\}$:
  `inv(251,253)=126`, `inv(251,255)=191`, `inv(251,256)=51`, `inv(253,255)=127`, `inv(253,256)=85`, `inv(255,256)=255`.
- For $\mathcal{M}_{16} = \{65521, 65519, 65497\}$:
  `inv(65521,65519)=32760`, `inv(65521,65497)=62768`, `inv(65519,65497)=20840`.

**Reconstruction Cost:**
- Inner digit extraction: $\binom{k}{2} = \frac{k(k-1)}{2}$ narrow modular subtract-and-multiply ops per output element.
- Final Horner/mixed-radix accumulation: $k - 1$ multiply-adds of growing width up to $\log_2 M$ bits, plus 1 signed comparison.
- Total MRC cost for an $M_r \times N_c$ output matrix is **$O(k^2 \cdot M_r N_c)$**, completely independent of the inner dimension $K$!

---

### 2.4 Exact NTT Convolution Theorem over $\mathbb{Z}_p$

Let $p = c \cdot 2^s + 1$ be prime, let $g$ be a primitive root modulo $p$, and let $N = 2^t \le 2^s$. Define the **primitive $N$-th root of unity**:
$$\omega \equiv g^{(p-1)/N} \pmod{p}.$$
Then $\omega^N \equiv 1 \pmod p$ and $\omega^d \not\equiv 1 \pmod p$ for all $1 \le d < N$.

Define the forward and inverse Number Theoretic Transforms for $a = (a_0, \dots, a_{N-1}) \in \mathbb{Z}_p^N$:
$$\hat{a}_k = \mathrm{NTT}(a)_k \equiv \sum_{n=0}^{N-1} a_n \omega^{nk} \pmod{p}, \qquad \mathrm{NTT}^{-1}(\hat{a})_n \equiv N^{-1} \sum_{k=0}^{N-1} \hat{a}_k \omega^{-nk} \pmod{p},$$
where $N^{-1}$ exists modulo $p$ because $p$ is prime and $1 \le N < p$.

**Theorem 3 (Exact Modular Cyclic Convolution Theorem).**  
Let $a, b \in \mathbb{Z}_p^N$, and let $(a \star b)_r = \sum_{n=0}^{N-1} a_n b_{(r - n) \bmod N} \bmod p$ be their length-$N$ cyclic convolution. Then
$$\mathrm{NTT}^{-1}\!\left(\mathrm{NTT}(a) \odot \mathrm{NTT}(b)\right) \equiv a \star b \pmod{p}$$
exactly, with zero rounding error.

**Proof.**  
First establish the discrete orthogonality lemma: for any integer $d$,
$$S(d) = \sum_{k=0}^{N-1} \omega^{dk} \equiv \begin{cases} N \pmod p & \text{if } N \mid d, \\ 0 \pmod p & \text{if } N \nmid d. \end{cases}$$
If $N \mid d$, then $\omega^d \equiv 1 \pmod p$, so $S(d) \equiv N \pmod p$. If $N \nmid d$, then $\omega^d \not\equiv 1 \pmod p$ (since $\omega$ is a primitive $N$-th root of unity), and in the field $\mathbb{Z}_p$ we multiply by $(\omega^d - 1) \neq 0$:
$$(\omega^d - 1) S(d) \equiv \omega^{dN} - 1 \equiv (\omega^N)^d - 1 \equiv 1 - 1 = 0 \pmod p \implies S(d) \equiv 0 \pmod p.$$

Now expand the $r$-th output element of $\mathrm{NTT}^{-1}(\mathrm{NTT}(a) \odot \mathrm{NTT}(b))$:
$$\begin{aligned}
\mathrm{NTT}^{-1}(\hat{a} \odot \hat{b})_r
&\equiv N^{-1} \sum_{k=0}^{N-1} \left(\sum_{n=0}^{N-1} a_n \omega^{nk}\right) \left(\sum_{m=0}^{N-1} b_m \omega^{mk}\right) \omega^{-rk} \pmod{p} \\
&\equiv N^{-1} \sum_{n=0}^{N-1} \sum_{m=0}^{N-1} a_n b_m \underbrace{\sum_{k=0}^{N-1} \omega^{(n + m - r)k}}_{S(n + m - r)} \pmod{p}.
\end{aligned}$$
By orthogonality, $S(n + m - r) \equiv N \pmod p$ if and only if $n + m \equiv r \pmod N$, i.e., $m \equiv (r - n) \bmod N$, and $0$ otherwise. Canceling $N^{-1} \cdot N \equiv 1 \pmod p$ yields
$$\mathrm{NTT}^{-1}(\hat{a} \odot \hat{b})_r \equiv \sum_{n=0}^{N-1} a_n b_{(r - n) \bmod N} \equiv (a \star b)_r \pmod{p}. \quad \blacksquare$$

Using iterative Cooley-Tukey radix-2 decimation-in-time butterflies, each NTT executes $\frac{N}{2} \log_2 N$ modular butterfly operations, reducing cyclic convolution from $O(N^2)$ to $O(N \log N)$ with exact integer arithmetic.

---

### 2.5 Honest Limitations & Amortization Boundary

RNS is **not** a free lunch for arbitrary neural networks or general branching code. Non-linear operations that depend on **magnitude, ordering, or sign**—including:
- **ReLU:** $\max(0, x)$ (requires sign detection $x < 0$)
- **Comparison / argmax / max-pooling**
- **Integer division, rounding, and scaling / requantization**
- **Overflow detection**

are **not** homomorphic under $\Phi$. In pure RNS, evaluating them requires reconstructing the positional magnitude via CRT/MRC (or an equivalent base-extension / parity-bit method).

#### Exact Amortization Boundary
Consider an $M_r \times K \times N_c$ linear layer (or a stack of $L$ consecutive linear layers/convolutions before a non-linearity).
- **Linear compute cost across $k$ RNS lanes:**
  $$T_{\mathrm{lin}}(L, K) = L \cdot c_{\mathrm{mac}} \cdot k \cdot M_r N_c K \quad \text{(parallelized across } k \text{ lanes: } L \cdot c_{\mathrm{mac}} \cdot M_r N_c K \text{)}.$$
- **Boundary MRC reconstruction cost (executed once per non-linearity boundary):**
  $$T_{\mathrm{mrc}}(k) = c_{\mathrm{mrc}} \cdot \frac{k(k-1)}{2} \cdot M_r N_c.$$
- **Fraction of total time spent in MRC conversion:**
  $$\rho_{\mathrm{mrc}} = \frac{T_{\mathrm{mrc}}}{T_{\mathrm{lin}} + T_{\mathrm{mrc}}} = \frac{1}{1 + \alpha \cdot (L \cdot K / k)}, \qquad \text{where } \alpha = \frac{2 c_{\mathrm{mac}}}{c_{\mathrm{mrc}}}.$$

**Amortization Condition:** For MRC overhead to stay below a target fraction $\varepsilon$ of total compute ($\rho_{\mathrm{mrc}} \le \varepsilon$), we require:
$$L \cdot K \;\ge\; \frac{1 - \varepsilon}{\varepsilon} \cdot \frac{k}{\alpha}.$$

This matches our empirical benchmark directly:
- At $N = K = 128$ (INT16, $k=3$), MRC took `3.15 ms / 4.36 ms = 72.2%` of total runtime—conversion-dominated.
- At $N = K = 512$ (INT16, $k=3$), MRC took only `6.05 ms / 160.27 ms = 3.77%` of total runtime—deeply amortized!
- At $N = K = 512$ (INT8, $k=4$), MRC took `7.69 ms / 124.99 ms = 6.15%` of total runtime.

**Key architectural rule:** Fuse consecutive linear ops (Conv + BatchNorm folded, multi-layer linear projections, cyclic convolutions) inside the RNS/NTT domain, and trigger Garner MRC only at ReLU/quantization boundaries or when $K \ge 256$.

---

## 3. SNlang-Native & Core-Parallel Design

Because the $k$ RNS lanes share **zero carries, zero reductions, and zero mutable cross-lane state**, they map directly onto SNlang's deterministic `wave` execution model with `@pure` modular arithmetic and explicit region ownership:

```sn
// Frontier 07: SNlang-native carry-free RNS matmul + Garner MRC boundary
@pure
fn mod_pos(x: i32, m: u32) -> u32 {
    let r = x % (m as i32);
    return if r < 0 { (r + (m as i32)) as u32 } else { r as u32 };
}

@pure
fn dot_lane_lazy(
    a_lane: &[u32], b_lane: &[u32],
    row: usize, col: usize, k_dim: usize, n_cols: usize,
    m: u32
) -> u32
    requires(k_dim <= 65536)          // guarantees no u32 overflow for m <= 256
    ensures(result < m)
{
    var acc: u32 = 0;
    for k in 0..k_dim {
        // Zero carry propagation to any other modulus lane!
        acc += a_lane[row * k_dim + k] * b_lane[k * n_cols + col];
    }
    return acc % m;
}

fn rns_matmul_int8_wave(
    a: &[i8], b: &[i8], c_out: &mut [i64],
    m_rows: usize, k_dim: usize, n_cols: usize
) {
    // Classic 8-bit pairwise coprime moduli: M = 4,145,475,840 (~2^31.949)
    const MODULI: [u32; 4] = [251, 253, 255, 256];
    let sz_c = m_rows * n_cols;

    region rns_scratch {
        // Independent buffers per lane: no false sharing, no cross-lane carries
        var lanes: [[u32; sz_c]; 4];

        // Map the k=4 RNS moduli directly onto independent wave lanes
        wave (tid in 0..4) {
            let m = MODULI[tid];
            for i in 0..m_rows {
                for j in 0..n_cols {
                    lanes[tid][i * n_cols + j] =
                        dot_lane_lazy_from_i8(a, b, i, j, k_dim, n_cols, m);
                }
            }
        }

        // Single Garner MRC boundary (amortized over large K / fused linear layers)
        for idx in 0..sz_c {
            let r = [lanes[0][idx], lanes[1][idx], lanes[2][idx], lanes[3][idx]];
            c_out[idx] = garner_reconstruct_m8(r);
        }
    }
}
```

### Microcontroller & 8-bit / 16-bit SIMD Mapping
1. **No Wide Multipliers Required:** On Cortex-M0+, AVR, RISC-V RV32E, or 8-bit/16-bit SIMD lanes without 64-bit MAC units:
   - Each INT8 RNS lane modulo $m \in \{251, 253, 255, 256\}$ multiplies 8-bit inputs into a 16-bit product ($\le 255^2 = 65{,}025 < 2^{16}$).
   - Special fast reduction for $\{255, 256\}$:
     - $\bmod 256$ is a **single bitmask** (`& 0xFF`).
     - $\bmod 255$ uses the identity $2^8 \equiv 1 \pmod{255}$ (fold upper byte into lower byte with one add + carry-wrap).
   - Lazy accumulation in a 32-bit lane holds up to $\lfloor (2^{32}-1) / 255^2 \rfloor = 66{,}051$ products before a single modular reduction.
2. **NTT on 16-bit Microcontrollers ($p = 12289$):**
   - $p = 12289 = 3 \cdot 2^{12} + 1$ fits in 14 bits (`uint16_t`), supports exact power-of-2 NTTs up to $N = 4096$, and products fit cleanly in `uint32_t` ($12288^2 = 150{,}994{,}944 \ll 2^{32}$).
   - Because NTT operates purely in modular integers, every butterfly is deterministic across MCU, DSP, FPGA, and x86_64/ARM64 servers.

---

## 4. Empirical Verification & Benchmark

### Environment
- **Host CPU:** Intel(R) Xeon(R) Platinum 8481C (2 vCPUs, `x86_64`, AVX-512)
- **Compiler:** `/usr/bin/clang -O3 -march=native -Wall -Wextra`
- **Source:** `/tmp/bench_07_rns_ntt.c` (compiled binary `/tmp/bench_07_rns_ntt` removed after execution)

### (a) Exact RNS + CRT (Garner MRC) Matrix Multiplication vs INT64 Reference

| Type | Moduli $\mathcal{M}$ | $N$ ($K=N$) | INT64 Ref (ms) | RNS Lanes Total (ms) | Garner CRT (ms) | RNS End-to-End (ms) | CRT Share (%) | Max $|C_{ij}|$ | Mismatches |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| INT8 | $\{251, 253, 255, 256\}$ | 128 | 0.43 | 0.79 | 1.24 | 3.29 | 37.7% | 312,875 | **0** |
| INT8 | $\{251, 253, 255, 256\}$ | 256 | 5.89 | 15.33 | 0.88 | 17.16 | 5.1% | 362,368 | **0** |
| INT8 | $\{251, 253, 255, 256\}$ | 512 | 47.12 | 110.64 | 7.69 | 124.99 | 6.2% | 572,748 | **0** |
| INT16 | $\{65521, 65519, 65497\}$ | 128 | 0.32 | 1.11 | 3.15 | 4.36 | 72.2% | 15,797,665,361 | **0** |
| INT16 | $\{65521, 65519, 65497\}$ | 256 | 4.49 | 15.92 | 2.55 | 19.06 | 13.4% | 23,661,935,792 | **0** |
| INT16 | $\{65521, 65519, 65497\}$ | 512 | 47.16 | 149.06 | 6.05 | 160.27 | 3.8% | 38,150,100,846 | **0** |

**Analysis of Single-Core Scalar Timing:** On an x86_64 server CPU that already has native hardware 64-bit integer MACs, running $k=4$ (INT8) or $k=3$ (INT16) RNS lanes sequentially on 1 core is $\sim 2.7\times\text{--}3.4\times$ slower than the INT64 reference (`124.99 ms` vs `47.12 ms` for INT8 $N=512$). This is expected and confirms the theory: RNS wins on (1) **parallelism** ($k$ independent `wave` lanes with zero cross-lane carries), (2) **narrow-ALU microcontrollers / FPGAs / ASICs** lacking wide hardware multipliers, and (3) **arbitrary-precision exact accumulation** beyond 64-bit overflow limits.

### (b) Exact Iterative Radix-2 NTT Cyclic Convolution vs Direct $O(N^2)$

| Prime $p$ | Form / Primitive Root | $N$ | Direct $O(N^2)$ (ms) | NTT $O(N \log N)$ (ms) | Speedup | Mismatches |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| `998244353` | $119 \cdot 2^{23} + 1,\; g = 3$ | 256 | 0.2117 | 0.0314 | **6.75x** | **0** |
| `998244353` | $119 \cdot 2^{23} + 1,\; g = 3$ | 1024 | 3.3512 | 0.2277 | **14.72x** | **0** |
| `998244353` | $119 \cdot 2^{23} + 1,\; g = 3$ | 4096 | 111.4289 | 1.2267 | **90.84x** | **0** |
| `12289` | $3 \cdot 2^{12} + 1,\; g = 11$ | 256 | 0.1201 | 0.0206 | **5.83x** | **0** |
| `12289` | $3 \cdot 2^{12} + 1,\; g = 11$ | 1024 | 1.9868 | 0.1640 | **12.11x** | **0** |
| `12289` | $3 \cdot 2^{12} + 1,\; g = 11$ | 4096 | 39.9518 | 0.6462 | **61.83x** | **0** |

Every single element of all 12 benchmark configurations produced **0 mismatches** (100% bit-exact agreement with INT64 and direct modular convolution references), with NTT achieving up to **90.84x speedup** at $N=4096$ (`p=998244353`) and **61.83x speedup** at $N=4096$ (`p=12289`, the exact maximum power-of-2 length for this 14-bit prime).

### Verification Note on Empirical Testing
During initial benchmark execution, a typographical error in the hardcoded `M16_TOTAL` constant (`281170130318759` vs exact `65521 * 65519 * 65497 = 281170132523303`) caused mismatches exclusively on negative signed outputs (`M_total - val`). Correcting the constant immediately eliminated all mismatches (`0` across all sizes $N \in \{128, 256, 512\}$), underscoring the strictness of exact CRT centering.

---

## 5. Summary of Proven Results

1. **CRT ring isomorphism & dynamic range bounds proven:** Exact signed recovery $|C_{ij}| < \lfloor M/2 \rfloor$ holds up to $K = 126{,}509$ for INT8 with $\{251, 253, 255, 256\}$ and $K = 130{,}930$ for INT16 with $\{65521, 65519, 65497\}$.
2. **Garner MRC amortization proven & measured:** CRT reconstruction drops from 72.2% of runtime at $N=128$ (INT16) to **3.8%** at $N=512$ (INT16) and **6.2%** at $N=512$ (INT8).
3. **Exact NTT cyclic convolution theorem proven & measured:** Zero-error $O(N \log N)$ cyclic convolution yields **6.75x–90.84x** speedup for $p=998244353$ and **5.83x–61.83x** speedup for $p=12289$ across $N \in \{256, 1024, 4096\}$ with **0 mismatches**.
4. **SNlang-native architecture defined:** Direct mapping of $k$ pairwise co-prime moduli onto `wave (tid in 0..k)` lanes with `@pure` modular arithmetic and zero cross-lane carry propagation.
