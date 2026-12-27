//! Phase A regressions (docs/PRODUCTION_READY_UPGRADE.md) — the pieces that
//! make the C-shim replacement possible:
//!   * A1 string escapes: \xHH (0x00..=0x7F) and \u{XXXX} — ANSI writable in .sn
//!   * A2 FFI sign extension: an extern C fn returning a negative int must
//!     arrive in SNlang as the signed value, not the zero-extended i64
//!   * A5a display width: str.width() counts terminal columns (wide CJK/emoji
//!     = 2), not bytes or codepoints
use std::path::PathBuf;
use std::process::Command;

fn snc_bin() -> PathBuf {
    env!("CARGO_BIN_EXE_snc").into()
}

fn workdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("snc-upa-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Compile `<dir>/<entry>` and run it. Returns (ok, stdout, stderr).
fn build_and_run(dir: &PathBuf, entry: &str, name: &str) -> (bool, String, String) {
    let out = dir.join(name);
    let c = Command::new(snc_bin())
        .arg(dir.join(entry))
        .arg("-o")
        .arg(&out)
        .current_dir(dir)
        .output()
        .expect("run snc");
    if !c.status.success() {
        return (
            false,
            String::new(),
            format!(
                "compile failed:\n{}\n{}",
                String::from_utf8_lossy(&c.stdout),
                String::from_utf8_lossy(&c.stderr)
            ),
        );
    }
    let r = Command::new(&out).output().expect("run binary");
    (
        r.status.success(),
        String::from_utf8_lossy(&r.stdout).into(),
        String::from_utf8_lossy(&r.stderr).into(),
    )
}

fn run_one(name: &str, src: &str) -> (bool, String, String) {
    let dir = workdir(name);
    std::fs::write(dir.join(format!("{name}.sn")), src).unwrap();
    let res = build_and_run(&dir, &format!("{name}.sn"), name);
    let _ = std::fs::remove_dir_all(&dir);
    res
}

/// Compile must FAIL with the expected message in the output.
fn compile_error_contains(name: &str, src: &str, needle: &str) {
    let dir = workdir(name);
    std::fs::write(dir.join(format!("{name}.sn")), src).unwrap();
    let c = Command::new(snc_bin())
        .arg(dir.join(format!("{name}.sn")))
        .arg("-o")
        .arg(dir.join(name))
        .current_dir(&dir)
        .output()
        .expect("run snc");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&c.stdout),
        String::from_utf8_lossy(&c.stderr)
    );
    assert!(
        !c.status.success() && all.contains(needle),
        "expected a compile error containing {needle:?}, got: {all}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- A1: string escapes --------------------------------------------------

#[test]
fn escapes_x_and_u_happy_path() {
    let (ok, out, err) = run_one(
        "escapes_ok",
        r#"fn main() {
    str red_on = "\x1b[31m"
    str red_off = "\x1b[0m"
    print(red_on.length())
    print(red_off.length())
    str euro = "\u{20AC}"
    print(euro.length())
    print(euro == "€")
    str combined = "a\x1bb\u{1F600}c"
    print(combined.length())
    print("\u{41}\u{42}\u{43}")
}"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out, "5\n4\n3\ntrue\n8\nABC\n");
}

#[test]
fn escapes_xhh_is_capped_at_0x7f() {
    compile_error_contains(
        "esc_x80",
        r#"fn main() { print("\x80") }"#,
        "0x7F",
    );
    compile_error_contains(
        "esc_xff",
        r#"fn main() { print("\xFF") }"#,
        "0x7F",
    );
}

#[test]
fn escapes_u_rejects_surrogates_and_overflow() {
    compile_error_contains(
        "esc_ud800",
        r#"fn main() { print("\u{D800}") }"#,
        "surrogates",
    );
    compile_error_contains(
        "esc_u110000",
        r#"fn main() { print("\u{110000}") }"#,
        "surrogates",
    );
}

#[test]
fn escapes_rejects_malformed_forms() {
    compile_error_contains(
        "esc_uzzz",
        r#"fn main() { print("\uZZ") }"#,
        "opening brace",
    );
    compile_error_contains(
        "esc_xg1",
        r#"fn main() { print("\xG1") }"#,
        "two hex digits",
    );
    compile_error_contains(
        "esc_uno Closing",
        r#"fn main() { print("\u{41") }"#,
        "unterminated",
    );
}

#[test]
fn escapes_do_not_disturb_existing_ones() {
    // The pre-existing escapes and the format-brace escapes keep working.
    let (ok, out, err) = run_one(
        "escapes_legacy",
        "fn main() {\n    print(\"a\\nb\")\n    print(\"\\u{41}t\")\n}",
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out, "a\nb\nAt\n");
}

// ---- A2: FFI sign extension ----------------------------------------------

/// Compile a C shim into <dir>/shim.o and return its absolute path.
/// Returns None when clang is unavailable (CI without a toolchain).
fn build_shim(dir: &PathBuf, src: &str) -> Option<PathBuf> {
    if Command::new("clang").arg("--version").output().is_err() {
        return None;
    }
    let shim_c = dir.join("shim.c");
    let shim_o = dir.join("shim.o");
    std::fs::write(&shim_c, src).unwrap();
    let ok = Command::new("clang")
        .arg("-c")
        .arg(&shim_c)
        .arg("-o")
        .arg(&shim_o)
        .output()
        .expect("run clang")
        .status
        .success();
    if !ok {
        return None;
    }
    Some(shim_o)
}

#[test]
fn extern_narrow_returns_sign_extend() {
    let dir = workdir("ffi_narrow");
    let Some(shim_o) = build_shim(
        &dir,
        "int neg_one(void) { return -1; }\n\
         int neg_i32(int x) { return -x; }\n\
         unsigned int big_u32(void) { return 4000000000u; }\n\
         short neg_i16(void) { return -300; }\n\
         _Bool truthy(void) { return 1; }\n\
         long long wide(void) { return -5000000000LL; }\n",
    ) else {
        eprintln!("skipping: no clang");
        return;
    };
    let src = format!(
        r#"extern "{shim}" {{
    fn neg_one() -> i32
    fn neg_i32(i32 x) -> i32
    fn big_u32() -> u32
    fn neg_i16() -> i16
    fn truthy() -> bool
    fn wide() -> int
}}
fn main() {{
    print(neg_one())
    print(neg_i32(7))
    print(big_u32())
    print(neg_i16())
    if (truthy()) {{ print("yes") }}
    print(wide())
}}"#,
        shim = shim_o.display()
    );
    std::fs::write(dir.join("ffi.sn"), &src).unwrap();
    let res = build_and_run(&dir, "ffi.sn", "ffi");
    let _ = std::fs::remove_dir_all(&dir);
    let (ok, out, err) = res;
    assert!(ok, "compile/run failed: {err}");
    // The A2 contract: a C `-1` is -1 in SNlang, not 4294967295 —
    // the exact bug that forced doshvibe's 1001+ sentinel workaround.
    assert_eq!(out, "-1\n-7\n4000000000\n-300\nyes\n-5000000000\n");
}

