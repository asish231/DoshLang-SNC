//! Regression tests for the 2026-12-19 bug-fix pass:
//!   * `super.m()` in return position (parser starts_expr + void return)
//!   * contract tables keyed per function definition (no cross-module bleed)
//!   * constructor model (named/positional args, create forwarding, static factory)
//!   * function-scoped, dynamic defer / errdefer
//!   * build cache invalidates when a linked `.o` shim changes
use std::path::PathBuf;
use std::process::Command;

fn snc_bin() -> PathBuf {
    env!("CARGO_BIN_EXE_snc").into()
}

fn workdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("snc-fix-{}-{}", name, std::process::id()));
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

#[test]
fn super_call_in_return_position() {
    let (ok, out, err) = run_one(
        "super_ret",
        r#"
blueprint Animal {
    open str species
    open int legs
    open fn describe() -> str {
        return "Animal with {self.legs} legs"
    }
}
blueprint Dog from Animal {
    open str breed
    open fn describe() -> str {
        return super.describe() + " (" + self.breed + ")"
    }
}
fn main() {
    new Dog d(species: "Canine", legs: 4, breed: "Labrador")
    print(d.describe())
}
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "Animal with 4 legs (Labrador)");
}

#[test]
fn super_call_in_return_position_of_void_method() {
    let (ok, out, err) = run_one(
        "super_void",
        r#"
blueprint A {
    fn v() { print("A.v") }
}
blueprint B from A {
    fn v() { return super.v() }
}
fn main() {
    new B b()
    b.v()
}
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "A.v");
}

#[test]
fn contracts_do_not_bleed_across_modules() {
    let dir = workdir("contract_mods");
    std::fs::write(
        dir.join("a.sn"),
        r#"
fn helper(int x) -> int requires(0 <= x and x <= 100) ensures(0 <= result and result <= 100) {
    return x
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("b.sn"),
        r#"
fn helper(int x) -> int {
    return x + 1
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.sn"),
        r#"
use a
use b
fn main() {
    print(a.helper(5))
    print(b.helper(-7))
}
"#,
    )
    .unwrap();
    let (ok, out, err) = build_and_run(&dir, "main.sn", "main");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "5\n-6");
}

#[test]
fn contract_name_collision_with_stdlib_is_isolated() {
    let (ok, out, err) = run_one(
        "contract_std",
        r#"
use std.math

fn clamp(int x) -> int requires(0 <= x and x <= 100) ensures(0 <= result and result <= 100) {
    return x
}

fn main() {
    print(clamp(50))
    print(math.clamp(-5, -10, 10))
}
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "50\n-5");
}

#[test]
fn constructor_named_positional_and_create_forwarding() {
    let (ok, out, err) = run_one(
        "ctor",
        r#"
blueprint User {
    str name
    str email
    int age
    fn create(str name, str email, int age) {
        self.name = name
        self.email = email
        self.age = age
    }
    fn greet() -> str { return "Hi, I'm " + self.name }
    fn isAdult() -> bool { return (self.age >= 18) }
}
blueprint Node {
    int data
    int next = -1
    fn create(int data) { self.data = data }
}
blueprint Box {
    int val = 0
    fn create(int v, int mul = 2) { self.val = v * mul }
}
blueprint Buffer {
    int cap = 8
    static fn create(int cap) -> Buffer {
        new Buffer b()
        b.cap = cap
        return b
    }
}
fn main() {
    new User alice(name: "Alice", email: "a@mail.com", age: 25)
    print(alice.greet())
    print(alice.isAdult())
    new Node n(10)
    print(n.data)
    new Box b(v: 5, mul: 3)
    print(b.val)
    new Box d(7)
    print(d.val)
    new Buffer big(64)
    print(big.cap)
    new Buffer small()
    print(small.cap)
}
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "Hi, I'm Alice\ntrue\n10\n15\n14\n64\n8");
}

#[test]
fn constructor_rejects_bad_positional_args() {
    let dir = workdir("ctor_bad");
    std::fs::write(
        dir.join("bad.sn"),
        r#"
blueprint P { int x  str name }
fn main() { new P p("wrong", 99) }
"#,
    )
    .unwrap();
    let out = dir.join("bad");
    let c = Command::new(snc_bin())
        .arg(dir.join("bad.sn"))
        .arg("-o")
        .arg(&out)
        .current_dir(&dir)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!c.status.success(), "mismatched positional args must be rejected");
    let err = String::from_utf8_lossy(&c.stderr);
    assert!(err.contains("constructor field type mismatch"), "stderr: {err}");
}

