//! Z0.6 (ZEROTH_VERSION_UPGRADE_PLAN.md Track 0): the in-browser wasm
//! emitter (`wasm_emit::compile_sn_to_wasm`, the snc_web path) used to emit
//! the globals-init call AFTER main's body — `int G = 42; fn main() {
//! print(G) }` printed 0. The call is now the FIRST thing main's body runs.

use snc::wasm_emit::compile_sn_to_wasm;
use std::process::Command;

#[test]
fn wasm_web_initializes_globals_before_main() {
    let wasm = compile_sn_to_wasm("int G = 42\n\nfn main() {\n    print(G)\n}\n")
        .expect("in-browser wasm compile");
    assert_eq!(&wasm[0..4], b"\0asm");

    if !Command::new("node")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        eprintln!("node not found; skipping the wasm_web runtime check");
        return;
    }
    let dir = std::env::temp_dir().join(format!("snc-wasmweb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let wasm_path = dir.join("init_order.wasm");
    std::fs::write(&wasm_path, &wasm).unwrap();

    // Every import the module declares must be provided; only
    // sn_print_i64 is observed — the rest are stubs.
    let js = r#"
const fs = require('fs');
const prints = [];
const stub = (ret) => (..._a) => ret;
WebAssembly.instantiate(fs.readFileSync(process.env.WASM_PATH), {
  rt: {
    sn_str_new: stub(0), sn_str_concat: stub(0), sn_str_len: stub(0),
    sn_str_eq: stub(0), sn_str_cmp: stub(0), sn_str_from_i64: stub(0),
    sn_str_from_bool: stub(0), sn_print_str: () => {}, sn_print_bool: () => {},
    sn_print_i64: (v) => prints.push(String(v)),
    sn_list_new: stub(0), sn_list_push_i64: () => {},
    sn_list_get_i64: stub(0), sn_list_len: stub(0),
  },
  os: {
    os_print_str: () => {}, os_print_i64: () => {}, os_draw_rect: () => {},
    os_draw_text: () => {}, os_http_get: stub(0),
  },
}).then(r => {
  r.instance.exports.main();
  console.log('OUT:' + prints.join(','));
}).catch(e => { console.error('ERR:' + e); process.exit(1); });
"#;
    let out = Command::new("node")
        .arg("-e")
        .arg(js)
        .env("WASM_PATH", &wasm_path)
        .output()
        .expect("run node");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "node harness failed: {stderr}\n{stdout}"
    );
    assert_eq!(
        stdout.trim(),
        "OUT:42",
        "main must read the initialized global, not 0"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