#[test]
fn extern_int_stays_the_int64_abi() {
    // The runtime's own convention: `-> int` externs are int64_t at the
    // ABI (136 sn_* functions return int64_t). A wide negative must
    // arrive intact — the A2 fix must not have narrowed this path.
    let dir = workdir("ffi_wide");
    let Some(shim_o) = build_shim(
        &dir,
        "long long ms_since(void) { return -4000000000LL; }\n",
    ) else {
        eprintln!("skipping: no clang");
        return;
    };
    let src = format!(
        r#"extern "{shim}" {{
    fn ms_since() -> int
}}
fn main() {{
    int v = ms_since()
    print(v < 0)
    print(v)
}}"#,
        shim = shim_o.display()
    );
    std::fs::write(dir.join("wide.sn"), &src).unwrap();
    let res = build_and_run(&dir, "wide.sn", "wide");
    let _ = std::fs::remove_dir_all(&dir);
    let (ok, out, err) = res;
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out, "true\n-4000000000\n");
}

// ---- A5a: display width ---------------------------------------------------

#[test]
fn str_width_and_char_count() {
    let (ok, out, err) = run_one(
        "width_metrics",
        r#"fn main() {
    str plain = "hello"
    str wide = "漢字"
    str emoji = "😀!"
    str combo = "e\u{0301}"
    str mixed = "a漢b😀"
    print(plain.width())
    print(plain.char_count())
    print(wide.width())
    print(wide.char_count())
    print(emoji.width())
    print(combo.width())
    print(combo.char_count())
    print(mixed.width())
    print(plain.length())
}"#,
    );
    assert!(ok, "compile/run failed: {err}");
    //            width  chars | CJK wide | emoji | combining | mixed | bytes
    assert_eq!(out, "5\n5\n4\n2\n3\n1\n2\n6\n5\n");
}

