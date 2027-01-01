# Wave 2: Ruthless Adversarial Critique of All 10 Wave-1 Proposals (`P01`–`P10`)

**Program:** 1-Trillion-Parameter ($10^{12}$) Post-Matrix AI Research Marathon (`DoshLang-SNC`)  
**Stage:** Wave 2 — Physics, Information Theory, Optimization & Systems Adversarial Audit  
**Rule of Engagement:** No hype, no hand-waving, no "future hardware will magically fix it." Every proposal is graded against **1T-parameter physical laws** (HBM3e/DDR5 energy at `~30 pJ/byte`, `1M`-token state capacity, AllReduce/AllToAll cluster communication, gradient/STE stability at depth $L \ge 64$, and real CPU/GPU roofline utilization).

---

## 1. Executive Verdict Ledger (`P01`–`P10`)

| ID | Proposal | Core Mechanism | 1T Physics Fatal Flaw (If Standalone) | Wave-2 Verdict | Role in Wave-3 Blueprint |
| :--- | :--- | :--- | :--- | :---: | :--- |
| **P01** | `HR-T-MAC` | Hadamard-Rotated Packed Ternary (`I2_S`/`TL2`) SIMD LUTs | Dense 1T still moves `215–265 GB/tok` (`6.47–7.97 J/tok`, `398:1` DRAM:ALU); training still needs `4.5–14.3 TB` master/optimizer state | **SURVIVE-IF-MERGED** | **Mandatory Weight & ALU Substrate** (cuts memory footprint `7.5×–9.3×` & eliminates FP multiplies) |
| **P02** | `Householder-DeltaNet-1T` | Multi-Head `32×32` Rank-$k$ Householder Gated DeltaNet | `32×32` state saturates past 32 orthogonal keys/head (lossy verbatim recall at `1M` ctx); BF16 MoE weights still burn `1.16 J/tok` at $B=1$ | **SURVIVE** | **Core Sequence Mixer** (fixed with 7:1 sparse exact-retrieval hybrid + P01 ternary weights) |
| **P03** | `MB-KSA` | Monarch / Butterfly / Kaleidoscope Structured Matrices | Balanced Monarch `(256,256)` caps at `128 FLOP/B` (`< 0.44×` H100 ridge); `3,720r` permutations crush $B=1$ decode; $r=1$ loses factual memory | **SURVIVE-IF-MERGED** | **Optional Wide-Projection Adapter** (not a full 1T backbone) |
| **P04** | `RNS-PolyNet-1T` | Negacyclic NTT + Multi-Limb Residue Number System | Raw RNS bloats 1T to `11.25–15.0 TB`; every SiLU/RMSNorm forces a full CRT sync barrier; $\mathbb{Z}_p$ has no order topology for backprop | **KILL** | *Killed for 1T LLM* (retain only for exact cryptographic/symbolic coprocessors) |
| **P05** | `HGLG-1T` | Abelian HRR (`fwht`) + $\mathrm{SU}(2)^{N/4}$ Quaternions + MoGE | Hard $O(\sqrt{M/N})$ crosstalk caps flat recall at $M_{\max} \approx 1,755$ items; strict isometry blocks feature suppression; `3.25 FLOP/B` AI | **KILL** | *Killed for 1T LLM* (harvest only FWHT incoherence rotation into P01) |
| **P06** | `WS-PDE-1T` | Continuous Wavelet-Fourier Spectral PDE Flows | Dissipative reverse adjoints blow up as $e^{+\gamma T}$; stiff Jacobians cause `5×–20×` NFE stragglers; `99.52%` of params are `512×512` matrices | **KILL** | *Killed for 1T LLM* (retain only for continuous fluid/audio/physics surrogates) |
| **P07** | `PKM-Hilbert Fabric` | $O(\sqrt{M})$ Product-Key + Hilbert-Indexed Passive Memory | `d=512` backbone throttles reasoning; `3,712` irregular fetches/tok hit `1–4 FLOP/B`; sub-key drift breaks Hilbert locality | **SURVIVE-IF-MERGED** | **Mandatory 1T Passive Knowledge Bank** (`960B` ternary/INT4 slots w/ periodic Hilbert re-index + prefetch) |
| **P08** | `EBT + PCN-EP + MeZO` | Non-Backprop Energy / Equilibrium / Local Credit | PCN-EP diverges past $L > 30$; $T$ relaxation loops cost $(1+T)\times$ FLOPs; MeZO $O(N)$ variance cannot pretrain 1T from scratch | **KILL (Pretraining)** | *Killed for 1T Pretraining* (optional post-training System-2 Verifier only) |
| **P09** | `TH-LUT-1T` | Tropical Max-Plus Semiring + MADDNESS Hash LUTs | 0/1 subgradients of `max` + hard trees collapse language perplexity & kill leaves; saturating `int8` `-128` risks absorption across 57 layers | **KILL** | *Killed as full backbone* (harvest `vpshufb` 16-entry LUT microkernel into P01) |
| **P10** | `EDDC-1T` | Delta-Activation Sparsity + H-Net Dynamic Chunking | Unstructured delta-sparsity collapses at $B=16$ (`(1-0.2)^{16} = 2.8%` weight columns skipped → `97.2%` HBM rows still read!) | **SURVIVE-IF-MERGED** | **Mandatory Front-End Temporal Compressor** (keep H-Net chunking + entropy depth; **kill** unstructured delta-activation) |

