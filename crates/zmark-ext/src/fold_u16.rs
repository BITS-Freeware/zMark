//! Unicode 16.0.0 default full case folding (status `C` and `F`).
//!
//! Generated from `tools/data/CaseFolding-16.0.0.txt` by
//! `python3 tools/gen_fold_u16.py`. Do not edit by hand.
//!
//! Unicode data copyright © 1991-2024 Unicode, Inc., distributed under
//! the Unicode License v3 (`Unicode-3.0`; see `LICENSE-UNICODE` and
//! `tools/data/UNICODE-LICENSE-V3.txt`).

/// Disjoint single-scalar runs sorted by `start`:
/// `(start << 43) | (count << 35) | (step2 << 34) | (delta & 0x3F_FFFF)`.
static RUNS: [u64; 199] = [
    0x0005a80800000307,
    0x000600b800000020,
    0x0006c03800000020,
    0x000800c400000001,
    0x0009901c00000001,
    0x0009c84400000001,
    0x000a50bc00000001,
    0x000bc008003fff87,
    0x000bc81c00000001,
    0x000bf808003ffef4,
    0x000c0808000000d2,
    0x000c101400000001,
    0x000c3008000000ce,
    0x000c380800000001,
    0x000c4810000000cd,
    0x000c580800000001,
    0x000c70080000004f,
    0x000c7808000000ca,
    0x000c8008000000cb,
    0x000c880800000001,
    0x000c9808000000cd,
    0x000ca008000000cf,
    0x000cb008000000d3,
    0x000cb808000000d1,
    0x000cc00800000001,
    0x000ce008000000d3,
    0x000ce808000000d5,
    0x000cf808000000d6,
    0x000d001c00000001,
    0x000d3008000000da,
    0x000d380800000001,
    0x000d4808000000da,
    0x000d600800000001,
    0x000d7008000000da,
    0x000d780800000001,
    0x000d8810000000d9,
    0x000d981400000001,
    0x000db808000000db,
    0x000dc00800000001,
    0x000de00800000001,
    0x000e200800000002,
    0x000e280800000001,
    0x000e380800000002,
    0x000e400800000001,
    0x000e500800000002,
    0x000e584c00000001,
    0x000ef04c00000001,
    0x000f880800000002,
    0x000f901400000001,
    0x000fb008003fff9f,
    0x000fb808003fffc8,
    0x000fc0a400000001,
    0x00110008003fff7e,
    0x0011104c00000001,
    0x0011d00800002a2b,
    0x0011d80800000001,
    0x0011e808003fff5d,
    0x0011f00800002a28,
    0x0012080800000001,
    0x00121808003fff3d,
    0x0012200800000045,
    0x0012280800000047,
    0x0012302c00000001,
    0x001a280800000074,
    0x001b801400000001,
    0x001bb00800000001,
    0x001bf80800000074,
    0x001c300800000026,
    0x001c401800000025,
    0x001c600800000040,
    0x001c70100000003f,
    0x001c888800000020,
    0x001d184800000020,
    0x001e100800000001,
    0x001e780800000008,
    0x001e8008003fffe2,
    0x001e8808003fffe7,
    0x001ea808003ffff1,
    0x001eb008003fffea,
    0x001ec06400000001,
    0x001f8008003fffca,
    0x001f8808003fffd0,
    0x001fa008003fffc4,
    0x001fa808003fffc0,
    0x001fb80800000001,
    0x001fc808003ffff9,
    0x001fd00800000001,
    0x001fe818003fff7e,
    0x0020008000000050,
    0x0020810000000020,
    0x0023008c00000001,
    0x002450dc00000001,
    0x002600080000000f,
    0x0026083c00000001,
    0x0026818400000001,
    0x0029893000000030,
    0x0085013000001c60,
    0x0086380800001c60,
    0x0086680800001c60,
    0x009fc030003ffff8,
    0x00e40008003fe7b2,
    0x00e40808003fe7b3,
    0x00e41008003fe7bc,
    0x00e41810003fe7be,
    0x00e42808003fe7bd,
    0x00e43008003fe7c4,
    0x00e43808003fe7dc,
    0x00e44008000089c3,
    0x00e4480800000001,
    0x00e48158003ff440,
    0x00e5e818003ff440,
    0x00f0025c00000001,
    0x00f4d808003fffc6,
    0x00f5018400000001,
    0x00f84040003ffff8,
    0x00f8c030003ffff8,
    0x00f94040003ffff8,
    0x00f9c040003ffff8,
    0x00fa4030003ffff8,
    0x00fac824003ffff8,
    0x00fb4040003ffff8,
    0x00fdc010003ffff8,
    0x00fdd010003fffb6,
    0x00fdf008003fe3fb,
    0x00fe4020003fffaa,
    0x00fec010003ffff8,
    0x00fed010003fff9c,
    0x00ff4010003ffff8,
    0x00ff5010003fff90,
    0x00ff6008003ffff9,
    0x00ffc010003fff80,
    0x00ffd010003fff82,
    0x01093008003fe2a3,
    0x01095008003fdf41,
    0x01095808003fdfba,
    0x010990080000001c,
    0x010b008000000010,
    0x010c180800000001,
    0x0125b0d00000001a,
    0x0160018000000030,
    0x0163000800000001,
    0x01631008003fd609,
    0x01631808003ff11a,
    0x01632008003fd619,
    0x0163381c00000001,
    0x01636808003fd5e4,
    0x01637008003fd603,
    0x01637808003fd5e1,
    0x01638008003fd5e2,
    0x0163900800000001,
    0x0163a80800000001,
    0x0163f010003fd5c1,
    0x0164019400000001,
    0x0167581400000001,
    0x0167900800000001,
    0x053200bc00000001,
    0x0534007400000001,
    0x0539103c00000001,
    0x053990fc00000001,
    0x053bc81400000001,
    0x053be808003f75fc,
    0x053bf02c00000001,
    0x053c580800000001,
    0x053c6808003f5ad8,
    0x053c801400000001,
    0x053cb05400000001,
    0x053d5008003f5abc,
    0x053d5808003f5ab1,
    0x053d6008003f5ab5,
    0x053d6808003f5abf,
    0x053d7008003f5abc,
    0x053d8008003f5aee,
    0x053d8808003f5ad6,
    0x053d9008003f5aeb,
    0x053d9808000003a0,
    0x053da04400000001,
    0x053e2008003fffd0,
    0x053e2808003f5abd,
    0x053e3008003f75c8,
    0x053e381400000001,
    0x053e5808003f5a99,
    0x053e600800000001,
    0x053e800800000001,
    0x053eb01c00000001,
    0x053ee008003f59bf,
    0x053fa80800000001,
    0x055b8280003f6830,
    0x07f908d000000020,
    0x0820014000000028,
    0x0825812000000028,
    0x082b805800000027,
    0x082be07800000027,
    0x082c603800000027,
    0x082ca01000000027,
    0x0864019800000040,
    0x086a80b000000020,
    0x08c5010000000020,
    0x0b72010000000020,
    0x0f48011000000022,
];

