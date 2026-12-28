//! Integration tests for Track #3:
//!   - 3D Morton (BMI2 + software equivalence, padded 3D grids)
//!   - nD Hilbert (Hamilton/Skilling 4D/5D bijection + L1=1 continuity)
//!   - 3D Hilbert + 3D Lawder-King Theta(k) BIGMIN + Unordered Rebuild-Epoch
//!   - SNlang wave_stream_* deterministic parallel k-way merge surface

use std::path::PathBuf;
use std::process::Command;

fn snc_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_snc"))
}

fn compile_and_run(tag: &str, src_code: &str, extra_env: &[(&str, &str)]) -> String {
    let dir = std::env::temp_dir().join(format!("sn_track3_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join(format!("{tag}.sn"));
    let bin = dir.join(format!("{tag}_bin"));
    std::fs::write(&src, src_code).unwrap();

    let out = Command::new(snc_bin())
        .args([src.to_str().unwrap(), "-o", bin.to_str().unwrap()])
        .current_dir(&dir)
        .output()
        .expect("snc compile");
    assert!(
        out.status.success(),
        "snc compile failed for {tag}:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );

    let mut cmd = Command::new(&bin);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let run = cmd.output().expect("run compiled binary");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        run.status.success(),
        "binary {tag} failed (status {:?}):\nstdout: {}\nstderr: {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr),
    );
    String::from_utf8_lossy(&run.stdout).trim().to_string()
}

#[test]
fn morton3_bijection_bmi2_sw_equivalence_and_padded_grid() {
    let src = r#"
fn main() -> int {
    // 1. Exhaustive 16x16x16 bijection
    int x = 0
    while (x < 16) {
        int y = 0
        while (y < 16) {
            int z = 0
            while (z < 16) {
                int c = morton3_index(x, y, z)
                if (morton3_x(c) != x) { return 1 }
                if (morton3_y(c) != y) { return 2 }
                if (morton3_z(c) != z) { return 3 }
                z = z + 1
            }
            y = y + 1
        }
        x = x + 1
    }

    // 2. High-bit 21-bit boundary (63-bit signed-safe code)
    int hi = 2097151
    int hc = morton3_index(hi, 1234567, 765432)
    if (morton3_x(hc) != hi) { return 4 }
    if (morton3_y(hc) != 1234567) { return 5 }
    if (morton3_z(hc) != 765432) { return 6 }

    // 3. Padded non-cubic 3D grid: 5x7x11 -> pad_side=16, len=4096, logical=385
    ptr g = morton3_new(5, 7, 11)
    if (morton3_len(g) != 4096) { return 7 }
    if (morton3_logical_len(g) != 385) { return 8 }
    int ix = 0
    while (ix < 5) {
        int iy = 0
        while (iy < 7) {
            int iz = 0
            while (iz < 11) {
                morton3_set(g, ix, iy, iz, ix * 10000 + iy * 100 + iz)
                iz = iz + 1
            }
            iy = iy + 1
        }
        ix = ix + 1
    }
    if (morton3_get(g, 4, 6, 10) != 40610) { return 9 }
    int c0 = morton3_index(4, 6, 10)
    if (morton3_scan_get(g, c0) != 40610) { return 10 }

    print(hc)
    return 0
}
"#;
    let out_default = compile_and_run("morton3_def", src, &[]);
    let out_sw = compile_and_run("morton3_sw", src, &[("SN_SFC_FORCE_PATH", "sw")]);
    assert_eq!(out_default, out_sw, "BMI2 and SW 3D Morton paths must be bit-identical");
    assert!(!out_default.is_empty());
}

#[test]
fn hilbert_nd_4d_and_5d_bijection_and_l1_continuity() {
    let src = r#"
fn abs_i(int v) -> int {
    if (v < 0) { return 0 - v }
    return v
}

fn check_nd(int dims, int k, int total) -> int {
    list<int> prev = hilbert_nd_decode(0, dims, k)
    if (hilbert_nd_code(prev, k) != 0) { return 1 }
    int c = 1
    while (c < total) {
        list<int> cur = hilbert_nd_decode(c, dims, k)
        if (hilbert_nd_code(cur, k) != c) { return 2 }
        int l1 = 0
        int d = 0
        while (d < dims) {
            l1 = l1 + abs_i(cur[d] - prev[d])
            d = d + 1
        }
        if (l1 != 1) { return 3 }
        prev = cur
        c = c + 1
    }
    return 0
}

fn main() -> int {
    // 4D k=2 => 2^8 = 256 points
    if (check_nd(4, 2, 256) != 0) { return 10 }
    // 5D k=2 => 2^10 = 1024 points
    if (check_nd(5, 2, 1024) != 0) { return 20 }
    print("OK_ND")
    return 0
}
"#;
    let out = compile_and_run("hilbert_nd", src, &[]);
    assert_eq!(out, "OK_ND");
}

#[test]
fn hilbert3_continuity_unordered_rebuild_and_bigmin_brute_force_oracle() {
    let src = r#"
fn abs_i(int v) -> int {
    if (v < 0) { return 0 - v }
    return v
}

fn main() -> int {
    // 1. Exhaustive 3D k=3 (512 points) bijection + L1=1 continuity
    int px = hilbert3_dx(0, 3)
    int py = hilbert3_dy(0, 3)
    int pz = hilbert3_dz(0, 3)
    if (hilbert3_code(px, py, pz, 3) != 0) { return 1 }
    int c = 1
    while (c < 512) {
        int cx = hilbert3_dx(c, 3)
        int cy = hilbert3_dy(c, 3)
        int cz = hilbert3_dz(c, 3)
        if (hilbert3_code(cx, cy, cz, 3) != c) { return 2 }
        int l1 = abs_i(cx - px) + abs_i(cy - py) + abs_i(cz - pz)
        if (l1 != 1) { return 3 }
        px = cx
        py = cy
        pz = cz
        c = c + 1
    }

    // 2. Unordered inserts + retraction/update + rebuild epoch
    ptr h = hilbert3_new(4) // 16x16x16
    hilbert3_insert_unordered(h, 12, 11, 10, 100)
    hilbert3_insert_unordered(h, 2, 3, 4, 200)
    hilbert3_insert_unordered(h, 2, 3, 4, 999) // updates (2,3,4) -> 999
    if (!hilbert3_is_dirty(h)) { return 4 }
    int ep = hilbert3_rebuild(h)
    if (ep != 1) { return 5 }
    if (hilbert3_is_dirty(h)) { return 6 }
    if (hilbert3_len(h) != 2) { return 7 }
    if (hilbert3_get(h, 2, 3, 4) != 999) { return 8 }
    if (!hilbert3_has(h, 12, 11, 10)) { return 9 }
    if (hilbert3_has(h, 0, 0, 0)) { return 10 }

    // 3. 3D Lawder-King BIGMIN oracle against brute-force scan (k=4, 400 pts, 80 boxes)
    ptr hm = hilbert3_new(4)
    int seed = 1337
    int i = 0
    while (i < 400) {
        seed = (seed * 1103515245 + 12345) % 2147483647
        int x = seed % 16
        seed = (seed * 1103515245 + 12345) % 2147483647
        int y = seed % 16
        seed = (seed * 1103515245 + 12345) % 2147483647
        int z = seed % 16
        hilbert3_insert_unordered(hm, x, y, z, i + 1)
        i = i + 1
    }
    hilbert3_rebuild(hm)
    int n = hilbert3_len(hm)

    int q = 0
    int grand_sum = 0
    while (q < 80) {
        seed = (seed * 1103515245 + 12345) % 2147483647
        int a0 = seed % 16
        seed = (seed * 1103515245 + 12345) % 2147483647
        int a1 = seed % 16
        int x0 = a0
        int x1 = a1
        if (x0 > x1) {
            x0 = a1
            x1 = a0
        }

        seed = (seed * 1103515245 + 12345) % 2147483647
        int b0 = seed % 16
        seed = (seed * 1103515245 + 12345) % 2147483647
        int b1 = seed % 16
        int y0 = b0
        int y1 = b1
        if (y0 > y1) {
            y0 = b1
            y1 = b0
        }

        seed = (seed * 1103515245 + 12345) % 2147483647
        int c0 = seed % 16
        seed = (seed * 1103515245 + 12345) % 2147483647
        int c1 = seed % 16
        int z0 = c0
        int z1 = c1
        if (z0 > z1) {
            z0 = c1
            z1 = c0
        }

        // Brute-force scan over all entries
        int bf_cnt = 0
        int bf_sum = 0
        int j = 0
        while (j < n) {
            int ex = hilbert3_entry_x(hm, j)
            int ey = hilbert3_entry_y(hm, j)
            int ez = hilbert3_entry_z(hm, j)
            if (ex >= x0 && ex <= x1 && ey >= y0 && ey <= y1 && ez >= z0 && ez <= z1) {
                bf_cnt = bf_cnt + 1
                bf_sum = bf_sum + hilbert3_entry_val(hm, j)
            }
            j = j + 1
        }

        // BIGMIN iterator
        int bm_cnt = 0
        int bm_sum = 0
        int prev_k = -1
        int idx = hilbert3_box_first(hm, x0, y0, z0, x1, y1, z1)
        while (idx >= 0) {
            int kcur = hilbert3_entry_key(hm, idx)
            if (kcur <= prev_k) { return 30 }
            prev_k = kcur
            bm_cnt = bm_cnt + 1
            bm_sum = bm_sum + hilbert3_entry_val(hm, idx)
            idx = hilbert3_box_next(hm, x0, y0, z0, x1, y1, z1, idx)
        }

        if (bm_cnt != bf_cnt) { return 31 }
        if (bm_sum != bf_sum) { return 32 }
        grand_sum = grand_sum + bm_sum
        q = q + 1
    }

    print(grand_sum)
    return 0
}
"#;
    let out = compile_and_run("hilbert3_oracle", src, &[]);
    let val: i64 = out.parse().expect("numeric grand_sum");
    assert!(val > 0, "expected positive grand_sum, got {val}");
}

#[test]
fn wave_stream_parallel_deterministic_merge() {
    let src = r#"
fn main() -> int {
    int ntiles = 8
    int per_tile = 50
    ptr st = wave_stream_new(ntiles)

    wave (tid in 0..ntiles) {
        // Emit in reverse seq order from each tile to exercise per-tile sort + k-way merge
        int i = per_tile - 1
        while (i >= 0) {
            int payload_a = tid * 1000 + i
            int payload_b = i * 10 + tid
            wave_emit(st, tid, i, payload_a, payload_b)
            i = i - 1
        }
    }

    if (wave_stream_len(st) != ntiles * per_tile) { return 1 }
    list<int> as_list = wave_stream_drain_a(st)
    list<int> bs_list = wave_stream_drain_b(st)
    if (as_list.length() != ntiles * per_tile) { return 2 }
    if (bs_list.length() != ntiles * per_tile) { return 3 }

    // Canonical (sender, seq) ascending order: tile 0 seq 0..49, tile 1 seq 0..49, ...
    int pos = 0
    int t = 0
    while (t < ntiles) {
        int s = 0
        while (s < per_tile) {
            if (as_list[pos] != t * 1000 + s) { return 4 }
            if (bs_list[pos] != s * 10 + t) { return 5 }
            pos = pos + 1
            s = s + 1
        }
        t = t + 1
    }
    wave_stream_free(st)
    print(pos)
    return 0
}
"#;
    let out1 = compile_and_run("wave_stream_1", src, &[]);
    let out2 = compile_and_run("wave_stream_2", src, &[]);
    assert_eq!(out1, "400");
    assert_eq!(out2, "400");
}
