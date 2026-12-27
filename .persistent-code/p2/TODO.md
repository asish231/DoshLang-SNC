# TODO — P2 (dynamic, updated per wave)

- [x] Phase 1: context map (CONTEXT_MAP_HEAD.md, ~230 anchors verified)
- [x] Phase 2: SPEC (AC1-AC8+AC5b/c) + ARCH v3 (B1-B7 + S1-S13 + NB1-NB4 all folded)
- [x] Phase 2 gate: DESIGN VERDICT GO (critic confirmed v3 = GO per round 2's own "apply these and GO")
- [x] Phase 3: implementation (waves 1-5 per ARCH v3) — COMPLETE, one commit:
      - Wave 1: SiteSolver.retained_edges + EdgeKind (Seed/Ctx/Fact/Axiom/Binding; the
        Join variant dropped per ruling S13) at ALL capture points (seed/seed_lb/seed_ub
        sites, finish()'s ctx projection, the per-return-site Binding loop);
        Dbm::close_traced (pred on improving triples); planted-m1/planted-m3 feature
        seeds at dbm.rs implies()/join(). 332/332 green, zero behavior change.
      - Wave 2: cert.rs (record types + canonical sort/dedup by (kind_rank,i,j,c) +
        named-triple OIDs per S2 + the store renderer/strict parser) + proof_corpus.rs
        (the ONE extractor: bounded pred-walk leaf decomposition, cycle extraction
        with rotate-and-retry, the vacuous/fallback/assignment arms; emit hooks at the
        two verdict walks; write_atomic store at the entry file's dir; SNC_CACHE=0).
      - Wave 3: the kernel's re-derivation (replay_exit/replay_call — fresh
        SiteSolver::new + resolve per verdict site) + the check steps (canonical-order,
        OID, names/atom/assumption exact match, witness membership+telescoping+sum,
        per-site admissibility (kills the cross-site binding forgery), witness-cover
        per operand zone per atom edge, cycle closure+sum<0, the fold re-fold, the
        fallback assignment self-check, the count cross-check with E1203 named).
      - Wave 4: driver (certify field, pre=None bypass, the kernel between check and
        the content GET/compile_mo, the store always-writes) + main.rs (Cmd::Verify +
        --certify) + ecodes.rs E1206 (free code in the E12xx band, flipped to Emitted).
      - Wave 5: examples/contract_join_discharge.sn (band/classify/passthrough — the
        multi-site join corpus entry: an honestly-Discharged join atom + the two
        M3-catch shapes + the Eq witness pairing) + tests/cert_kernel.rs (round-trip,
        double-build byte-identity, the forge suite, the count cross-check, the CLI
        E2E incl. tamper + SNC_CACHE=0, the planted rig: baseline/M3/M1) + the fuzz
        oracle in proof_corpus.rs (LCG zones → extraction ↔ brute-force closure,
        witnesses exist iff the closed matrix implies the bound) + the kernel
        check-step unit tests in cert.rs.
- [ ] Phase 4: adversarial verification (critic round 3 on the implementation)
- [ ] Phase 5: EVIDENCE.md + REPORT.md + ledger

EVIDENCE (commands run at the working tree, HEAD uncommitted on p2-impl):
- cargo build: 0 warnings; cargo test: 346 passed, 0 failed (332 pre-existing + 14 new:
  7 cert.rs unit, 1 fuzz oracle, 6 cert_kernel integration).
- cargo test --features planted-m3 --test cert_kernel: 3/3 (the join example caught:
  rc=1, 4 E1206 events; the single-site corpus unchanged — M3's only executable path).
- cargo test --features planted-m1 --test cert_kernel: 3/3 (3 examples caught:
  contract_degrade, contract_ensures_degrade_fail, contract_join_discharge — the
  corrected ledger's ≥3; the honest non-flips stay green).
- cargo check --target wasm32-unknown-unknown --lib: green.
- make snc && ./snc examples/hello_world.sn -o /tmp/snc_hello && /tmp/snc_hello:
  "Hello, World!", rc=0.
- snc verify on the join example: "verified 3 certificates (kernel: 3 OK, 0 rejected)".
- Tamper demo: one assumption weight 100→99 in sn.proof.toml → snc verify exits 1 with
  E1206 naming the obligation OID, the fn, the atom, and the assumption-set mismatch.
- Warm-build kernel proof: default build (cache warm) then --certify under planted-m3
  still refuses (the kernel runs between check and the content-cache GET — ruling B7).
- Verify timing (S3 honesty): `snc verify` on contract_discharge.sn (17 certs) ≈ 4 ms
  total including the re-parse + the front half; the check steps are the µs scale.