**Wave-2 Score:** **1 SURVIVE** (`P02`), **4 SURVIVE-IF-MERGED** (`P01`, `P07`, `P10` [chunking only], `P03` [adapter only]), **5 KILLED** (`P04`, `P05`, `P06`, `P08` [pretraining], `P09`).

---

## 2. Deep-Dive Adversarial Audits (Proposal by Proposal)

### P01 — `HR-T-MAC` (Bit-Plane Ternary / 1-Bit LUT Algebras)
- **What actually holds up:** Weight-movement physics is undeniable. Cutting 1T dense weights from `2,000 GB` (BF16) to `215.6–265.6 GB` (`TL2`/`I2_S`) cuts HBM3e energy per decode token from `60.0 J` to `6.47–7.97 J` (`7.5×–9.3×`) and shrinks the minimum serving cluster from `25× H100` to `3–4× H100` or `2× B200`. Crucially, P01 caught the clipping trap: Hadamard rotation Gaussianizes outliers, which *hurts* unclipped max-abs ternary quantization unless paired with clipped RMS/Gaussian-optimal thresholds.
- **Why it FAILS standalone:**
  1. **The Dense-Read Paradox:** Even at `1.725 b/p`, reading all `10^{12}` parameters per token burns `6.47 J/tok` at $B=1$, with a `518:1` DRAM-to-ALU energy ratio. Making the ALU free (`0.0125 J/tok`) does not solve the `6.47 J/tok` memory wall unless **95%+ of parameters are NOT read on every token** (requires P07/P10 sparsity).
  2. **Training Memory Wall Unsolved:** FP32 master weights + AdamW states still consume `14.27 TB` (vs `16.0 TB` BF16 — only `10.8%` savings), and STE bias near $\pm 0.5\gamma_w$ causes weight-sign chattering at 1T scale.
  3. **GPU Prefill Inversion:** On H100/B200 Tensor Cores at $B \ge 64$, software bit-plane unpacking can run *slower* than native FP8 systolic MMA unless dedicated LUT hardware or CPU AVX-512 `vpshufb`/`vpdpbusd` is targeted.
- **Verdict:** **SURVIVE-IF-MERGED** — mandatory weight/compute substrate inside a sparse, chunked 1T architecture.