#[test]
fn defer_is_dynamic_and_function_scoped() {
    let (ok, out, err) = run_one(
        "defer_sem",
        r#"
fn main() {
    if (true) {
        defer { print("d-true") }
        print("body")
    }
    if (false) {
        defer { print("never") }
    }
    for (int i = 0, i < 3, i += 1) {
        defer { print("loop {i}") }
    }
    print("after")
}
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "body\nafter\nloop 2\nloop 1\nloop 0\nd-true");
}

#[test]
fn cache_invalidates_when_linked_object_changes() {
    // Needs clang to build a tiny shim; skip where it is unavailable.
    let has_clang = Command::new("clang").arg("--version").output().is_ok();
    if !has_clang {
        return;
    }
    let dir = workdir("cache_obj");
    let shim_c = dir.join("shim.c");
    let shim_o = dir.join("shim.o");
    std::fs::write(&shim_c, "int dv_val(void) { return 11; }\n").unwrap();
    let ok = Command::new("clang")
        .arg("-c")
        .arg(&shim_c)
        .arg("-o")
        .arg(&shim_o)
        .status()
        .unwrap()
        .success();
    assert!(ok, "clang failed to build the shim");
    std::fs::write(
        dir.join("m.sn"),
        format!(
            "extern \"{}\" {{\n    fn dv_val() -> int\n}}\nfn main() {{\n    print(dv_val())\n}}\n",
            shim_o.display()
        ),
    )
    .unwrap();
    let (ok1, out1, err1) = build_and_run(&dir, "m.sn", "m");
    assert!(ok1, "{err1}");
    assert_eq!(out1.trim(), "11");
    // Rebuild the shim with a different value: the cached binary must NOT be reused.
    std::fs::write(&shim_c, "int dv_val(void) { return 22; }\n").unwrap();
    assert!(Command::new("clang")
        .arg("-c")
        .arg(&shim_c)
        .arg("-o")
        .arg(&shim_o)
        .status()
        .unwrap()
        .success());
    let (ok2, out2, err2) = build_and_run(&dir, "m.sn", "m");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok2, "{err2}");
    assert_eq!(out2.trim(), "22", "stale binary served from the cache");
}

// ---------------------------------------------------------------------------
// Second pass (2026-12-19): defects found by an independent red-team audit of
// the first pass. D1/D2/D7/D9 were regressions introduced by that pass.
// ---------------------------------------------------------------------------

/// D1: dynamic defer lowers to runtime closures, so a freestanding build needs
/// `sn_defer_*` and `sn_clos_*` in runtime_freestanding.c. Without them every
/// `--freestanding` program using `defer` failed to link.
#[test]
fn defer_links_in_freestanding_mode() {
    let dir = workdir("defer_fs");
    std::fs::write(
        dir.join("defer_fs.sn"),
        r#"
fn main() {
    defer { print("bye") }
    print("hi")
}
"#,
    )
    .unwrap();
    let out = dir.join("defer_fs");
    let c = Command::new(snc_bin())
        .arg(dir.join("defer_fs.sn"))
        .arg("-o")
        .arg(&out)
        .arg("--freestanding")
        .current_dir(&dir)
        .output()
        .expect("run snc");
    let err = String::from_utf8_lossy(&c.stderr).into_owned();
    assert!(c.status.success(), "freestanding defer must link: {err}");
    let r = Command::new(&out).output().expect("run");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(String::from_utf8_lossy(&r.stdout).trim(), "hi\nbye");
}

/// D2: the defer-mark alloca used a hardcoded `%v_dmark`, which collided with
/// a user parameter of the same name.
#[test]
fn defer_mark_does_not_collide_with_a_param() {
    let (ok, out, err) = run_one(
        "dmark",
        r#"
fn f(int dmark) {
    defer { print("d") }
    print(dmark)
}
fn main() { f(3) }
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "3\nd");
}