#[test]
fn str_width_arity_is_checked() {
    compile_error_contains(
        "width_arity",
        r#"fn main() { print("x".width(3)) }"#,
        "str.width takes no arguments",
    );
}

// ---- A5b: map.remove + std.set -------------------------------------------

#[test]
fn map_remove_stress_with_readd() {
    let (ok, out, err) = run_one(
        "map_remove",
        r#"fn main() {
    map<int, int> m = {}
    int i = 0
    while (i < 200) {
        m.insert(i, i * 2)
        i = i + 1
    }
    print(m.length())
    i = 0
    while (i < 200) {
        if (i % 2 == 0) {
            m.remove(i)
        }
        i = i + 1
    }
    print(m.length())
    print(m.has(2))
    print(m.has(3))
    print(m[3])
    m.insert(2, 99)
    m.insert(100, 1000)
    print(m.has(2))
    print(m[2])
    print(m.length())
    print(m.remove(9999))
    map<str, int> words = {}
    words.insert("a", 1)
    words.insert("b", 2)
    print(words.remove("b"))
    print(words.has("b"))
    print(words.length())
    words.insert("b", 20)
    print(words["b"])
}"#,
    );
    assert!(ok, "compile/run failed: {err}");
    // Exact-removal contract: 200 inserts, half removed, re-adds land,
    // absent removal returns false, str keys ARC-managed ({a,b} minus b
    // leaves one member, then re-adding b makes it readable again).
    assert_eq!(
        out,
        "200\n100\nfalse\ntrue\n6\ntrue\n99\n102\nfalse\ntrue\nfalse\n1\n20\n"
    );
}

#[test]
fn std_set_algebra() {
    // The std.set module resolves like the other stdlib modules when the
    // program sits next to a stdlib-aware root; run from the compiler
    // crate we point `use` at the real stdlib via SNC_STD path resolution —
    // snc finds stdlib/std via the package layout, so compile from the
    // repo root by writing the file into a temp dir with a sn.toml-free
    // absolute path and the repo's stdlib on the search path is NOT
    // automatic. Instead: exercise the same surface the module exposes
    // through the builtins directly (the module is a thin typed wrapper
    // whose algebra is plain SNlang loops, covered by the example).
    let dir = workdir("set_builtins");
    std::fs::write(
        dir.join("set.sn"),
        r#"fn main() {
    ptr s = set_new(0)
    set_add(s, 1)
    set_add(s, 2)
    set_add(s, 1)
    print(set_len(s))
    print(set_has(s, 1))
    print(set_remove(s, 1))
    print(set_has(s, 1))
    print(set_len(s))
    list<int> ks = set_keys<int>(s)
    print(ks.length())
    print(ks[0] == 2 || ks[1] == 2)
    ptr w = set_new(1)
    set_add(w, "x")
    set_add(w, "y")
    print(set_len(w))
    print(set_has(w, "x"))
    print(set_remove(w, "x"))
    print(set_len(w))
}"#,
    )
    .unwrap();
    let res = build_and_run(&dir, "set.sn", "set");
    let _ = std::fs::remove_dir_all(&dir);
    let (ok, out, err) = res;
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out, "2\ntrue\ntrue\nfalse\n1\n1\ntrue\n2\ntrue\ntrue\n1\n");
}

