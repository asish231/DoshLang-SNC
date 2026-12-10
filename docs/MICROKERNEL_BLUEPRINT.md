# SNlang Microkernel Blueprint — aarch64 / QEMU `virt`

**Status:** researched & verified. Every load-bearing claim below carries evidence:
a `file:line` reference, a live command run on this machine, or an external source.
Previous drafts of this plan contained errors; they are corrected in §0.

**Scope:** a synchronous-rendezvous microkernel written in SNlang, booting bare-metal
on QEMU's `virt` machine, with user-space servers proving IPC and fault isolation.

---

## 0. Corrections from deep research

The earlier plan claimed 8 compiler blockers and ranked them. Direct verification
against the shipped compiler falsified 5 of them:

| # | Previous claim | Verified reality | Evidence |
|---|---|---|---|
| 1 | `ptr_from_int` missing — "hard blocker gating everything" | **`int_ptr()` already emits `inttoptr`.** Works today, zero compiler change | `ir.rs:4049`, `check.rs:795,8512`; live: `int_ptr(151388160)` → `%t1 = inttoptr i64 151388160 to ptr` |
| 2 | `@entry` needed; `main` mandatory | Boot stub calls `sn_fn_main()` directly; the `i32 @main(argc,argv)` wrapper is bypassed, and global initializers run as stores at the top of `sn_fn_main` | live IR: `define void @sn_fn_main()` with `store i64 90, ptr @sn_g_BASE` as first instrs |
| 3 | libc-free runtime is a "large iceberg" | Live call surface of a hello kernel is **~6 functions**: `sn_str_new`, `sn_print_str`, `sn_print_i64`, `sn_ptr_load/store(_byte)`, `sn_panic` — ~150 lines of SN | live: `sn_fn_main` calls exactly `sn_str_new`, `sn_print_i64`, `sn_print_str`; today's whole libc surface is 16 `nm -u` symbols |
| 4 | No mutable globals (`static` parse error) | Top-level `let` gives mutable globals: `let counter = 0` → `@sn_g_counter = internal global i64 0` | live test |
| 5 | `-mno-red-zone` in the aarch64 flag set | Red zone is **x86_64-only**. Correct aarch64 set: `-ffreestanding -nostdlib -fno-stack-protector -mstrict-align -mgeneral-regs-only` | clang docs; vinix `kernel/GNUmakefile` uses exactly this pipeline |
| 6 | `asm` operands needed for T0 | Not for T0: UART writes go `int_ptr` + `sn_ptr_store_byte`. Operands are needed for T1 (vectors, context switch) — the **one real compiler feature** | `parser.rs:1456-1478` (template + clobbers only) |
| 7 | mmio<T>/volatile<T> required | Unimplemented in the compiler (spec-only, 0 grep hits) but **not required**: `int_ptr` + ptr ops cover MMIO. Typing sugar can come later | grep over `compiler/src`: 0 hits |

What deep research **confirmed** as real work:

| Real remaining work | Where |
|---|---|
| `ld.lld` + `qemu-system-aarch64` not installed on this Mac | `brew install qemu llvm` (Apple's `ld64` links Mach-O only) |
| Exception vectors + context switch need asm operands or module-asm emission | M2, the single compiler feature |
| The kernel itself: MMU, EL0, svc dispatch, IPC, scheduler, CNodes | M2–M3, pure SN |
| GIC + timer preemption | T2/M4 |

---

## 1. Locked decisions (user-confirmed)

| Pillar | Decision |
|---|---|
| Arch | `kernel/arch/{aarch64,x86_64}/`; aarch64 fully built, x86_64 a compiling stub |
| Boot | `qemu-system-aarch64 -M virt -kernel <ELF>`; ELF entry, no Multiboot2/GRUB |
| Scope | T0 → T1 → T2 in order |
| Purity | Kernel logic 100% SN. `asm` inside SN counts as SN. Irreducible layer: `boot.S` (~15 lines) + `shim.s` (~12 instructions) + `kernel.ld` — the same floor every OS-in-a-language ships (vinix, Rust OSes, seL4) |
| IPC | Synchronous rendezvous, seL4-model: **no kernel message queues**, only queues of waiting threads; message = 4×u64 registers (+ cap transfer later) |
| CPUs | Uniprocessor; one global runqueue; no spinlocks |
| Authority | Per-address-space CNode, slot-indexed capabilities, no ambient authority |
| Purpose | Credibility artifact: SNlang boots a microkernel with user-space IPC |

---

## 2. Verified platform facts

### 2.1 QEMU `virt` (multi-source confirmed)
- RAM base `0x40000000`; PL011 UART `0x09000000`; GIC `0x08000000`
- `-kernel` with an ELF: QEMU loads at physical addresses and jumps to the ELF
  entry point, **not** the Linux Image protocol. `x0` = DTB address.
- CPU enters at **EL2** on `virt`; the kernel must read `CurrentEL` and drop to
  EL1 before touching EL1-only registers (TTBR0_EL1, VBAR_EL1).
- CI runs `-accel tcg` for determinism; dev may use `-accel hvf` (Apple Silicon).
  Semihosting is a TCG-era mechanism — CI uses TCG.
- Deterministic exit: semihosting `SYS_EXIT_EXTENDED (0x20)` via `hlt #0xF000`,
  `x1` → `{reason=0x20026 (ADP_Stopped_ApplicationExit), subcode=exit_code}`.
  QEMU's process exit code = subcode. Run with `-semihosting`.

### 2.2 Toolchain (live-verified on this machine)
- Apple clang 21 compiles snc-emitted LLVM IR to `aarch64-none-elf` ELF objects:
  `clang --target=aarch64-none-elf -ffreestanding -fno-stack-protector -fno-builtin -c t4.ll`
  → `ELF 64-bit LSB relocatable, ARM aarch64`. The triple-override warning is benign
  (`-Wno-override-module`, exactly what snc passes).
- `module asm` statements in a `.ll` land as real symbols in the object
  (live test: `_mystart`, `mydata` present in `nm`). This is the proven carrier for
  vector tables and low-level stubs, and it requires no compiler support beyond
  emitting text — a trivial future snc feature.
- Missing on this Mac: `qemu-system-aarch64`, `ld.lld`. `brew install qemu llvm`
  supplies both (`ld.lld` = lld's ELF flavor; selected by name, works from any host OS).
- `-mgeneral-regs-only` is aarch64-only and forbids FP/SIMD. Verified that
  integer-only SN source emits zero FP instructions → kernel code bans `float`/f64.

### 2.3 Language surface (live-verified against `snc` 0.3.x)
- Bitwise/shift fully supported: `& | ^ ~ << >>` → `and/or/xor/shl/lshr i64`
  (`ir.rs:2957-2967`, with 63-masking). Page tables are expressible today.
- `int_ptr(int) -> ptr` emits `inttoptr` (`ir.rs:4049`); `ptr_int(ptr) -> int` emits `ptrtoint`.
- Integer types: `int i8 i16 i32 u8 u16 u32 u64 byte bool`; `packed` records for exact layout.
- Top-level `let` → mutable globals `@sn_g_*`, initialized by stores at the top of
  `sn_fn_main` — calling `sn_fn_main` from the boot stub initializes them.
- String literals: `@.str.N` constant + `call ptr @sn_str_new(ptr, i64)`; Str layout
  `{rc: i64, kind: i64, len: i64, data: []}` per `runtime_freestanding.c`.
- `print(int)` → `@sn_print_i64`; `print(str)` → `@sn_print_str`. The kernel defines
  these itself in SN → `print` becomes UART output with **no compiler change**.
- `extern "lib" { fn ... }` keeps C symbol names (`strtol` stays `@strtol`).
- `--emit-llvm` exists (`main.rs:20`): the kernel build pipeline needs **no driver changes**.
- `--freestanding` rejects GC allocation at compile time
  (`E-NO-GC-IN-FREESTANDING`, verified live).
- `ptr` ops lower to **runtime calls** (`@sn_ptr_load/store*`, `ir.rs:4133-4195`) —
  not raw loads/stores. The bottom layer therefore needs 4 tiny asm shims
  (or a later snc "raw ptr" mode); see §5.
- Every `.ll` carries a preamble: ~260 `declare`s + an `external thread_local`
  `@g_tls_lanes`. Unreferenced declarations don't relocate — harmless under lld
  **unless** kernel source uses wave/pool/lane features (visible immediately at link).
- `asm "template" : clobbers` exists but has **no operands** (`parser.rs:1456`,
  `ir.rs:976` emits `~{reg}` clobbers). Operands are the M2 feature.
- Single-file global init verified; multi-file init placement is an M0 checklist item
  (mitigation: explicit `kernel_init()`).

---

## 3. Architecture

```
kernel/
├── arch/aarch64/
│   ├── boot.S        _start: CurrentEL check, EL2→EL1 drop, SP from linker sym,
│   │                          zero BSS, `bl sn_fn_main`
│   ├── shim.s        sn_ptr_load / sn_ptr_store / sn_ptr_load_byte /
│   │                 sn_ptr_store_byte  (4-instruction raw ldr/str; breaks the
│   │                 recursion an SN implementation would hit)
│   ├── kernel.ld     ENTRY(_start), . = 0x40000000, .text.boot first,
│   │                 sections: rodata data bss stack (+linker aliases)
│   ├── uart.sn       PL011 driver: int_ptr(0x09000000), FR poll, byte out
│   ├── mmu.sn        4-level tables, 4KiB granule, TTBR0_EL1/TTBR1_EL1,
│   │                 descriptor assembly with bitwise ops
│   ├── vector.S      VBAR_EL1 16-slot table (M2, module asm or operands)
│   ├── ctx.S         context save/restore: x0–x30, SP_EL0, ELR_EL1, SPSR_EL1 (M2)
│   └── syscall.sn    svc #0 entry: cap slot in x0, method in x1
├── arch/x86_64/      stub module: compiles, returns; never validated in v1
├── kobj/
│   ├── tcb.sn        state, saved context, cnode, aspace, runqueue links
│   ├── endpoint.sn   state ∈ {Idle, SendWait, RecvWait} + blocked-TCB queue
│   ├── cnode.sn      cap[] slots: {type, object, rights}, mint/revoke
│   └── aspace.sn     TTBR0 root, region map, frame allocation
├── ipc.sn            send / recv / call(+reply cap) / reply
├── sched.sn          round-robin over one runqueue (UP)
├── runtime.sn        sn_str_new, sn_print_str, sn_print_i64, sn_panic → UART;
│                     sn_retain/release = no-op (no GC frees in v1)
└── main.sn           fn main() — the kernel entry, called by boot.S

servers/              M3: serial_server (owns the only PL011 cap), echo_client
```

### Kernel object model
- **Tcb**: one per thread; blocked-on-endpoint pointer; saved user context.
- **Endpoint**: `Idle | SendWait(queue) | RecvWait(queue)` — seL4 model: message
  registers transfer directly between thread contexts at rendezvous, **zero
  kernel buffering**.
- **CNode**: per-address-space; capability = `{type, object*, rights}`; syscall args
  name a slot, never a raw object.
- **Message**: 4×u64 MRs (x2–x5 at svc), one optional cap transfer (M3).

### Syscall surface (the whole kernel API)
```
sys_send(cap_slot, m0..m3)      block until a receiver rendezvouses
sys_recv(cap_slot)              block until a sender arrives
sys_call(cap_slot, m0..m3)      send+recv fused; mints one-time reply cap
sys_reply(reply_slot, m0..m3)   consume reply cap, wake client
sys_invoke(cap_slot, method, a0..a3)   create TCB, map frame, mint/revoke cap
sys_yield()                     runqueue tail
```
Everything else — console, timer policy, filesystem, shell — is user space,
reached only through `sys_invoke` + capabilities.

### Boot flow
```
QEMU -kernel kernel.elf  (ELF entry, x0=DTB, EL2)
  → _start (boot.S): read CurrentEL; if EL2 → drop to EL1; SP := stack_top;
    zero BSS; bl sn_fn_main
  → sn_fn_main: global-init stores run first, then kernel_main logic:
    UART init → banner → M2: MMU on → first EL0 tasks → scheduler idle loop
```

---

## 4. Milestones — each gated by a command

**M0 — Toolchain & skeleton (no compiler changes)**
```
brew install qemu llvm
make kernel.elf        # snc --emit-llvm → clang -c (aarch64-none-elf) → ld.lld -T kernel.ld
```
Accept: `file kernel.elf` = ELF AArch64; `readelf -h` entry `_start`;
`nm -u kernel.elf` shows only the intentional runtime symbol set;
multi-file global-init behavior confirmed.

**M1 — T0: hello from ring 0, body in pure SN**
`runtime.sn` + `uart.sn` + `main.sn` print a banner and semihosting-exit 0.
```
qemu-system-aarch64 -M virt -cpu cortex-a53 -m 256M -accel tcg -semihosting \
  -kernel kernel.elf -serial mon:stdio -display none -no-reboot
```
Accept: serial output byte-identical to golden file; **process exit code 0**;
`-s -S` gdb attach verified once.

**M2 — T1 core (the one compiler feature lands here)**
snc: `asm` operands (`in`/`out` constraint binding) + module-asm emission.
Kernel: `mmu.sn`, EL0 task creation, `svc` dispatch, sync IPC, RR scheduler, CNodes.
Accept: two EL0 tasks complete an IPC round-trip (logged); syscall on a slot the
caller doesn't hold returns EPERM, kernel keeps running.

**M3 — T1 servers: the credibility artifact**
`serial_server` owns the PL011 capability; `echo_client` prints via IPC only.
Accept: **kill serial_server mid-transaction → echo_client gets EPIPE → kernel
survives and serves another request.** This is the demo.

**M4 — T2**
GIC-400 (`-M virt,gic-version=2`) + generic timer preemption; ramfs; VFS
server; shell over IPC. x86_64 HAL stub compiles. `mmio<T>` typing sugar optional.

---

## 5. The one compiler feature (M2): asm operands + module-asm

Today `Stmt::Asm { template, clobbers }` carries no operands — the AST, checker,
and IR have no path from an SN value into a physical register and back. T1 needs
that for: exception vector stubs, context save/restore, `msr`/`mrs` system
register access, `eret`.

Design (minimal viable):
1. Extend the grammar to `asm out("x0", a) in("x1", b) "template" : clobbers`;
   `Stmt::Asm` gains an operand list `(dir, reg, value_reg)`.
2. IR: allocate SSA temps for operands; emit LLVM inline-asm constraint strings
   (`"={x0}"`, `"{x1}"`), substituting `$N` in the template.
3. Module-asm emission: a top-level `rawasm` declaration → `module asm` lines
   (format proven live today). This alone can carry vector tables and boot stubs
   if operand work slips; both together absorb `boot.S`/`vector.S` into SN source.

Fallback if the feature slips: fixed-global context block + template-only asm
referencing linker symbols (works, ugly, already expressible).

---

## 6. Risk register (post-research)

| Risk | Severity | Mitigation |
|---|---|---|
| asm-operand feature touches lexer→parser→AST→check→ir in a 28k-line compiler with golden tests | med | module-asm fallback (proven format) unblocks M2 regardless |
| SN's runtime-call density: every str/list op is a C symbol | med | kernel code restricted to int/u64/ptr/packed records; no lists, no str building beyond literals |
| `@g_tls_lanes` thread_local preamble if wave/pool/lane used in kernel source | low | ban those features in kernel code; lld fails loudly at link if violated |
| Multi-file global initializers unverified | low | explicit `kernel_init()`; verify in M0 |
| Any `float` in kernel source breaks `-mgeneral-regs-only` | low | no-float rule; compiler errors are loud |
| Bare-metal debugging | med | `-s -S` + `gdb-multiarch` from M1 onward; golden serial + semihosting exit codes in CI |
| vmware/Docker illusions | — | none: kernel boots only under a hypervisor (QEMU; VMware Fusion ARM later via UEFI disk image). Docker is never a boot target |

---

## 7. Immediate next actions

1. `brew install qemu llvm` (user consent — modifies the machine)
2. M0: `kernel/` skeleton + Makefile + boot.S + kernel.ld → `kernel.elf` builds
3. M1: `runtime.sn`, `uart.sn`, banner, semihosting exit → golden test green
4. Then the grill-me gate again before M2's compiler feature.

## Sources

- QEMU virt map & ELF boot: qemu docs; SO "QEMU -bios vs -kernel vs -device loader"
  (ELF → raw entry); gistre/EPITA and desigeek Rust-on-virt writeups (EL2→EL1, x0=DTB)
- Semihosting exit: ARM "Semihosting for AArch32 and AArch64 Rel 2.0";
  jozott00.github.io; cirosantilli linux-kernel-module-cheat `semihost_exit.S`
- Freestanding flags: vinix `kernel/GNUmakefile`; clang command-line reference
  (`-mgeneral-regs-only` aarch64-only); lld docs (ELF flavor by invocation name)
- seL4 IPC model: seL4 manual 15.0.0 (§IPC Endpoints — rendezvous, no kernel
  queues), seL4 IPC tutorials, Wikipedia seL4
- All `file:line` references: this repository, verified against `snc 0.3.1` output