### P02 — `Householder-DeltaNet-1T` (Multi-Head Rank-$k$ Gated DeltaNet)
- **What actually holds up:** The cleanest mathematical replacement for $O(T^2)$ attention in all 10 proposals. Maintaining $S_t^{(h)} \in \mathbb{R}^{32 \times 32}$ per head (`4 KiB` FP32 / `2 KiB` BF16 — fits completely in L1d!) with $\beta_t \in (0, 2]$ gives negative eigenvalues (solving non-abelian parity/state tracking that diagonal SSMs and DSKO-v3 1D state fail at), exact $O(C)$ WY parallel scan for training, and **`48.00 MiB` BF16 state at `1M` context** (`1,798×–51,150×` smaller than Transformer KV caches).
- **Attack Vectors Wave 3 MUST Fix:**
  1. **32-Key Capacity Ceiling:** A `32×32` matrix holds at most 32 orthogonal keys per head (`8,192` per layer). At `1M` tokens, verbatim retrieval of arbitrary unseen needles (UUIDs, phone numbers, exact code identifiers) degrades sharply when $>32$ keys collide in one head. **Fix:** Hybridize **7:1** (7 Gated DeltaNet layers : 1 sliding-window / sparse exact-retrieval attention layer) + offload static world knowledge to P07 so `S_t` only tracks *in-context* dynamic bindings.
  2. **Rank-4 WY Overhead:** $k=4$ virtual steps per token quadruples the $M \times M$ triangular inversion cost (`M=256`). Reducing to **$k=2$ Householder reflections** captures non-abelian group composition at half the WY latency.
  3. **BF16 MoE Weight Energy:** P02's `116.19B` active BF16 params still cost `~1.16 J/tok` in HBM reads — merging with P01 ternary cuts active weight reads by `~8×`.
- **Verdict:** **SURVIVE** — primary sequence-mixing engine of the Wave-3 architecture.

### P03 — `MB-KSA` (Monarch–Butterfly & Kronecker-Sparse Algebras)
- **Why it FAILS standalone:**
  1. **Roofline Ceiling:** Balanced Monarch `(256, 256)` in BF16 hits an asymptotic arithmetic intensity of only **`128 FLOP/B`** (fused) or **`85.3 FLOP/B`** (unfused) — less than half H100's `295.2 FLOP/B` ridge point. MFU stalls at `25%–43%`.
  2. **Permutation Latency at $B=1$:** `1,860` linear maps × `2r` transposes = `3,720r` permutations per decode token. At $B=1$, kernel launch & transpose latency dominate compute.
  3. **Factual Memorization Tax:** Low-Kronecker-rank ($r=1$) structure fits smooth spectral maps well, but fails on unstructured factual lookup tables — forcing $r=16$ (`8×` sparsity), which underperforms P01 ternary + P07 sparse memory on both perplexity and bytes/token.
- **Verdict:** **SURVIVE-IF-MERGED (Limited Role)** — keep strictly as a lightweight `2`-stage structured projection adapter where wide hidden dims ($d \ge 8192$) are needed without dense $d^2$ blowup; **do not** use as the 1T knowledge store.

### P04 — `RNS-PolyNet-1T` (Exact Modular NTT / Residue Number System)
- **Why it is KILLED:**
  1. **The Nonlinearity Wall (Fatal):** Every Softmax, SiLU, RMSNorm, or comparison requires order topology (`<`, `exp`, `sqrt`), which **does not exist in $\mathbb{Z}_{p_k}$**. Every single layer forces a full CRT/MRC cross-lane synchronization barrier and floating-point or LUT fallback — destroying both RNS lane independence and the "zero-FP" premise.
  2. **Memory & ALU Penalty:** Native multi-limb RNS bloats 1T weights to **`11.25–15.0 TB`** (`5.6×–7.5×` worse than BF16). On-the-fly INT4→RNS lifting + Harvey/Montgomery modular butterflies still cost `3–5×` more integer ops than packed ternary `vpshufb`/`vpdpbusd` LUTs (P01).
  3. **No Native Finite-Field Learning:** Backprop cannot differentiate modulo $p$; training reduces to fixed-point Straight-Through Modular Estimators (STME) with extra overhead.
- **Verdict:** **KILL** for 1T general foundation models. (Keep `ntt_conv_i64` in SNlang strictly for exact polynomial/cryptographic/FHE workloads.)