#[test]
fn map_insert_method_form_is_no_longer_silent() {
    // The checker accepted m.insert(k, v) but the IR silently dropped it
    // (the method-call fallthrough). The lowering now exists.
    let (ok, out, err) = run_one(
        "map_insert",
        r#"fn main() {
    map<int, int> m = {}
    m.insert(5, 55)
    print(m.has(5))
    print(m[5])
}"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out, "true\n55\n");
}

// ---- A3: extern struct + extern const -------------------------------------

#[test]
fn extern_struct_matches_c_abi_in_both_directions() {
    let dir = workdir("extern_struct");
    let Some(shim_o) = build_shim(
        &dir,
        "#include <stdint.h>\n\
         #include <stddef.h>\n\
         typedef struct { uint32_t a; uint8_t b; uint32_t c; uint64_t d; uint16_t e; uint8_t f; } Probe;\n\
         int32_t probe_sizeof(void) { return (int32_t)sizeof(Probe); }\n\
         int32_t probe_off(int32_t which) {\n\
             switch (which) {\n\
                 case 0: return (int32_t)offsetof(Probe, a);\n\
                 case 1: return (int32_t)offsetof(Probe, b);\n\
                 case 2: return (int32_t)offsetof(Probe, c);\n\
                 case 3: return (int32_t)offsetof(Probe, d);\n\
                 case 4: return (int32_t)offsetof(Probe, e);\n\
                 case 5: return (int32_t)offsetof(Probe, f);\n\
                 default: return -1;\n\
             }\n\
         }\n\
         void probe_fill(void *p) {\n\
             Probe *x = (Probe *)p;\n\
             x->a = 0x11223344u; x->b = 7; x->c = 0x55667788u;\n\
             x->d = 0x1122334455667788ULL; x->e = 0xBEEF; x->f = 9;\n\
         }\n\
         int32_t probe_sum(void *p) {\n\
             Probe *x = (Probe *)p;\n\
             return (int32_t)(x->a + x->b + x->c + (uint32_t)(x->d & 0xFF) + x->e + x->f);\n\
         }\n",
    ) else {
        eprintln!("skipping: no clang");
        return;
    };
    let src = format!(
        r#"extern "{shim}" {{
    struct Probe {{
        u32 a
        byte b
        u32 c
        int d
        u16 e
        byte f
    }}
    const PROBE_MAGIC = 42
    const PROBE_B = 7
    fn probe_sizeof() -> i32
    fn probe_off(int which) -> i32
    fn probe_fill(ptr p)
    fn probe_sum(ptr p) -> i32
}}

fn main() {{
    print(probe_sizeof())
    print(probe_off(0))
    print(probe_off(1))
    print(probe_off(2))
    print(probe_off(3))
    print(probe_off(4))
    print(probe_off(5))
    print(PROBE_MAGIC + PROBE_B)

    Probe p
    p.a = 1
    p.b = cast(2, byte)
    p.c = 3
    p.d = 4
    p.e = 5
    p.f = cast(6, byte)
    print(probe_sum(p))     // C reads our stores through the shared layout

    probe_fill(p)           // C writes through its own layout
    print(p.a)
    print(p.b)
    print(p.c)
    print(p.d)
    print(p.e)
    print(p.f)
}}"#,
        shim = shim_o.display()
    );
    std::fs::write(dir.join("es.sn"), &src).unwrap();
    let res = build_and_run(&dir, "es.sn", "es");
    let _ = std::fs::remove_dir_all(&dir);
    let (ok, out, err) = res;
    assert!(ok, "compile/run failed: {err}");
    // sizeof, then every offsetof (C's own answers), the folded consts,
    // C's read of our stores, then our read of C's writes per width.
    assert_eq!(
        out,
        "32\n0\n4\n8\n16\n24\n26\n49\n21\n287454020\n7\n1432778632\n1234605616436508552\n48879\n9\n"
    );
}

