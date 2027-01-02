use clap::{Parser, Subcommand};
use snc::driver::{compile, CompileOptions};
use snc::pkg;
use snc::translate;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser, Debug)]
#[command(name = "snc", about = "SNlang compiler (LLVM)", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
    /// Input .sn file
    input: Option<PathBuf>,
    /// Output binary (or .ll with --emit-llvm)
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Write LLVM IR instead of linking an executable
    #[arg(long)]
    emit_llvm: bool,
    /// LLVM/clang target triple (macOS and Windows supported)
    #[arg(long)]
    target: Option<String>,
    /// clang executable
    #[arg(long, default_value = "clang")]
    clang: String,
    /// Optimization level passed to clang (0-3, s, z)
    #[arg(short = 'O', default_value = "2")]
    opt: String,
    /// Emit T-FIBR 0xAA poison-fills inline (W4A repair 2): every lane
    /// allocation fills 0xAA and every region rewind re-poisons, on every
    /// codegen path — the debug guarantee, paid in the emitted code.
    /// Release builds without this flag stay O(1) (raw bytes).
    #[arg(long)]
    poison: bool,
    /// Extra library to link, repeatable (`-L sqlite3`). `extern "lib"` blocks
    /// add these automatically.
    #[arg(short = 'L', long = "link-lib")]
    libs: Vec<String>,
    /// Compile in freestanding / bare-metal mode (no GC, minimal runtime)
    #[arg(long)]
    freestanding: bool,
    /// Omit C runtime linking (use pure-SN runtime definitions in source)
    #[arg(long)]
    no_runtime: bool,
    /// Initial linear memory bytes for WebAssembly targets (default 16 MiB)
    #[arg(long)]
    initial_memory: Option<u64>,
    /// Emit DWARF debug-info metadata even at -O1+ (S1b; -O0 and `snc debug`
    /// always emit it; -O2 default builds drop it for ~37% smaller IR)
    #[arg(long)]
    debug_info: bool,
    /// Dev build: force -O0 (clang -O2 costs 10.9× more time on large IR;
    /// -O0 also enables poison-fill and debug info). Overrides -O.
    #[arg(long)]
    dev: bool,
    /// P2 (CERT-KERNEL): run the closure-free proof kernel on every
    /// emitted certificate and refuse the build on any kernel event
    /// (E1206, exit 1). Opt-in — default builds change nothing. The
    /// proof store (sn.proof.toml, next to the input) always writes;
    /// this flag only controls refusal. Bypasses the .deps warm-build
    /// fast path (the kernel rides the check pass).
    #[arg(long)]
    certify: bool,
    /// P5: fail with E0712 if any previously discharged obligation in sn.proof.toml regresses
    #[arg(long)]
    ratchet: bool,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Translate a Python / JS / Go / C subset into SNlang
    Translate {
        /// Source language: python, js, go, c
        #[arg(long)]
        from: String,
        /// Input source file
        input: PathBuf,
        /// Output .sn file
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Format .sn files (trim trailing space, normalize indent, ensure final newline)
    Fmt {
        /// Check formatting without modifying files (exit 1 if any file differs)
        #[arg(long)]
        check: bool,
        /// One or more .sn files (in-place unless --check)
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Local package manager (sn.toml)
    Pkg {
        #[command(subcommand)]
        action: PkgCmd,
    },
    /// Discover and run tests, with optional line coverage
    Test {
        /// Directory to search for *_test.sn (default: the package root)
        #[arg(long)]
        root: Option<PathBuf>,
        /// Only run tests whose name or function contains this substring
        filter: Option<String>,
        /// Measure statement coverage with `sn_cov_hit` counters
        #[arg(long)]
        coverage: bool,
        /// Optimization level — default 0 for the test/edit loop (clang
        /// -O2 costs 10.9× more on large IR; -O1 keeps lane-inlining
        /// parity if wanted)
        #[arg(short = 'O', default_value = "0")]
        opt: String,
        #[arg(long, default_value = "clang")]
        clang: String,
        /// Worker threads for compile+run (S3b); default: all cores
        #[arg(short = 'j', long)]
        jobs: Option<usize>,
        /// Enforce E0750 green-tests-required merge gate (fail if 0 tests or any failure)
        #[arg(long)]
        merge_gate: bool,
        /// Write a cryptographic sn-test-receipt-v1 file for SN_TEST_RECEIPT gating
        #[arg(long)]
        emit_receipt: Option<PathBuf>,
        /// Run purity-gated contract fuzzing (Miné §4.3 octagon sampling + POSIX fork() isolation)
        #[arg(long)]
        fuzz_contracts: bool,
        /// Number of octagon-sampled inputs per contracted function when --fuzz-contracts is set
        #[arg(long, default_value_t = 32)]
        fuzz_samples: usize,
        /// Emit structured JSON output for test results
        #[arg(long)]
        json: bool,
    },
    /// Language server (JSON-RPC over stdio)
    Lsp,
    /// Build with debug symbols and print lldb workflow
    Debug {
        input: PathBuf,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Emit an LLM/agent context primer: the stable diagnostic-code registry,
    /// and (with FILE) this file's check diagnostics annotated with each
    /// code's meaning and remedy. No codegen; nothing is linked.
    LlmDump {
        /// Input .sn file to check (omit to dump the code catalog alone)
        input: Option<PathBuf>,
        /// Emit JSON instead of markdown
        #[arg(long)]
        json: bool,
        /// Check in freestanding / bare-metal mode (matches `snc --freestanding`)
        #[arg(long)]
        freestanding: bool,
        /// Gate the exit code on contract discharge (`--gate=contracts`):
        /// exit 1 while any DEGRADED atom belongs to a `verified fn`
        /// (honest-degrade semantics — plain-fn degradation is the
        /// contract layer's designed behavior). REFUTED atoms already
        /// exit 2 by default, gated or not.
        #[arg(long)]
        gate: Option<String>,
        /// Omit the full diagnostic-code catalog from file dumps (smaller agent context)
        #[arg(long)]
        no_catalog: bool,
        /// Look up a single diagnostic code (e.g. --code E0750) and exit
        #[arg(long)]
        code: Option<String>,
    },
    /// P2 (CERT-KERNEL): re-check the proof store (sn.proof.toml, next
    /// to FILE) with the closure-free kernel — re-derives every
    /// certificate's assumption set from the tree and verifies every
    /// witness path and refutation cycle with pure membership +
    /// saturating sums (never calls the DBM closure). Exit 0 = all
    /// certificates re-checked; exit 1 = E1206 naming the obligation,
    /// the edge, and the failing sum.
    Verify {
        /// The ENTRY .sn file whose store is re-checked (not the record:
        /// the kernel re-derives from the tree).
        input: PathBuf,
        /// Emit structured JSON output
        #[arg(long)]
        json: bool,
    },
    /// Strict parse-only structural symbol map (no typecheck, no codegen)
    Map {
        /// Input .sn file to map
        input: PathBuf,
        /// Emit JSON instead of text
        #[arg(long)]
        json: bool,
    },
    /// Purity-gated contract fuzzer (Miné §4.3 octagon sampling + POSIX fork() isolation)
    FuzzContracts {
        /// Input .sn file or directory to fuzz
        input: PathBuf,
        /// Number of octagon-sampled concrete inputs per function
        #[arg(long, default_value_t = 32)]
        samples: usize,
        /// Deterministic PRNG seed (0 = derive from sha256(source || fn_name))
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Replay a single sn-replay-v1:... counterexample token
        #[arg(long)]
        replay: Option<String>,
        /// Emit JSON report instead of text
        #[arg(long)]
        json: bool,
        #[arg(long, default_value = "clang")]
        clang: String,
    },
}

#[derive(Subcommand, Debug)]
enum PkgCmd {
    /// Create sn.toml (and main.sn if missing)
    Init {
        #[arg(long)]
        name: Option<String>,
    },
    /// Record a local/std/registry dependency in sn.toml (+ sn.lock.toml)
    Add {
        name: String,
        #[arg(long)]
        path: Option<PathBuf>,
        #[arg(long)]
        registry: Option<String>,
        /// Semver-ish version for registry/std deps (default 0.1.0 / 0.2.0)
        #[arg(long)]
        version: Option<String>,
        /// Disable TLS verification for this registry fetch (dangerous: only
        /// for registries you control, e.g. a self-signed test registry)
        #[arg(long)]
        insecure: bool,
    },
    /// Compile main.sn / src/main.sn using package resolution (refreshes lockfile)
    Build {
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[arg(long)]
        emit_llvm: bool,
        #[arg(short = 'O', default_value = "2")]
        opt: String,
        #[arg(long, default_value = "clang")]
        clang: String,
        /// Disable TLS verification when this build fetches missing registry
        /// dependencies (dangerous: only for registries you control)
        #[arg(long)]
        insecure: bool,
    },
    /// Show sn.toml name, version, and deps
    List,
    /// Pack current package as .tar.gz into dist/ for a simple registry
    Publish {
        /// Output directory (default: dist/ or packages/dist/)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Some(Cmd::Translate {
            from,
            input,
            output,
        }) => match run_translate(&from, &input, output.as_ref()) {
            Ok(msg) => {
                eprintln!("{msg}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprint!("{e}");
                if !e.ends_with('\n') {
                    eprintln!();
                }
                ExitCode::FAILURE
            }
        },
        Some(Cmd::Fmt { check, files }) => match run_fmt(&files, check) {
            Ok(msg) => {
                if !msg.is_empty() {
                    eprintln!("{msg}");
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        Some(Cmd::Pkg { action }) => match run_pkg(action) {
            Ok(msg) => {
                print!("{msg}");
                if !msg.ends_with('\n') {
                    println!();
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        Some(Cmd::Test {
            root,
            filter,
            coverage,
            opt,
            clang,
            jobs,
            merge_gate,
            emit_receipt,
            fuzz_contracts,
            fuzz_samples,
            json,
        }) => {
            let root = root.unwrap_or_else(|| {
                std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
            });
            let fuzz_root = root.clone();
            let fuzz_clang = clang.clone();
            let opts = snc::test::Options {
                root,
                clang,
                opt,
                filter,
                coverage,
                jobs,
            };
            match snc::test::run(&opts) {
                Ok(run) => {
                    let pct = match (run.covered_declared.as_ref(), run.covered_lines.as_ref()) {
                        (Some(d), Some(l)) => Some(snc::test::coverage_percent(d, l)),
                        _ => None,
                    };
                    let mut fuzz_failed = false;
                    let mut fuzz_reports: Vec<snc::fuzz_contracts::FuzzReport> = Vec::new();
                    let mut fuzz_error: Option<String> = None;
                    if fuzz_contracts {
                        let fopts = snc::fuzz_contracts::FuzzOptions {
                            samples: fuzz_samples,
                            seed: 0,
                            clang: fuzz_clang,
                        };
                        match snc::fuzz_contracts::fuzz_dir(&fuzz_root, &fopts) {
                            Ok(reports) => {
                                for rep in &reports {
                                    if !rep.passed() {
                                        fuzz_failed = true;
                                    }
                                }
                                fuzz_reports = reports;
                            }
                            Err(e) => {
                                fuzz_failed = true;
                                fuzz_error = Some(e);
                            }
                        }
                    }
                    if json {
                        let cases: Vec<serde_json::Value> = run
                            .results
                            .iter()
                            .map(|c| {
                                serde_json::json!({
                                    "name": c.name,
                                    "passed": c.passed,
                                    "skipped": c.skipped,
                                    "duration_ms": c.duration_ms,
                                })
                            })
                            .collect();
                        let fuzz_failed_count: usize = fuzz_reports.iter().map(|r| r.failed_count()).sum::<usize>()
                            + usize::from(fuzz_error.is_some());
                        let mut payload = serde_json::json!({
                            "passed": run.results.iter().filter(|c| c.passed && !c.skipped).count(),
                            "failed": run.failed() + fuzz_failed_count,
                            "skipped": run.skipped(),
                            "coverage_percent": pct,
                            "cases": cases,
                        });
                        if fuzz_contracts {
                            let fuzz_json: Vec<serde_json::Value> =
                                fuzz_reports.iter().map(|r| r.to_json()).collect();
                            payload["fuzz_contracts"] = serde_json::Value::Array(fuzz_json);
                            payload["fuzz_failed"] = serde_json::json!(fuzz_failed);
                            if let Some(ref e) = fuzz_error {
                                payload["fuzz_error"] = serde_json::json!(e);
                            }
                        }
                        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
                    } else {
                        print!("{}", snc::test::report(&run, pct));
                        for rep in &fuzz_reports {
                            print!("{}", rep.render_text());
                        }
                        if let Some(ref e) = fuzz_error {
                            eprintln!("fuzz-contracts error: {e}");
                        }
                    }
                    if let Some(receipt_path) = emit_receipt {
                        let total = run.results.len();
                        let failed_names: Vec<String> = run
                            .results
                            .iter()
                            .filter(|c| !c.passed && !c.skipped)
                            .map(|c| c.name.clone())
                            .collect();
                        let failed = failed_names.len();
                        let passed = run.results.iter().filter(|c| c.passed && !c.skipped).count();
                        let src_digest = format!("suite:{}", compute_root_source_sha256(&fuzz_root));
                        let receipt = snc::merge_gate::TestReceipt::mint(
                            &src_digest,
                            total,
                            passed,
                            failed,
                            failed_names,
                        );
                        if let Err(e) = std::fs::write(&receipt_path, receipt.render()) {
                            eprintln!("error: failed to write test receipt '{}': {e}", receipt_path.display());
                            return ExitCode::FAILURE;
                        }
                    }
                    if merge_gate {
                        if let Err(msg) = snc::merge_gate::evaluate_test_run_gate(&run) {
                            eprintln!("error: {msg}");
                            return ExitCode::FAILURE;
                        }
                    }
                    if run.failed() == 0 && !fuzz_failed {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(Cmd::Lsp) => match snc::lsp::run_lsp() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        Some(Cmd::Debug { input, output }) => match snc::lsp::run_debug(
            input.to_str().unwrap_or("main.sn"),
            output.as_deref(),
        ) {
            Ok(msg) => {
                print!("{msg}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        Some(Cmd::LlmDump {
            input,
            json,
            freestanding,
            gate,
            no_catalog,
            code,
        }) => run_llm_dump(input, freestanding, json, gate.as_deref(), no_catalog, code.as_deref()),
        Some(Cmd::Map { input, json }) => {
            let res = if json {
                snc::map::map_file_json(&input)
                    .map(|v| serde_json::to_string_pretty(&v).unwrap_or_default())
            } else {
                snc::map::map_file_text(&input)
            };
            match res {
                Ok(out) => {
                    print!("{out}");
                    if !out.ends_with('\n') {
                        println!();
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    if json {
                        let err_obj = serde_json::json!({
                            "file": input.display().to_string(),
                            "mode": "parse_only",
                            "ok": false,
                            "error": e.trim_end(),
                        });
                        println!("{}", serde_json::to_string_pretty(&err_obj).unwrap_or_default());
                    } else {
                        eprintln!("{e}");
                    }
                    ExitCode::FAILURE
                }
            }
        }
        Some(Cmd::Verify { input, json }) => match snc::driver::verify(&input) {
            Ok(msg) => {
                if json {
                    let payload = serde_json::json!({
                        "file": input.display().to_string(),
                        "ok": true,
                        "message": msg,
                        "errors": [],
                    });
                    println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
                } else {
                    println!("{msg}");
                }
                ExitCode::SUCCESS
            }
            Err(msgs) => {
                if json {
                    let payload = serde_json::json!({
                        "file": input.display().to_string(),
                        "ok": false,
                        "message": null,
                        "errors": msgs,
                    });
                    println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
                } else {
                    for m in msgs {
                        eprintln!("{m}");
                    }
                }
                ExitCode::FAILURE
            }
        },
        Some(Cmd::FuzzContracts {
            input,
            samples,
            seed,
            replay,
            json,
            clang,
        }) => {
            if let Some(tok) = replay {
                match snc::fuzz_contracts::replay_file(&input, &tok, &clang) {
                    Ok(rep) => {
                        if json {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&rep.to_json()).unwrap_or_default()
                            );
                        } else {
                            print!("{}", rep.render_text());
                        }
                        return if rep.passed() {
                            ExitCode::SUCCESS
                        } else {
                            ExitCode::FAILURE
                        };
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let fopts = snc::fuzz_contracts::FuzzOptions {
                samples,
                seed,
                clang,
            };
            if input.is_dir() {
                match snc::fuzz_contracts::fuzz_dir(&input, &fopts) {
                    Ok(reports) => {
                        let any_fail = reports.iter().any(|r| !r.passed());
                        if json {
                            let arr: Vec<serde_json::Value> =
                                reports.iter().map(|r| r.to_json()).collect();
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&arr).unwrap_or_default()
                            );
                        } else {
                            for rep in &reports {
                                print!("{}", rep.render_text());
                            }
                        }
                        if any_fail {
                            ExitCode::FAILURE
                        } else {
                            ExitCode::SUCCESS
                        }
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        ExitCode::FAILURE
                    }
                }
            } else {
                match snc::fuzz_contracts::fuzz_file(&input, &fopts) {
                    Ok(rep) => {
                        if json {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&rep.to_json()).unwrap_or_default()
                            );
                        } else {
                            print!("{}", rep.render_text());
                        }
                        if rep.passed() {
                            ExitCode::SUCCESS
                        } else {
                            ExitCode::FAILURE
                        }
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        ExitCode::FAILURE
                    }
                }
            }
        },
        None => {
            let Some(input) = cli.input else {
                eprintln!("usage: snc file.sn -o app\n       snc translate --from python file.py -o out.sn\n       snc fmt file.sn ...\n       snc pkg init|add|build|list|publish\n       snc llm-dump [file.sn] [--json]");
                return ExitCode::FAILURE;
            };
            run_compile(CompileOptions {
                input,
                output: cli.output,
                emit_llvm: cli.emit_llvm,
                target: cli.target,
                clang: cli.clang,
                opt: if cli.dev { "0".into() } else { cli.opt },
                poison: cli.poison,
                libs: cli.libs,
                coverage: false,
                freestanding: cli.freestanding,
                no_runtime: cli.no_runtime,
                wasm_initial_memory: cli.initial_memory,
                debug_info: cli.debug_info,
                certify: cli.certify,
            ratchet: cli.ratchet,
            })
        }
    }
}

/// `snc llm-dump [FILE] [--json]` — the P1 agent primer. The payload goes to
/// stdout (house convention: payload to stdout, chatter to stderr); the
/// exit code reflects the check, so scripts can gate on it:
///   0 — every obligation discharged (and no errors)
///   1 — check errors, or `--gate=contracts` found an open goal
///   2 — a contract atom was REFUTED: the engine proved the negation from
///       the program's own facts, so the runtime assertion is a guaranteed
///       abort. Z0.1: this can never be blessed as PASSED again — the
///       header says REFUTED and the board names the atom.
fn run_llm_dump(
    input: Option<PathBuf>,
    freestanding: bool,
    json: bool,
    gate: Option<&str>,
    no_catalog: bool,
    code: Option<&str>,
) -> ExitCode {
    if let Some(g) = gate {
        if g != "contracts" {
            eprintln!("unknown --gate '{g}' (use --gate=contracts)");
            return ExitCode::FAILURE;
        }
    }
    let gate_contracts = gate == Some("contracts");
    let version = env!("CARGO_PKG_VERSION");
    if let Some(code_query) = code {
        match snc::ecodes::lookup_code(code_query) {
            Some(entry) => {
                let payload = if json {
                    serde_json::to_string_pretty(&snc::ecodes::render_single_code_json(
                        version, entry,
                    ))
                    .unwrap_or_default()
                } else {
                    snc::ecodes::render_single_code_markdown(version, entry)
                };
                println!("{payload}");
                return ExitCode::SUCCESS;
            }
            None => {
                eprintln!("unknown diagnostic code '{}'", code_query.trim());
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(input) = input else {
        // Catalog-only mode: the stable code table agents pin against.
        let payload = if json {
            serde_json::to_string_pretty(&snc::ecodes::render_catalog_json(version))
                .unwrap_or_default()
        } else {
            snc::ecodes::render_catalog_markdown(version)
        };
        println!("{payload}");
        return ExitCode::SUCCESS;
    };
    match snc::driver::check_only(&input, freestanding) {
        Ok(report) => {
            let path = input.display().to_string();
            let include_catalog = !no_catalog;
            let payload = if json {
                serde_json::to_string_pretty(&snc::ecodes::render_dump_json_opts(
                    version,
                    &path,
                    &report,
                    include_catalog,
                ))
                .unwrap_or_default()
            } else {
                snc::ecodes::render_dump_markdown_opts(version, &path, &report, include_catalog)
            };
            println!("{payload}");
            if !report.passed() {
                // Check errors dominate: the board is partial.
                ExitCode::FAILURE
            } else if report.refuted() {
                // Z0.1: REFUTED exits 2 — the distinct, honest terminal
                // signal for "this contract is a guaranteed crash".
                ExitCode::from(2)
            } else if gate_contracts
                && report
                    .goals
                    .iter()
                    .any(|g| g.verdict == "DEGRADED" && g.verified)
            {
                // Honest-degrade gate: a degraded atom inside a
                // `verified fn` fails the gate (plain-fn degradation is
                // the designed W-CONTRACT behavior).
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(e) => {
            // Parse/IO failure (uncoded Err(String), same as compile's).
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run_compile(opts: CompileOptions) -> ExitCode {
    let emit_stdout = opts.emit_llvm && opts.output.is_none();
    match compile(&opts) {
        Ok(res) => {
            if res.cached && std::env::var("SNC_CACHE_VERBOSE").is_ok() {
                eprintln!("(reused cached build)");
            }
            if emit_stdout {
                print!("{}", res.llvm_ir);
            } else if let Some(bin) = res.binary {
                eprintln!("wrote {}", bin.display());
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            if e.ends_with('\n') {
                eprint!("{e}");
            } else {
                eprintln!("{e}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run_translate(from: &str, input: &PathBuf, output: Option<&PathBuf>) -> Result<String, String> {
    let src = std::fs::read_to_string(input).map_err(|e| format!("cannot read {}: {e}", input.display()))?;
    let name = input
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("input");
    let sn = translate::translate(from, &src, name)?;
    if let Some(out) = output {
        std::fs::write(out, &sn).map_err(|e| e.to_string())?;
        Ok(format!("wrote {}", out.display()))
    } else {
        print!("{sn}");
        Ok(String::new())
    }
}

fn run_fmt(files: &[PathBuf], check: bool) -> Result<String, String> {
    let mut out = String::new();
    let mut unformatted: Vec<String> = Vec::new();
    for path in files {
        let orig = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let formatted = snc::fmt::format_source(&orig);
        if check {
            if orig != formatted {
                unformatted.push(path.display().to_string());
            }
        } else {
            std::fs::write(path, &formatted).map_err(|e| format!("{}: {e}", path.display()))?;
            out.push_str(&format!("formatted {}\n", path.display()));
        }
    }
    if check {
        if !unformatted.is_empty() {
            return Err(format!(
                "fmt --check failed: unformatted file(s): {}",
                unformatted.join(", ")
            ));
        }
        return Ok(String::new());
    }
    Ok(out)
}

fn run_pkg(action: PkgCmd) -> Result<String, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    match action {
        PkgCmd::Init { name } => pkg::cmd_init(&cwd, name.as_deref()),
        PkgCmd::Add {
            name,
            path,
            registry,
            version,
            insecure,
        } => pkg::cmd_add(
            &cwd,
            &name,
            path.as_deref(),
            registry.as_deref(),
            version.as_deref(),
            insecure,
        ),
        PkgCmd::List => pkg::cmd_list(&cwd),
        PkgCmd::Publish { output } => pkg::cmd_publish(&cwd, output.as_deref()),
        PkgCmd::Build {
            output,
            emit_llvm,
            opt,
            clang,
            insecure,
        } => {
            // Only the no-manifest case falls back to a bare compile; a
            // failure while preparing (e.g. a registry fetch whose sha256
            // mismatched, or an unsafe archive listing) must abort the
            // build loudly instead of being swallowed.
            let (root, _m) = match pkg::cmd_build_prepare(&cwd, insecure) {
                Ok(prepared) => prepared,
                Err(e) => {
                    if pkg::find_manifest(&cwd).is_none() {
                        let m = pkg::Manifest::default();
                        let _ = pkg::write_lockfile(&cwd, &m);
                        (cwd.clone(), m)
                    } else {
                        return Err(e);
                    }
                }
            };
            let input = pkg::default_build_input(&root)?;
            let opts = CompileOptions {
                input,
                output,
                emit_llvm,
                target: None,
                clang,
                opt,
                poison: false,
                libs: Vec::new(),
                coverage: false,
                freestanding: false,
                no_runtime: false,
                wasm_initial_memory: None,
                debug_info: false,
                certify: false,
                ratchet: false,
            };
            match compile(&opts) {
                Ok(res) => {
                    if let Some(bin) = res.binary {
                        Ok(format!("wrote {}", bin.display()))
                    } else {
                        Ok("ok".into())
                    }
                }
                Err(e) => Err(e),
            }
        }
    }
}

fn compute_root_source_sha256(root: &std::path::Path) -> String {
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    fn walk_sn(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if matches!(name, "target" | ".git" | "node_modules" | ".snc_cache") {
                    continue;
                }
                walk_sn(&p, out);
            } else if p.extension().and_then(|x| x.to_str()) == Some("sn") {
                out.push(p);
            }
        }
    }
    if root.is_file() {
        files.push(root.to_path_buf());
    } else {
        walk_sn(root, &mut files);
    }
    files.sort();
    let mut buf = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(root).unwrap_or(f);
        buf.extend_from_slice(rel.to_string_lossy().as_bytes());
        buf.push(0);
        if let Ok(bytes) = std::fs::read(f) {
            buf.extend_from_slice(&bytes);
        }
        buf.push(0);
    }
    snc::pkg::sha256_hex(&buf)
}