/// D3/D4: `create` parameters must each be bound exactly once, and a
/// parameter with no default may not be silently zero-filled.
#[test]
fn constructor_rejects_unbound_and_double_bound_create_params() {
    let dir = workdir("ctor_bound");
    let cases = [
        (
            "unbound.sn",
            "blueprint T { int a\n  fn create(int x, int y = 2) { self.a = x + y } }\nfn main() { new T t(y: 9) }\n",
            "missing argument for 'T.create' parameter 'x'",
        ),
        (
            "twice.sn",
            "blueprint T { int a\n  fn create(int x, int y) { self.a = x * 100 + y } }\nfn main() { new T t(1, x: 2) }\n",
            "given twice",
        ),
        (
            "toomany.sn",
            "blueprint T { int a\n  fn create(int x) { self.a = x } }\nfn main() { new T t(1, 2, 3) }\n",
            "too many constructor arguments for 'T.create'",
        ),
    ];
    for (file, src, want) in cases {
        std::fs::write(dir.join(file), src).unwrap();
        let c = Command::new(snc_bin())
            .arg(dir.join(file))
            .arg("-o")
            .arg(dir.join("bin"))
            .current_dir(&dir)
            .output()
            .expect("run snc");
        let err = String::from_utf8_lossy(&c.stderr).into_owned();
        assert!(!c.status.success(), "{file} must be rejected");
        assert!(err.contains(want), "{file}: expected {want:?}, got: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// D5: a named argument matching both a field and a `create` parameter must be
/// type-checked against both. Checking only the field let an ill-typed `create`
/// argument reach clang as a hard type error.
#[test]
fn constructor_named_arg_is_checked_against_field_and_create_param() {
    let dir = workdir("ctor_ambig");
    std::fs::write(
        dir.join("ambig.sn"),
        "blueprint T { str a\n  fn create(int a) { print(\"create\") } }\nfn main() { new T t(a: \"hello\") }\n",
    )
    .unwrap();
    let c = Command::new(snc_bin())
        .arg(dir.join("ambig.sn"))
        .arg("-o")
        .arg(dir.join("bin"))
        .current_dir(&dir)
        .output()
        .expect("run snc");
    let err = String::from_utf8_lossy(&c.stderr).into_owned();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!c.status.success(), "ill-typed create arg must be rejected");
    assert!(
        err.contains("constructor argument type mismatch"),
        "expected a constructor diagnostic, got: {err}"
    );
}

/// D6: an `inout` parameter on `create` used to emit an i64 into a ptr
/// parameter and segfault.
#[test]
fn constructor_forwards_inout_create_params() {
    let (ok, out, err) = run_one(
        "ctor_inout",
        r#"
blueprint T {
    int a
    fn create(inout int x) { self.a = x  x = 99 }
}
fn main() {
    int v = 5
    new T t(v)
    print(t.a)
    print(v)
}
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "5\n99");
}

/// D7: `super.m()` must materialise the parent method's defaulted parameters.
/// Emitting only the written arguments produced a call with the wrong arity
/// that silently returned garbage.
#[test]
fn super_call_materialises_parent_defaults() {
    let (ok, out, err) = run_one(
        "super_defaults",
        r#"
blueprint A { fn m(int x = 5) -> int { return x * 2 } }
blueprint B from A { fn m(int x = 5) -> int { return super.m() + 1 } }
fn main() {
    new B b()
    print(b.m())
    print(b.m(3))
}
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    assert_eq!(out.trim(), "11\n11");
}

/// D9: spawn-body symbol names came from a per-function label counter, so two
/// functions each containing a `spawn` emitted the same symbol.
#[test]
fn spawn_symbols_do_not_collide_across_functions() {
    let (ok, out, err) = run_one(
        "spawn_collision",
        r#"
fn a() { spawn { print("a") } }
fn b() { spawn { print("b") } }
fn main() { a()  b() }
"#,
    );
    assert!(ok, "compile/run failed: {err}");
    // The test's point is that BOTH symbols live (a collision would emit
    // one or neither); the two green threads' print order is scheduler
    // noise, so compare as a set — the old `assert_eq!(out.trim(), "a\nb")`
    // flaked under loaded full-suite runs.
    let mut lines: Vec<&str> = out.trim().lines().collect();
    lines.sort_unstable();
    assert_eq!(lines, vec!["a", "b"], "both spawn bodies must print");
}