/// Contiguous UTF-8 payload for multi-scalar fold targets.
static MULTI_DATA: &str = "ssi̇ʼnǰΐΰեւẖẗẘẙaʾssὐὒὔὖἀιἁιἂιἃιἄιἅιἆιἇιἀιἁιἂιἃιἄιἅιἆιἇιἠιἡιἢιἣιἤιἥιἦιἧιἠιἡιἢιἣιἤιἥιἦιἧιὠιὡιὢιὣιὤιὥιὦιὧιὠιὡιὢιὣιὤιὥιὦιὧιὰιαιάιᾶᾶιαιὴιηιήιῆῆιηιῒΐῖῗῢΰῤῦῧὼιωιώιῶῶιωιfffiflffifflststմնմեմիվնմխ";

/// Sorted multi-scalar lookup keys: `(cp << 14) | (off << 4) | len`.
static MULTI_KEYS: [u32; 104] = [
    0x0037c002, 0x004c0023, 0x00524053, 0x007c0083, 0x00e400b6, 0x00ec0116, 0x0161c174, 0x07a581b3,
    0x07a5c1e3, 0x07a60213, 0x07a64243, 0x07a68273, 0x07a782a2, 0x07d402c4, 0x07d48306, 0x07d50366,
    0x07d583c6, 0x07e00425, 0x07e04475, 0x07e084c5, 0x07e0c515, 0x07e10565, 0x07e145b5, 0x07e18605,
    0x07e1c655, 0x07e206a5, 0x07e246f5, 0x07e28745, 0x07e2c795, 0x07e307e5, 0x07e34835, 0x07e38885,
    0x07e3c8d5, 0x07e40925, 0x07e44975, 0x07e489c5, 0x07e4ca15, 0x07e50a65, 0x07e54ab5, 0x07e58b05,
    0x07e5cb55, 0x07e60ba5, 0x07e64bf5, 0x07e68c45, 0x07e6cc95, 0x07e70ce5, 0x07e74d35, 0x07e78d85,
    0x07e7cdd5, 0x07e80e25, 0x07e84e75, 0x07e88ec5, 0x07e8cf15, 0x07e90f65, 0x07e94fb5, 0x07e99005,
    0x07e9d055, 0x07ea10a5, 0x07ea50f5, 0x07ea9145, 0x07ead195, 0x07eb11e5, 0x07eb5235, 0x07eb9285,
    0x07ebd2d5, 0x07ec9325, 0x07ecd374, 0x07ed13b4, 0x07ed93f4, 0x07edd436, 0x07ef1494, 0x07f094d5,
    0x07f0d524, 0x07f11564, 0x07f195a4, 0x07f1d5e6, 0x07f31644, 0x07f49686, 0x07f4d6e6, 0x07f59744,
    0x07f5d786, 0x07f897e6, 0x07f8d846, 0x07f918a4, 0x07f998e4, 0x07f9d926, 0x07fc9985, 0x07fcd9d4,
    0x07fd1a14, 0x07fd9a54, 0x07fdda96, 0x07ff1af4, 0x3ec01b32, 0x3ec05b52, 0x3ec09b72, 0x3ec0db93,
    0x3ec11bc3, 0x3ec15bf2, 0x3ec19c12, 0x3ec4dc34, 0x3ec51c74, 0x3ec55cb4, 0x3ec59cf4, 0x3ec5dd34,
];