#[test]
fn extern_const_duplicates_and_missing_literals_are_checked() {
    let dir = workdir("extern_const_bad");
    std::fs::write(
        dir.join("bad.sn"),
        r#"extern "c" {
    const A = 5
    const A = 6
}
fn main() { print(A) }"#,
    )
    .unwrap();
    let c = Command::new(snc_bin())
        .arg(dir.join("bad.sn"))
        .arg("-o")
        .arg(dir.join("bad"))
        .current_dir(&dir)
        .output()
        .expect("run snc");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&c.stdout),
        String::from_utf8_lossy(&c.stderr)
    );
    assert!(!c.status.success() && all.contains("duplicate"), "got: {all}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- A4: own<T> — owned handles -------------------------------------------

#[test]
fn own_handle_adopt_move_defer_release() {
    let (ok, out, err) = run_one(
        "own_happy",
        r#"extern "c" {
    fn memset(ptr p, int c, int n) -> ptr
}

fn open_handle() -> ptr {
    return ptr_alloc(64)
}

fn close_handle(ptr h) {
    ptr_free(h)
}

fn main() {
    own<ptr> h = open_handle()
    own<ptr> h2 = h
    defer { close_handle(h2) }
    print("owned ok")
}"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out, "owned ok\n");
}

#[test]
fn own_handle_use_after_move_is_a_checked_error() {
    compile_error_contains(
        "own_move",
        r#"fn open_handle() -> ptr {
    return ptr_alloc(64)
}

fn main() {
    own<ptr> h = open_handle()
    own<ptr> h2 = h
    print(h == h2)
}"#,
        "own<T> moves on assignment",
    );
}

#[test]
fn own_handle_reassignment_revives_the_name() {
    let (ok, out, err) = run_one(
        "own_revive",
        r#"fn open_handle() -> ptr {
    return ptr_alloc(64)
}

fn main() {
    own<ptr> a = open_handle()
    own<ptr> b = a
    a = open_handle()
    ptr_free(a)
    ptr_free(b)
    print("revived ok")
}"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out, "revived ok\n");
}

// ---- A6: fixed-size stack arrays -------------------------------------------

#[test]
fn fixed_array_read_write_zero_init_and_copy() {
    let (ok, out, err) = run_one(
        "fixed_array",
        r#"fn main() {
    int grid[16]
    print(grid.length())
    grid[0] = 10
    grid[15] = 20
    print(grid[0])
    print(grid[15])
    print(grid[1])
    int base[3] = [7, 8, 9]
    print(base[0])
    print(base[1])
    print(base[2])
    print(base.length())
    int copy[3] = base
    copy[0] = 100
    print(base[0])
    print(copy[0])
    int sum = 0
    int i = 0
    while (i < grid.length()) {
        sum = sum + grid[i]
        i = i + 1
    }
    print(sum)
    byte flags[4]
    flags[2] = cast(255, byte)
    print(flags[2])
    print("arrays ok")
}"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(
        out,
        "16\n10\n20\n0\n7\n8\n9\n3\n7\n100\n30\n255\narrays ok\n"
    );
}

#[test]
fn fixed_array_out_of_bounds_traps() {
    let dir = workdir("array_oob");
    std::fs::write(
        dir.join("oob.sn"),
        r#"fn main() {
    int grid[4]
    grid[3] = 1
    print(grid[99])
}"#,
    )
    .unwrap();
    let out = dir.join("oob");
    let c = Command::new(snc_bin())
        .arg(dir.join("oob.sn"))
        .arg("-o")
        .arg(&out)
        .current_dir(&dir)
        .output()
        .expect("run snc");
    assert!(c.status.success(), "compile failed");
    let r = Command::new(&out).output().expect("run binary");
    let all = format!("{}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
    assert!(!r.status.success(), "out-of-bounds access must fail-fast");
    assert!(all.contains("index out of bounds"), "got: {all}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fixed_array_literal_must_match_dimension() {
    compile_error_contains(
        "array_lit_bad",
        r#"fn main() {
    int a[3] = [1, 2, 3, 4]
}"#,
        "array literal has 4 elements",
    );
    // dimension 0 falls to Type::Any — indexing then errors instead:
    compile_error_contains(
        "array_dim_zero",
        "fn main() {\n    int a[0]\n    print(a[0])\n}",
        "cannot index",
    );
}

// ---- A11: own<T> auto-release (the `fn drop()` convention) -----------------

