# P08 — Energy-Based, Equilibrium, and Local-Credit Non-Backprop Training at 1-Trillion-Parameter Scale

**Program:** 1-Trillion-Parameter Post-Matrix AI Research Marathon — Wave 1 Proposal  
**Author Role:** Wave-1 Proposer P08 (Non-Backprop / Energy-Based / Equilibrium / Local Credit)  
**Target Stack:** DoshLang-SNC (`snc 0.3.1`: `nursery`, `region` Elastic Lanes, `wave`, `lcell`, `--freestanding` compatibility)  
**Status:** Wave-1 Theoretical & Systems Proposal (read-only research; ready for Wave-2 adversarial audit)

---

## 1. Thesis & First-Principles Motivation

At $N = 10^{12}$ parameters, reverse-mode automatic differentiation (backpropagation, BP) — not FLOPs per token — becomes the dominant **memory, communication, and locking bottleneck**:

1. **Global Activation Graph Storage:** Uncheckpointed BP must materialize every intermediate linear/SwiGLU/attention/norm tensor across all $L$ layers for the reverse pass ($\approx 34\,BSLd$ bytes/micro-batch with FlashAttention; $\mathbf{912.7\text{ GB}}$ per micro-batch at $B=1, S=8192, L=128, d=25{,}600$). Activation recomputation trades $33\%$ extra compute to cut this, but cannot eliminate the global lock-step dependency.
2. **Weight-Transport & Locking Problem:** Reverse-mode BP computes $\delta^{(\ell)} = \big((W^{(\ell+1)})^\top \delta^{(\ell+1)}\big) \odot \phi'(a^{(\ell)})$. Every layer $\ell$ is *locked* waiting for the exact global transpose $(W^{(\ell+1)})^\top$ and downstream error $\delta^{(\ell+1)}$ from layer $L$, inducing pipeline bubbles ($p-1$ micro-batches wasted in 1F1B for $p$ pipeline stages) and forcing synchronous bidirectional barrier communication.
3. **Training/Inference Objective Mismatch:** Standard autoregressive Transformers optimize a single feed-forward forward pass (`System 1`), requiring separate RLHF/PRM/verifier models to add test-time thinking (`System 2`).

**Core Proposal (Hybrid EBT + PCN-EP + Subspace-MeZO):** Replace global reverse-mode BP with a three-tier **energy-minimizing, locally credited training architecture**:

- **Tier 1 — Outer Energy Verifier (EBT):** An Energy-Based Transformer assigns a scalar compatibility energy $E_\theta(x, y)$ between context $x$ and candidate token/latent sequence $y$, unifying pretraining and verifier-as-generator test-time scaling ([arXiv:2507.02092](https://arxiv.org/abs/2507.02092)).
- **Tier 2 — Inner Local Credit (Predictive Coding + Centered Equilibrium Propagation):** Layers relax asynchronously toward a local free energy minimum using **only nearest-neighbor predictions and precision-weighted prediction errors** — requiring **zero global backward activation graphs** and **no separate global backward tape** ([arXiv:2606.03584](https://arxiv.org/pdf/2606.03584), [arXiv:2506.23800v2](https://arxiv.org/html/2506.23800v2)). To break the symmetric weight-transport requirement ($W^\top$) explicitly, we pair PCN-EP with **local asymmetric feedback matrices $B^{(\ell)}$ (Kolen-Pollack / Sign-Symmetric Feedback Alignment)** so forward and error pathways are physically decoupled.
- **Tier 3 — Boundary/Fine-Tuning Calibration (In-Place Subspace-MeZO):** For final reward/verifier calibration or sparse-gradient blocks where even local equilibrium relaxation is memory-tight, run **in-place zeroth-order optimization** (MeZO / SubZero+) using only deterministic PRNG seeds and two forward passes, yielding strictly $O(BSd)$ activation memory ([arXiv:2608.15665v1](https://arxiv.org/html/2608.15665v1)).

---

## 2. Exact Mathematical Formulation

### 2.1 Reference 1T Architecture Parameterization

To make every number reproducible, define the dense reference backbone:
- Layers: $L = 128$
- Hidden width: $d = 25{,}600$
- SwiGLU FFN width: $d_{\text{ff}} = \frac{8}{3} d \approx 68{,}267$ (so $3 d d_{\text{ff}} \approx 8 d^2$)
- Attention ($W_Q, W_K, W_V, W_O$): $4 d^2$
- Total parameters per layer: $12 d^2 = 12 \times (25{,}600)^2 = 7.864 \times 10^9$
- Total backbone parameters:
  $$N = L \cdot 12 d^2 = 128 \times 7.86432 \times 10^9 = \mathbf{1.0066 \times 10^{12}} \quad (\approx 1.007\text{T})$$

---

### 2.2 The Energy Functional $E_\theta(x, y)$

Let $h = \{h^{(0)}, h^{(1)}, \dots, h^{(L)}\}$ be the layerwise latent states with input boundary clamped to $h^{(0)} = \text{Embed}(x)$ and candidate output state $h^{(L)}$ representing logits/latent tokens $\hat{y}$. Each layer $\ell \in \{1,\dots,L\}$ defines a local prediction operator $f_\ell(h^{(\ell-1)}; \theta_\ell)$ (a single Pre-Norm GQA + SwiGLU residual block).

We define the **total Precision-Weighted Predictive-Coding Energy Functional** as:
$$E_\theta(x, h) = \frac{1}{2} \sum_{\ell=1}^{L} \bigl\| h^{(\ell)} - f_\ell\bigl(h^{(\ell-1)}; \theta_\ell\bigr) \bigr\|_{\Sigma_\ell^{-1}}^2 + \frac{\lambda_{\text{reg}}}{2} \sum_{\ell=1}^{L} \|h^{(\ell)}\|_2^2$$
where:
- $e^{(\ell)} \triangleq \Sigma_\ell^{-1}\bigl(h^{(\ell)} - f_\ell(h^{(\ell-1)}; \theta_\ell)\bigr) \in \mathbb{R}^{B \times S \times d}$ is the **local precision-weighted prediction error** at layer $\ell$.
- $\Sigma_\ell^{-1} = \text{diag}(\pi^{(\ell)})$ is a learnable or scheduled precision vector (e.g., *spiking/decaying precision* schedules shown in [arXiv:2506.23800v2](https://arxiv.org/html/2506.23800v2) to prevent signal attenuation in deeper PCNs).
- For **EBT scalar verification** over an input/candidate pair $(x, y)$, we attach a scalar compatibility head $E_\theta(x, y) = \psi_\theta(h^{\star,(L)}(x, y)) \in \mathbb{R}$, where $h^\star$ is the equilibrium state obtained under clamped $(x, y)$.

To compute supervised/self-supervised gradients via **Equilibrium Propagation (EP)**, define the **total nudged energy**:
$$F_\theta(x, y, h; \beta) = E_\theta(x, h) + \beta\, \mathcal{C}\bigl(h^{(L)}, y\bigr), \qquad \beta \in \mathbb{R}$$
where $\mathcal{C}(h^{(L)}, y)$ is the token-level cross-entropy (or contrastive compatibility) loss.

---

### 2.3 Two-Phase Equilibrium Relaxation (Centered Scheme)

For a small nudging scalar $\beta > 0$ (centered difference reduces $O(\beta)$ bias to $O(\beta^2)$):

1. **Free phase ($\beta = 0$):** Initialize $h^{(\ell)} \leftarrow f_\ell(h^{(\ell-1)}; \theta_\ell)$ (single feed-forward sweep — already yields $E_\theta(x, h^0) = 0$ at the exact unperturbed forward trajectory!). Hence $h^{0,\star} = h_{\text{fwd}}$ costs **zero extra relaxation steps** in a PCN ([arXiv:2606.03584](https://arxiv.org/pdf/2606.03584)).
2. **Nudged phases ($\pm \beta$):** Relax the latent states for $T$ local steps using **local dynamics** (no global backward tape):
   $$h^{(\ell)}_{t+1} = h^{(\ell)}_t - \eta_h \Bigl[ e^{(\ell)}_t - \underbrace{J_{\ell+1}^\top\bigl(h^{(\ell)}_t\bigr)\, e^{(\ell+1)}_t}_{\text{replaced by local feedback } \tilde{B}^{(\ell+1)} e^{(\ell+1)}_t} + \lambda_{\text{reg}} h^{(\ell)}_t + \beta\,\mathbb{I}[\ell = L]\,\nabla_{h^{(L)}}\mathcal{C}(h^{(L)}_t, y) \Bigr]$$

**Equilibrium Propagation Theorem (Scellier & Bengio 2017; Laborieux et al. 2021):**  
For symmetric energy dynamics with exact fixed points $h^{\pm\beta,\star}$, the centered contrast converges to the true loss gradient:
$$\nabla_{\theta_\ell} \mathcal{C}\bigl(h^{0,\star}, y\bigr) = \frac{1}{2\beta} \left[ \frac{\partial F_\theta}{\partial \theta_\ell}\bigl(h^{+\beta,\star}\bigr) - \frac{\partial F_\theta}{\partial \theta_\ell}\bigl(h^{-\beta,\star}\bigr) \right] + O(\beta^2)$$
Notice that $\frac{\partial F_\theta}{\partial \theta_\ell}$ depends **only** on layer $\ell$'s local state $h^{(\ell-1)}$ and local prediction error $e^{(\ell)}$!

---

### 2.4 Local Weight Update Rule (Eliminating Global Weight-Transport $W^\top$)

In standard BP and vanilla PCN, propagating $e^{(\ell+1)}$ to layer $\ell$ requires the exact transpose $W^{(\ell+1)\top}$ (weight transport). We replace it with **local Kolen-Pollack Feedback Alignment**:

- Each layer $\ell$ maintains a separate local feedback operator $B^{(\ell)} \in \mathbb{R}^{d_{\text{in}} \times d_{\text{out}}}$ (or low-rank / Monarch-structured $B^{(\ell)}$ for memory savings).
- **Local forward weight update** (strictly local to layer $\ell$, no global graph):
  $$\Delta \theta_\ell = -\eta_\theta \cdot \frac{1}{2\beta}\Bigl[ e^{(\ell)}_{+\beta}\,\phi'(a^{(\ell)}_{+\beta}) \otimes h^{(\ell-1)}_{+\beta} - e^{(\ell)}_{-\beta}\,\phi'(a^{(\ell)}_{-\beta}) \otimes h^{(\ell-1)}_{-\beta} \Bigr] - \gamma\, \theta_\ell$$
  *(In the single-nudged PCN variant where $h^{0,\star}$ has $e^{(\ell)}_0 = 0$, this simplifies further to a **single** local outer product $\Delta W^{(\ell)} = \eta_\theta\, e^{(\ell)}_{+\beta}\,(h^{(\ell-1)}_{+\beta})^\top$ after only one nudged phase!)*
- **Local feedback weight update** (aligns $B^{(\ell)}$ toward $W^{(\ell)\top}$ *without* ever copying/transposing $W^{(\ell)}$ across memory):
  $$\Delta B^{(\ell)} = -\eta_B \Bigl[ h^{(\ell-1)}_{+\beta}\,\bigl(e^{(\ell)}_{+\beta}\bigr)^\top - h^{(\ell-1)}_{-\beta}\,\bigl(e^{(\ell)}_{-\beta}\bigr)^\top \Bigr] - \gamma\, B^{(\ell)}$$
  Under equal weight decay $\gamma > 0$, $\|W^{(\ell)\top} - B^{(\ell)}\|_F \to 0$ exponentially in the Kolen-Pollack sense while using **only** the same local pre/post signals $(h^{(\ell-1)}, e^{(\ell)})$ already resident in layer $\ell$'s SRAM/lane.

---

### 2.5 Complementary In-Place Zeroth-Order Rule (Subspace-MeZO)

For post-training / verifier tuning or layers without smooth local Jacobians, we drop even $e^{(\ell)}$ storage and run deterministic seeded **in-place two-point MeZO** ([arXiv:2608.15665v1](https://arxiv.org/html/2608.15665v1)):
1. Draw PRNG seed $s$. Perturb weights in-place: $\theta \leftarrow \theta + \epsilon z(s)$, compute scalar loss/energy $\mathcal{L}_+ = E_\theta(x, y)$.
2. Reset RNG to $s$, perturb $\theta \leftarrow \theta - 2\epsilon z(s)$, compute $\mathcal{L}_- = E_\theta(x, y)$.
3. Compute scalar projected gradient $\hat{g} = \frac{\mathcal{L}_+ - \mathcal{L}_-}{2\epsilon}$.
4. Reset RNG to $s$, restore & step in-place: $\theta \leftarrow \theta + \epsilon z(s) - \eta \hat{g}\, z(s)$.

**Peak activation memory:** Strictly that of a **single forward inference pass**, i.e., $O(BSd)$ with **zero** gradient/optimizer-state tensors for pure ZO-SGD.

---

## 3. Exact 1-Trillion-Parameter Physics & Scaling Numbers

All memory numbers below are for the reference dense model ($L=128, d=25{,}600, N=1.007\text{T}$) at $B=1, S=8{,}192$ in BF16 (2 bytes/elem):

| Quantity | Standard BP (AdamW, FlashAttn, no ckpt) | P08 Tier 2: PCN-EP (single-nudged + local state) | P08 Tier 2: PCN-EP (centered $\pm\beta$) | P08 Tier 3: In-Place MeZO |
| :--- | :---: | :---: | :---: | :---: |
| **Weights (BF16)** | 2,013 GB | 2,013 GB | 2,013 GB | 2,013 GB |
| **Feedback weights $B^{(\ell)}$** | 0 GB (uses $W^\top$) | 252 GB (rank-$r$ / 8:1 factored) or 2,013 GB (full) | 252 GB (factored) | 0 GB |
| **Activation Memory / micro-batch** | **912.7 GB** ($\approx 34\,BSLd$) | **$\sim 88$–$107$ GB** ($2$–$4\,BSLd$ + 1-layer scratch) | **$\sim 110$ GB** ($4\,BSLd$ + 1-layer scratch) | **$\sim 1.1$ GB** ($O(BSd)$) |
| **Activation Reduction vs. BP** | $1.0\times$ | **$\mathbf{8.5\times}$–$\mathbf{10.4\times}$** | **$\mathbf{8.3\times}$** | **$\mathbf{>800\times}$** |
| **Global Backward Tape?** | Yes (required) | **No** (local $(h^{(\ell-1)}, e^{(\ell)})$ only) | **No** | **No** |
| **Global Weight-Transpose Comm?** | Yes ($W^\top$ sync) | **No** (nearest-neighbor $B^{(\ell)} e^{(\ell+1)}$) | **No** | **No** |
| **Pipeline Bubble (1F1B, $p$ stages)** | $(p-1)/(p+m-1)$ | **$\approx 0\%$** (async local relaxation overlap) | **$\approx 0\%$** | **0%** (forward-only) |

### 3.1 Verification of the `10×` Activation Memory Calculation
- Define $A_0 = B \cdot S \cdot L \cdot d = 1 \times 8{,}192 \times 128 \times 25{,}600 = 2.684 \times 10^{10}$ elements.
- **Uncheckpointed BP:** $34\,A_0 \approx \mathbf{912.7\text{ GB}}$ (storing QKV, attn out, norm inputs, SwiGLU gate/up/SiLU intermediates, residuals across all 128 layers).
- **P08 PCN-EP (BF16 states + FP8/INT8 error buffer):**
  - Layer states $h^{(\ell)}$: $2\,A_0 = 53.7\text{ GB}$.
  - Prediction errors $e^{(\ell)}$ (BF16 or FP8): $1$–$2\,A_0 = 26.8$–$53.7\text{ GB}$.
  - Single-layer transient FFN/attn scratchpad (rewound O(1) via SNlang `region`): $\approx 1.1\text{ GB}$.
  - **Total:** $81.6$–$108.5\text{ GB}$ $\implies$ **$\mathbf{8.4\times}$–$\mathbf{11.2\times}$ (headline $\mathbf{10\times}$) reduction** vs. uncheckpointed BP, with zero recomputation of internal FFN/attention sub-graphs.

### 3.2 Async, Pipeline-Bubble-Free Distributed Training
In 1T-scale pipeline parallelism with $p = 64$ stages (2 layers/stage):
- **Standard BP (1F1B):** Stage 0 must wait $2(p-1)$ hops for the round-trip forward + backward wave before releasing activation buffers.
- **P08 Local PCN-EP:** Each stage only needs boundary states $(h^{(\ell_{\text{in}})}, e^{(\ell_{\text{out}})})$ from its **immediate neighbors** $(\text{stage}-1, \text{stage}+1)$. Using **stale-tolerant asynchronous relaxation (bounded delay $\tau \le 2$)**, every stage continuously runs local relaxation steps and local $\Delta \theta_\ell$ updates in parallel, collapsing the global pipeline stall toward **0% bubble** and overlapping point-to-point neighbor transfers ($2\,BSd = 419\text{ MB}$/hop) with local compute.

### 3.3 Verifier-as-Generator Test-Time Scaling
Because the trained model **is** an energy verifier $E_\theta(x, y)$:
- **Adaptive compute per token ("knowing when to stop thinking"):** At inference, initialize $K$ candidate token/latent trajectories and run gradient-based energy descent on $y$:
  $$y^{(k)}_{s+1} = y^{(k)}_s - \alpha\, \nabla_y E_\theta(x, y^{(k)}_s)$$
  stopping early when $\|\nabla_y E_\theta(x, y^{(k)}_s)\| < \tau_{\text{stop}}$ or energy plateaus.
- In [arXiv:2507.02092](https://arxiv.org/abs/2507.02092), EBTs empirically exhibited **up to 35% higher training scaling rate** across data/parameters/FLOPs/depth and **29% greater System-2 inference gains** on language tasks than matched Transformer++ baselines (at sub-1B/small-scale benchmarks — **unverified at 1T scale**, flagged below).

---

## 4. Mapping to SNlang (`DoshLang-SNC` Native Primitives)

SNlang's memory and concurrency semantics map **1-to-1** onto non-backprop energy training without GC pauses or data races:

1. **`region { ... }` Elastic Lane Arenas (256 MB VM lanes, O(1) watermark rewind):**
   - Each layer's relaxation step allocates its transient FFN/QKV scratchpad inside a `region { ... }` block. On block exit (including early `return`/`try` unwind), the runtime restores the bump watermark in **one store instruction** — zero heap churn, zero GC tracing (enforced by `E-GC-IN-LANE`).
2. **`nursery { spawn ... }` Structured Concurrency (automatic unwind joins):**
   - Each pipeline stage / layer group runs its asynchronous local relaxation and local weight update inside a `spawn` task owned by a `nursery { ... }`. Task nursery lanes loan from `SnLane.parent` and reclaim O(1) on `nursery` join.
   - Move-on-send channels (`chan`) transfer boundary vectors $(h^{(\ell)}, e^{(\ell)})$ with compile-time affine ownership — eliminating locks and data races between adjacent layers.
3. **`wave { ... }` + `lcell` Seam Cells (for deterministic energy convergence checks):**
   - Energy reductions across parallel candidate trajectories ($E_\theta(x, y^{(k)})$) and monotone stopping-flag aggregation fold deterministically via `lcell` lattice merges inside a `wave { ... }` block (`E0812` purity gate guarantees order-independent convergence monitoring).

### Conceptual SNlang Sketch (`p08_pcn_step.sn`)

```text
// Conceptual SNlang mapping (not compiled/modified in repo)
struct LayerState {
    h: ref<TensorBF16>   // resident state (stays alive across relaxation)
    e: ref<TensorBF16>   // local precision-weighted error
}

fn relax_layer_local(
    layer_id: int,
    in_h: chan<TensorBF16>,
    out_e: chan<TensorBF16>,
    steps: int,
    beta: float,
    eta_h: float
) -> void {
    nursery {
        let h_prev = recv(in_h)           // move-on-send ownership from stage l-1
        for t in 0..steps {
            // Every step's transient QKV/SwiGLU scratch lives in an Elastic Lane
            region {
                let pred  = forward_local_block(layer_id, h_prev)
                let e_nxt = recv_opt(out_e)   // bounded-delay error from stage l+1
                let fb    = apply_local_feedback_B(layer_id, e_nxt)
                update_state_inplace(layer_id, pred, fb, beta, eta_h)
            } // O(1) single-store watermark rewind — zero GC, zero backward tape!
        }
        // Strictly local Hebbian/EP weight + Kolen-Pollack feedback update
        apply_local_weight_update(layer_id, h_prev)
        apply_local_feedback_update(layer_id, h_prev)
    } // Guaranteed join of any spawned tile workers before exiting layer scope
}
```

---

## 5. Honest Weak Spots & Failure Modes for Wave-2 Critics

Wave-2 adversarial reviewers should stress-test these **five unresolved bottlenecks** before allocating 1T compute:

1. **Convergence Speed Gap vs. AdamW Backprop at 1B+ Scale:**
   - Local credit assignment (PCN-EP, FA/KP) has **not** yet been demonstrated to match AdamW+BP pretraining perplexity on a 1B–100B+ autoregressive LLM within the same token budget. While EBTs scale well *when trained with BP* ([arXiv:2507.02092](https://arxiv.org/abs/2507.02092)), combining EBT with *non-backprop* PCN-EP introduces compounding approximation bias across $L=128$ layers.
2. **Deep Relaxation Instability & Vanishing Errors ($L > 30$):**
   - Recent empirical studies of deep EBMs report forward/relaxation divergence beyond $\sim 30$ layers without specialized stabilizing schedules ([arXiv:2605.21568v1](https://arxiv.org/html/2605.21568v1)) and vanishing error propagation in vanilla PCNs ([arXiv:2506.23800v2](https://arxiv.org/html/2506.23800v2)). At $L=128$, precision weighting $\Sigma_\ell^{-1}$ and intermediate anchor losses may be mandatory, eroding "purely local" elegance.
3. **Relaxation FLOP Overhead ($T$ inner steps):**
   - If the nudged phase requires $T$ iterations per micro-batch, total forward FLOPs scale as $(1 + T)\times$ a single BP forward pass. For P08 to beat BP wall-clock time (not just memory), we need **$T \le 3$–$4$** effective steps (e.g., amortized warm-start / single-nudged PCN) **or** async overlap where the saved pipeline bubble offsets $T$.
4. **High Variance & Dimension Scaling of Zero-Order Gradients (MeZO):**
   - Classical zeroth-order gradient variance scales as $O(N)$ (or $O(r^2)$ in low-rank subspaces). Even with SubZero+ variance reduction ([arXiv:2608.15665v1](https://arxiv.org/html/2608.15665v1)), MeZO is **strictly unsuitable for pretraining from scratch at 1T scale**; it must remain restricted to late-stage fine-tuning / verifier calibration.
5. **Verifier-as-Generator Inference Latency:**
   - Running $K$ candidate energy-descent steps at every generated token multiplies decoding latency unless gated adaptively (System-1 fast path for low-entropy tokens, System-2 energy descent only on high-uncertainty tokens). Also, memory savings on *activations* do **not** eliminate the 2 TB BF16 weight footprint (or 4–12 TB AdamW/state footprint if momentum is retained).

---

## 6. Falsifiable Wave-2 Verification Gate

Before any 1T commitment, run a 3-point falsification ladder:
- **Gate A (Depth stability):** 64-layer synthetic Transformer PCN-EP with Kolen-Pollack $B^{(\ell)}$ must converge with cosine similarity $\cos(\hat{g}_{\text{PCN}}, g_{\text{BP}}) \ge 0.7$ across early layers ($\ell \le 8$).
- **Gate B (Memory/FLOP crossover):** Measure actual activation peak and step time on a 1B–3B model; require $\ge 8\times$ activation memory cut vs. uncheckpointed BP at **$T \le 4$** nudged steps.
- **Gate C (Pretraining quality parity):** On a 1B token-matched run, P08 must land within $\le 0.15$ validation loss nats of AdamW+BP (or show $>2\times$ wall-clock memory-constrained throughput superiority that lets it train a $4\times$ larger model in the same HBM budget).

---

## Sources
- Gladstone et al. (2025), *Energy-Based Transformers are Scalable Learners and Thinkers*, [arXiv:2507.02092](https://arxiv.org/abs/2507.02092)
- Scellier et al. (2026), *Training a Predictive Coding Network on ImageNet using Equilibrium Propagation*, [arXiv:2606.03584](https://arxiv.org/pdf/2606.03584)
- *Towards the Training of Deeper Predictive Coding Neural Networks* (2025), [arXiv:2506.23800v2](https://arxiv.org/html/2506.23800v2)
- *Equilibrium Propagation and Hamiltonian Inference in the Diffusive...* (2026), [arXiv:2605.21568v1](https://arxiv.org/html/2605.21568v1)
- *Efficient Zeroth-Order LLM Fine-Tuning via Large Learning Rates (SubZero+ / MeZO)* (2026), [arXiv:2608.15665v1](https://arxiv.org/html/2608.15665v1)
- `DoshLang-SNC/SNLANG_SPEC.md` (local repository spec: `region { }`, `nursery { }`, `wave { }`, `lcell`, `E-GC-IN-LANE`, `E0812`)

UNVERIFIED / GAPS: Empirical 1B–1T pretraining loss curves comparing PCN-EP + Kolen-Pollack feedback directly against AdamW+BP are not yet published in the retrieved literature; all 1T memory numbers are derived analytically from the reference architecture ($L=128, d=25{,}600, B=1, S=8{,}192$, BF16). The SNlang code sketch is illustrative and has not been compiled against `snc`.
