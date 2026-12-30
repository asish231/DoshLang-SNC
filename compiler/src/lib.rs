pub mod ast;
pub mod check;
// P2 (CERT-KERNEL): the strict proof kernel — record types, the
// canonical format, the OID scheme, and the closure-free check steps
// (pure math + SHA-256; UNGATED: the record types must exist on
// every target because CheckDb carries the certificate ledger).
pub mod cert;
// SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε's DBM
// zone layer — the contract engine's arithmetic backbone (compile
// time only; the runtime sees just the degraded assertions).
pub mod dbm;
pub mod octagon;
pub mod toll;
pub mod caps;
pub mod warrant;
pub mod ffi_belt;
pub mod proof_ledger;
pub mod data_ledger;
pub mod chronicle;
pub mod wells_overlays;
pub mod check_codes;
pub mod merge_gate;
pub mod intake;
pub mod diag;
pub mod ecodes;
pub mod lexer;
pub mod parser;
pub mod span;
pub mod token;
pub mod types;
pub mod wasm_emit;

#[cfg(not(target_arch = "wasm32"))]
pub mod cache;
#[cfg(not(target_arch = "wasm32"))]
pub mod driver;
#[cfg(not(target_arch = "wasm32"))]
pub mod fmt;
#[cfg(not(target_arch = "wasm32"))]
pub mod map;
#[cfg(not(target_arch = "wasm32"))]
pub mod fuzz_contracts;
#[cfg(not(target_arch = "wasm32"))]
pub mod ir;
#[cfg(not(target_arch = "wasm32"))]
pub mod llvm;
#[cfg(not(target_arch = "wasm32"))]
pub mod lsp;
#[cfg(not(target_arch = "wasm32"))]
pub mod pkg;
// P2 (CERT-KERNEL): the certificate EMITTERS + the proof store —
// gated like modhash (the store's file I/O is native-only; the
// in-browser build emits nothing).
#[cfg(not(target_arch = "wasm32"))]
pub mod proof_corpus;
#[cfg(not(target_arch = "wasm32"))]
pub mod test;
#[cfg(not(target_arch = "wasm32"))]
pub mod translate;

#[cfg(target_arch = "wasm32")]
mod web_ffi {
    use std::cell::RefCell;

    thread_local! {
        static RESULT_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    #[no_mangle]
    pub extern "C" fn snc_alloc(size: usize) -> *mut u8 {
        let mut buf = Vec::<u8>::with_capacity(size.max(1));
        let ptr = buf.as_mut_ptr();
        core::mem::forget(buf);
        ptr
    }

    #[no_mangle]
    pub extern "C" fn snc_free(ptr: *mut u8, size: usize) {
        if !ptr.is_null() {
            unsafe {
                let _ = Vec::from_raw_parts(ptr, 0, size.max(1));
            }
        }
    }

    #[no_mangle]
    pub extern "C" fn snc_result_ptr() -> *const u8 {
        RESULT_BUF.with(|b| b.borrow().as_ptr())
    }

    #[no_mangle]
    pub extern "C" fn snc_result_len() -> usize {
        RESULT_BUF.with(|b| b.borrow().len())
    }

    #[no_mangle]
    pub extern "C" fn snc_compile(src_ptr: *const u8, src_len: usize) -> i32 {
        let bytes = if src_ptr.is_null() || src_len == 0 {
            &[]
        } else {
            unsafe { core::slice::from_raw_parts(src_ptr, src_len) }
        };
        let Ok(src) = core::str::from_utf8(bytes) else {
            let msg = b"input source is not valid UTF-8";
            RESULT_BUF.with(|b| {
                let mut r = b.borrow_mut();
                r.clear();
                r.extend_from_slice(msg);
            });
            return 0;
        };
        match crate::wasm_emit::compile_sn_to_wasm(src) {
            Ok(wasm) => {
                RESULT_BUF.with(|b| {
                    let mut r = b.borrow_mut();
                    r.clear();
                    r.extend_from_slice(&wasm);
                });
                1
            }
            Err(err) => {
                RESULT_BUF.with(|b| {
                    let mut r = b.borrow_mut();
                    r.clear();
                    r.extend_from_slice(err.as_bytes());
                });
                0
            }
        }
    }
}