### P05 — `HGLG-1T` (Holographic Group-Convolutional & Lie-Group Operators)
- **Why it is KILLED:**
  1. **Hard Information-Theoretic Crosstalk Ceiling:** Bundling $M$ items into a single $N$-dim HRR state adds $\sqrt{(M-1)/N}$ noise. Even at $N = 65,536$, reliable retrieval caps at **$M_{\max} \approx 1,755$ items** ($p_{\text{err}} = 10^{-3}$) — completely incapable of `128K–1M` context modeling without re-introducing paging/attention.
  2. **Isometry Paradox:** Strict norm preservation ($\|y\|_2 = \|x\|_2$) sounds elegant ("no LayerNorm!"), but **forbids singular-value attenuation / forgetting irrelevant features**. Real sequence models *must* contract noise subspaces (which P02's $\alpha_t \in (0,1]$ forget gate does cleanly).
  3. **Roofline & Routing Collapse:** Arithmetic intensity is a dismal **`3.25 FLOP/B`**, and `E = 16,384` flat MoGE experts with a rank-64 router suffer severe dead-expert collapse.
- **Verdict:** **KILL** as a 1T backbone. Harvest only its normalized FWHT incoherence transform into P01.

### P06 — `WS-PDE-1T` (Continuous-Time Wavelet-Fourier Spectral PDE Flows)
- **Why it is KILLED:**
  1. **Backward Heat Equation Blowup:** The headline "$O(1)$ reversible adjoint memory" is mathematically broken for dissipative language flows ($\gamma > 0$): integrating a contracting PDE backward amplifies rounding errors by $e^{+\gamma T}$ in BF16, forcing dense checkpoints that collapse the $O(1)$ memory claim.
  2. **Symbolic Discontinuity & Stiff Stragglers:** Continuous PDE smoothing smears discontinuous high-frequency tokens (JSON syntax, code brackets, exact IDs), while stiff Jacobians cause `5×–20×` adaptive NFE spikes that stall synchronous distributed training.
  3. **Hidden Matrix Multiply:** `99.52%` of P06's `0.967T` parameters live inside `512×512` complex block-diagonal matrices — making it structured block-sparse GEMM, not a true post-matrix operator.
- **Verdict:** **KILL** for 1T language/code models. (Valid only for continuous scientific/fluid/acoustic PDE surrogates.)

### P07 — `PKM-Hilbert Fabric` (Ultra-Sparse Product-Key / Hilbert Memory)
- **What actually holds up:** Decoupling 1T knowledge capacity (`996.4B` passive slots) from per-token compute (`0.357–1.733 GFLOP/tok`, **`1,154×–5,598×` fewer FLOPs**) is the **only** way to break P01's dense DRAM-energy wall at $B=1$. Furthermore, storing slots along a 2D **Hilbert curve** directly leverages SNlang's native `hilbert_code` + `lcell` load-balancing primitives.
- **Attack Vectors Wave 3 MUST Fix:**
  1. **Narrow Reasoning Bottleneck:** `P07-UltraTiny` ($d=512$) starves multi-step compositional reasoning. **Fix:** Pair P07's `960B` passive bank with a **`d = 4,096` active P01+P02 reasoning trunk** (`~40B` total / `1.85B` active per semantic chunk) so reasoning lives in the wide trunk while long-tail facts live in the Hilbert bank.
  2. **Random-Access Latency & `1–4 FLOP/B` AI:** `3,712` irregular fetches/token stall DRAM/NVMe. **Fix:** Shrink to `k_tot = 16` wider ternary-packed slots per chunk (only `16` Hilbert-clustered fetches per active layer) + **1-layer-ahead speculative prefetch** + chunk batching from P10.
  3. **Hilbert Drift & 8 TB AdamW State:** Sub-key drift destroys spatial locality during training, and FP32 AdamW on 1T slots requires `12 TB`. **Fix:** Train passive memory slots with **stateless/EMA sparse SGD (Adafactor-row / 8-bit quantized momentum)** and run **offline epoch-boundary Hilbert re-sorting** (compatible with SNlang's append-only `frozen` arena snapshots).
- **Verdict:** **SURVIVE-IF-MERGED** — mandatory 1T passive knowledge fabric.

### P08 — `Hybrid EBT + PCN-EP + Subspace-MeZO` (Non-Backprop Local Credit)
- **Why it is KILLED for 1T Pretraining:**
  1. **Depth Wall ($L > 30$) & No 1B+ Parity:** Local PCN-EP/Kolen-Pollack credit assignment diverges past ~30 layers without intermediate anchor losses and has **zero empirical proof** of matching AdamW+BP pretraining perplexity at even 1B scale.
  2. **Compute Multiplier:** $T$ equilibrium relaxation steps multiply forward FLOPs by $(1+T)\times$, directly contradicting our low-power 1T mandate unless $T \le 2$ (where equilibrium hasn't converged).
  3. **MeZO Variance Wall:** Zeroth-order variance scales as $O(N)$, making MeZO mathematically unusable for 1T pretraining from scratch.
- **Verdict:** **KILL for 1T Pretraining.** Keep Energy-Based Verification (`EBT`) strictly as an optional **post-training System-2 verifier** on high-entropy chunks.

### P09 — `TH-LUT-1T` (Tropical Max-Plus + MADDNESS Hash LUTs)
- **Why it is KILLED as a Full Backbone:**
  1. **Gradient Starvation & Dead Leaves:** Both `max` (passing gradient only to the single winning coordinate $c^*$) and hard binary decision-tree thresholds ($\mathbb{I}[x_j > v]$) produce 1-hot / zero subgradients that cause severe perplexity degradation on fuzzy natural language and permanently dead codebook leaves.
  2. **Dynamic Range & Absorption Traps:** Encoding $-\infty$ as `-128` in saturating `vpaddsb` risks catastrophic false absorption across 57 layers.
  3. **Hardware Split:** 4-bit discrete LUT tables have weaker effective rank per byte than Hadamard-rotated ternary (`P01`).
- **Verdict:** **KILL** as a full 1T language backbone. Harvest its **`vpshufb` 16-entry in-register SIMD LUT microkernel** directly into P01's CPU/NPU runtime.

### P10 — `EDDC-1T` (Event-Driven Delta-Activation + H-Net Dynamic Chunking)
- **Critical Split Verdict (Keep Half, Kill Half):**
  - **KILL Unstructured Delta-Activation Sparsity ($\Delta x_t$ zero-skipping):** P10's own math proves the fatal batch flaw: at $\rho = 0.2$ active density and batch size $B = 16$, the fraction of weight columns skipped by *all* requests is $(1 - 0.2)^{16} = 2.8\%$. That means **`97.2%` of HBM weight rows still have to be fetched**, wiping out energy savings in any batched server while suffering SIMD scatter/gather overhead.
  - **SURVIVE H-Net Dynamic Cosine-Boundary Chunking + Entropy-Gated Recurrent Depth:** Unlike unstructured channel sparsity, **temporal chunking compresses the sequence length $T \to T / C$** ($C \approx 4\text{–}6\times$ for text/code, $16\text{–}24\times$ for raw audio/speech) *before* entering the heavy 1T trunk. That reduces **both FLOPs AND HBM weight reads** by $C\times$ — even at $B = 1$ and $B = 64$!
- **Verdict:** **SURVIVE-IF-MERGED** (H-Net dynamic chunking + entropy-gated recurrent depth only; drop unstructured delta-activation).

---

## 3. Wave-2 Handoff Mandate to Wave 3

Wave 3 must NOT bolt 10 ideas together. It must fuse **exactly the 4 surviving orthogonal pillars**—each solving a distinct physical bottleneck that the others cannot:

1. **Temporal Axis (`P10` H-Net Chunking):** Compress raw bytes/frames $C\times$ before touching the 1T trunk.
2. **Weight & ALU Axis (`P01` Hadamard-Rotated Packed Ternary + `P09` `vpshufb` LUT):** Shrink every stored parameter `7.5×–9.3×` (`~1.75–2.125 b/p`) with zero FP multipliers.
3. **Sequence-State Axis (`P02` Multi-Head `32×32` Rank-2 Householder Gated DeltaNet + 7:1 Sparse Exact Attention):** $O(1)$ L1d-resident associative memory at `1M` context, patched for verbatim recall.
4. **Capacity Axis (`P07` 960B Hilbert-Indexed Product-Key Passive Bank):** Decouple `1.00T` knowledge capacity from per-chunk active compute (`< 2B` active params/chunk), patched with ternary slot packing, sparse stateless updates, and speculative prefetch.
