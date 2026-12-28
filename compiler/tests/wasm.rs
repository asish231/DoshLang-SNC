//! End-to-end verification of `snc --target=wasm32 --no-runtime` and the
//! pure-SNlang WebAssembly runtime (`project/os/runtime.sn`).

use snc::driver::{compile, CompileOptions};
use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn wasm_opts(input: PathBuf, output: PathBuf) -> CompileOptions {
    CompileOptions {
        input,
        output: Some(output),
        emit_llvm: false,
        target: Some("wasm32".into()),
        clang: "clang".into(),
        opt: "2".into(),
        poison: false,
        libs: Vec::new(),
        coverage: false,
        freestanding: false,
        no_runtime: true,
        wasm_initial_memory: Some(16 * 1024 * 1024),
        debug_info: false,
        certify: false,
                ratchet: false,
    }
}

#[test]
fn wasm32_no_runtime_exports_and_hal_imports() {
    let dir = std::env::temp_dir().join(format!("snc-wasm-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let src = dir.join("mini.sn");
    let out = dir.join("mini.wasm");
    std::fs::write(
        &src,
        r#"extern "hal" {
    fn hal_log(int lvl, ptr p, int len)
}

@export("boot")
fn boot() -> int {
    raw_init_globals()
    ptr hb = wasm_heap_base()
    raw_store_u8(hb, 0, 79)
    raw_store_u8(hb, 1, 75)
    hal_log(1, hb, 2)
    return 42
}
"#,
    )
    .unwrap();

    let res = compile(&wasm_opts(src, out.clone())).expect("wasm32 compile");
    let bytes = std::fs::read(res.binary.as_ref().unwrap()).expect("read wasm");
    assert_eq!(&bytes[0..4], b"\0asm");

    if Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let js = format!(
            "const fs = require('fs');\n\
             let mem;\n\
             WebAssembly.instantiate(fs.readFileSync({:?}), {{\n\
               hal: {{\n\
                 hal_log(lvl, p, len) {{\n\
                   console.log('LOG:' + Buffer.from(mem.buffer, p, Number(len)).toString('utf8'));\n\
                 }}\n\
               }}\n\
             }}).then(r => {{\n\
               mem = r.instance.exports.memory;\n\
               console.log('RET:' + r.instance.exports.boot());\n\
             }});\n",
            out.to_string_lossy()
        );
        let run = Command::new("node").args(["-e", &js]).output().expect("node");
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(stdout.contains("LOG:OK"), "{stdout}");
        assert!(stdout.contains("RET:42"), "{stdout}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn wasm32_pure_sn_runtime_smoke() {
    let root = repo_root();
    let rt = root.join("project/os/runtime.sn");
    if !rt.exists() {
        return;
    }
    let dir = root.join("project/.tmp_wasm_test");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let src = dir.join("smoke.sn");
    let out = dir.join("smoke.wasm");
    std::fs::write(
        &src,
        r#"use os.runtime
use os.hal

@export("smoke")
fn smoke() -> int {
    raw_init_globals()
    str s = "sn" + "os"
    print(s)
    list<int> xs = [5, 10, 15]
    xs.push(20)
    map<str, int> m = {"a": 100, "b": 200}
    m["c"] = 300
    return xs[0] + xs[3] + m["c"] + s.length()
}
"#,
    )
    .unwrap();

    let res = compile(&wasm_opts(src, out.clone())).expect("pure-SN runtime compile");
    let bytes = std::fs::read(res.binary.as_ref().unwrap()).expect("read wasm");
    assert_eq!(&bytes[0..4], b"\0asm");

    if Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let js = format!(
            "const fs = require('fs');\n\
             let mem;\n\
             const noop = () => 0n;\n\
             WebAssembly.instantiate(fs.readFileSync({:?}), {{\n\
               hal: {{\n\
                 hal_now_ms: () => 1n,\n\
                 hal_random_u64: () => 2n,\n\
                 hal_log: (l, p, n) => console.log('SN:' + Buffer.from(mem.buffer, p, Number(n)).toString('utf8')),\n\
                 hal_panic: (p, n) => {{ throw new Error(Buffer.from(mem.buffer, p, Number(n)).toString('utf8')); }},\n\
                 hal_fb_present: noop, hal_poll_input: noop, hal_fs_op: noop, hal_fs_poll: noop,\n\
                 hal_net_op: noop, hal_net_poll: noop, hal_dev_op: noop, hal_dev_poll: noop,\n\
                 hal_audio_write: noop, hal_spawn_worker: noop, hal_kill_worker: noop,\n\
                 hal_ipc_send: noop, hal_ipc_poll: noop, hal_clipboard_write: noop,\n\
                 hal_clipboard_read: noop, hal_download_file: noop, hal_compile_sn: noop, hal_compile_poll: noop\n\
               }}\n\
             }}).then(r => {{\n\
               mem = r.instance.exports.memory;\n\
               console.log('RET:' + r.instance.exports.smoke());\n\
             }});\n",
            out.to_string_lossy()
        );
        let run = Command::new("node").args(["-e", &js]).output().expect("node");
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(stdout.contains("SN:snos"), "{stdout}");
        assert!(stdout.contains("RET:329"), "{stdout}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