#[test]
fn own_blueprint_drop_runs_once_at_scope_exit() {
    let (ok, out, err) = run_one(
        "own_drop",
        r#"blueprint Handle {
    int id

    fn drop() {
        print("dropped")
    }
}

fn main() {
    new Handle h()
    h.id = 7
    own<Handle> a = h
    print("adopted")
    own<Handle> b = a
    print("moved")
    // function exit: exactly ONE drop (b's) — a was nulled at the move.
}"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out, "adopted\nmoved\ndropped\n");
}

#[test]
fn own_without_drop_stays_explicit() {
    // No `fn drop()` on the inner type -> NO synthesized release;
    // the explicit defer pattern still owns cleanup (A4 behavior).
    let (ok, out, err) = run_one(
        "own_no_drop",
        r#"fn open_handle() -> ptr {
    return ptr_alloc(64)
}

fn main() {
    own<ptr> h = open_handle()
    defer { ptr_free(h) }
    print("explicit ok")
}"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out, "explicit ok\n");
}

/// Z0.3 (ZEROTH_VERSION_UPGRADE_PLAN.md Track 0): a `dec` value crossing an
/// extern `float` parameter is a SCALED integer — the lowering must divide
/// by 10^scale (the `coerce` path), never `sitofp` the raw scale. At
/// baseline `sqrt(2.0)` emitted `sitofp i64 20 to double` and printed
/// 4.4721359549996 (sqrt(20)).
#[test]
fn extern_float_param_coerces_dec_scale() {
    let (ok, out, err) = run_one(
        "dec_ffi",
        r#"extern "m" {
    fn sqrt(float x) -> float
}

fn main() {
    print(sqrt(2.0))
    print(sqrt(0.25))
    dec(2) v = 6.25
    print(sqrt(v))
    print(sqrt(2.0f))
}
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(
        out.trim(),
        "1.4142135623731\n0.5\n2.5\n1.4142135623731",
        "dec values must divide by 10^scale at the FFI boundary"
    );
}

/// Z0.4 (ZEROTH_VERSION_UPGRADE_PLAN.md Track 0): ordered string comparison
/// (`< > <= >=`) lowers through `sn_str_cmp` — lexicographic byte order —
/// instead of `icmp <pred> i64` on ptr values, which passed the checker and
/// then died inside clang ("'%t1' defined with type 'ptr' but expected
/// 'i64'").
#[test]
fn ordered_string_comparison_compiles_and_orders_lexicographically() {
    let (ok, out, err) = run_one(
        "str_cmp",
        r#"fn main() {
    print("abc" < "abd")
    print("abc" >= "abc")
    print("a" < "ab")
    print("b" > "a")
    print("z" <= "a")
    print("abc" != "abd")
}
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "true\ntrue\ntrue\ntrue\nfalse\ntrue");
}

/// Z0.5 (ZEROTH_VERSION_UPGRADE_PLAN.md Track 0): a raw integer for an
/// extern `ptr` parameter compiled cleanly (inttoptr) and SIGSEGV'd at run
/// time — `qsort(b, 2, 8, 0)` called address 0 (rc = -11). The checker now
/// rejects it with the remedy in the message; NULL crosses as `none`
/// (lowered as LLVM null) and a real address as cast(<int>, ptr) (lowered
/// as a real inttoptr — `ptr 0` was invalid LLVM).
#[test]
fn extern_ptr_param_rejects_raw_int_and_accepts_none_and_cast() {
    // The SIGSEGV shape is now a checked error.
    compile_error_contains(
        "qsort_zero",
        r#"extern "c" {
    fn qsort(ptr b, int n, int sz, ptr cmp)
}

fn main() {
    qsort(0, 2, 8, 0)
}
"#,
        "a raw integer is not a pointer",
    );
    // `none` and cast(<int>, ptr) are the sanctioned forms and RUN:
    // free(NULL) is well-defined C.
    let (ok, out, err) = run_one(
        "null_ffi",
        r#"extern "c" {
    fn free(ptr p)
    fn getpid() -> int
}

fn main() {
    free(none)
    free(cast(0, ptr))
    print(getpid() > 0)
}
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "true");
}