/// Applies Unicode 16.0.0 default full case folding (status `C` and `F`)
/// to `input`, independent of the toolchain's `std::char` Unicode version.
#[doc(hidden)]
pub fn case_fold_str(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let cp = ch as u32;
        if cp < 0x80 {
            out.push((cp as u8).to_ascii_lowercase() as char);
            continue;
        }
        if let Some(mapped) = fold_non_ascii(cp) {
            match mapped {
                Folded::Char(c) => out.push(c),
                Folded::Str(s) => out.push_str(s),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

enum Folded {
    Char(char),
    Str(&'static str),
}

#[cold]
#[inline(never)]
fn fold_non_ascii(cp: u32) -> Option<Folded> {
    let mut lo = 0usize;
    let mut hi = RUNS.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if (RUNS[mid] >> 43) as u32 <= cp {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo > 0 {
        let e = RUNS[lo - 1];
        let start = (e >> 43) as u32;
        let count = ((e >> 35) & 0xFF) as u32;
        let step = if ((e >> 34) & 1) != 0 { 2u32 } else { 1u32 };
        let off = cp - start;
        if off < count * step && (step == 1 || (off & 1) == 0) {
            let raw_d = (e & 0x3F_FFFF) as i32;
            let delta = (raw_d << 10) >> 10;
            let mapped = (cp as i32 + delta) as u32;
            return char::from_u32(mapped).map(Folded::Char);
        }
    }
    let mut lo = 0usize;
    let mut hi = MULTI_KEYS.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let key_cp = MULTI_KEYS[mid] >> 14;
        if key_cp < cp {
            lo = mid + 1;
        } else if key_cp > cp {
            hi = mid;
        } else {
            let k = MULTI_KEYS[mid];
            let off = ((k >> 4) & 0x3FF) as usize;
            let len = (k & 0xF) as usize;
            return MULTI_DATA.get(off..off + len).map(Folded::Str);
        }
    }
    None
}
