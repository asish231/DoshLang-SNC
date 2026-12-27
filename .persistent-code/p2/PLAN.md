# PLAN — P2 implementation waves

Wave 1: SiteSolver.retained_edges + EdgeKind tagging + Dbm::close_traced (zero behavior change; cargo test green)
Wave 2: proof_corpus.rs (emitters + OID + TOML store + write_atomic)
Wave 3: cert.rs (the 7-step closure-free kernel)
Wave 4: main.rs Cmd::Verify + --certify + driver bypass + E1206
Wave 5: tests/cert_kernel.rs (unit + planted-bug rig 8/8 + M1 >=3/8 + fuzz gate)
Wave 6: adversarial verification (critic) + benchmarks + ledger
