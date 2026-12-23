//! The bit writer and the variable-length codes of coefficients (H.264 clause 9.2), its tables
//! written as the specification prints them.

#[derive(Default)]
pub struct Bits {
    pub bytes: Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits {
    /// The low `n` bits of `v` (at most 32).
    pub fn put(&mut self, v: u32, n: u32) {
        if n == 0 {
            return;
        }
        self.held = self.held << n | u64::from(v) & ((1 << n) - 1);
        self.count += n;
        while self.count >= 8 {
            self.count -= 8;
            self.bytes.push((self.held >> self.count) as u8);
        }
    }

    fn text(&mut self, code: &str) {
        for c in code.bytes() {
            self.put(u32::from(c == b'1'), 1);
        }
    }

    pub fn ue(&mut self, v: u32) {
        let x = v + 1;
        let n = 32 - x.leading_zeros();
        self.put(0, n - 1);
        self.put(x, n);
    }

    pub fn se(&mut self, v: i32) {
        self.ue(if v > 0 { 2 * v as u32 - 1 } else { 2 * v.unsigned_abs() });
    }

    /// The stop bit, and zeros to the end of the byte.
    pub fn finish(mut self) -> Vec<u8> {
        self.put(1, 1);
        while self.count != 0 {
            self.put(0, 1);
        }
        self.bytes
    }
}

/// `coeff_token` (table 9-5): rows by the number of coefficients, columns by trailing ones.
const TOKEN: [[[&str; 4]; 17]; 3] = [
    [
        ["1", "", "", ""],
        ["000101", "01", "", ""],
        ["00000111", "000100", "001", ""],
        ["000000111", "00000110", "0000101", "00011"],
        ["0000000111", "000000110", "00000101", "000011"],
        ["00000000111", "0000000110", "000000101", "0000100"],
        ["0000000001111", "00000000110", "0000000101", "00000100"],
        ["0000000001011", "0000000001110", "00000000101", "000000100"],
        ["0000000001000", "0000000001010", "0000000001101", "0000000100"],
        ["00000000001111", "00000000001110", "0000000001001", "00000000100"],
        ["00000000001011", "00000000001010", "00000000001101", "0000000001100"],
        ["000000000001111", "000000000001110", "00000000001001", "00000000001100"],
        ["000000000001011", "000000000001010", "000000000001101", "00000000001000"],
        ["0000000000001111", "000000000000001", "000000000001001", "000000000001100"],
        ["0000000000001011", "0000000000001110", "0000000000001101", "000000000001000"],
        ["0000000000000111", "0000000000001010", "0000000000001001", "0000000000001100"],
        ["0000000000000100", "0000000000000110", "0000000000000101", "0000000000001000"],
    ],
    [
        ["11", "", "", ""],
        ["001011", "10", "", ""],
        ["000111", "00111", "011", ""],
        ["0000111", "001010", "001001", "0101"],
        ["00000111", "000110", "000101", "0100"],
        ["00000100", "0000110", "0000101", "00110"],
        ["000000111", "00000110", "00000101", "001000"],
        ["00000001111", "000000110", "000000101", "000100"],
        ["00000001011", "00000001110", "00000001101", "0000100"],
        ["000000001111", "00000001010", "00000001001", "000000100"],
        ["000000001011", "000000001110", "000000001101", "00000001100"],
        ["000000001000", "000000001010", "000000001001", "00000001000"],
        ["0000000001111", "0000000001110", "0000000001101", "000000001100"],
        ["0000000001011", "0000000001010", "0000000001001", "0000000001100"],
        ["0000000000111", "00000000001011", "0000000000110", "0000000001000"],
        ["00000000001001", "00000000001000", "00000000001010", "0000000000001"],
        ["00000000000111", "00000000000110", "00000000000101", "00000000000100"],
    ],
    [
        ["1111", "", "", ""],
        ["001111", "1110", "", ""],
        ["001011", "01111", "1101", ""],
        ["001000", "01100", "01110", "1100"],
        ["0001111", "01010", "01011", "1011"],
        ["0001011", "01000", "01001", "1010"],
        ["0001001", "001110", "001101", "1001"],
        ["0001000", "001010", "001001", "1000"],
        ["00001111", "0001110", "0001101", "01101"],
        ["00001011", "00001110", "0001010", "001100"],
        ["000001111", "00001010", "00001101", "0001100"],
        ["000001011", "000001110", "00001001", "00001100"],
        ["000001000", "000001010", "000001101", "00001000"],
        ["0000001101", "000000111", "000001001", "000001100"],
        ["0000001001", "0000001100", "0000001011", "0000001010"],
        ["0000000101", "0000001000", "0000000111", "0000000110"],
        ["0000000001", "0000000100", "0000000011", "0000000010"],
    ],
];

const TOKEN_CHROMA_DC: [[&str; 4]; 5] = [
    ["01", "", "", ""],
    ["000111", "1", "", ""],
    ["000100", "000110", "001", ""],
    ["000011", "0000011", "0000010", "000101"],
    ["000010", "00000011", "00000010", "0000000"],
];

/// `total_zeros` for 4×4 blocks (tables 9-7 and 9-8): rows by the number of coefficients less one.
const ZEROS: [&[&str]; 15] = [
    &["1", "011", "010", "0011", "0010", "00011", "00010", "000011", "000010", "0000011", "0000010", "00000011", "00000010", "000000011", "000000010", "000000001"],
    &["111", "110", "101", "100", "011", "0101", "0100", "0011", "0010", "00011", "00010", "000011", "000010", "000001", "000000"],
    &["0101", "111", "110", "101", "0100", "0011", "100", "011", "0010", "00011", "00010", "000001", "00001", "000000"],
    &["00011", "111", "0101", "0100", "110", "101", "100", "0011", "011", "0010", "00010", "00001", "00000"],
    &["0101", "0100", "0011", "111", "110", "101", "100", "011", "0010", "00001", "0001", "00000"],
    &["000001", "00001", "111", "110", "101", "100", "011", "010", "0001", "001", "000000"],
    &["000001", "00001", "101", "100", "011", "11", "010", "0001", "001", "000000"],
    &["000001", "0001", "00001", "011", "11", "10", "010", "001", "000000"],
    &["000001", "000000", "0001", "11", "10", "001", "01", "00001"],
    &["00001", "00000", "001", "11", "10", "01", "0001"],
    &["0000", "0001", "001", "010", "1", "011"],
    &["0000", "0001", "01", "1", "001"],
    &["000", "001", "1", "01"],
    &["00", "01", "1"],
    &["0", "1"],
];

const ZEROS_CHROMA_DC: [&[&str]; 3] = [&["1", "01", "001", "000"], &["1", "01", "00"], &["1", "0"]];

/// `run_before` (table 9-10): rows by the zeros left less one, the last for more than six.
const RUN: [&[&str]; 7] = [
    &["1", "0"],
    &["1", "01", "00"],
    &["11", "10", "01", "00"],
    &["11", "10", "01", "001", "000"],
    &["11", "10", "011", "010", "001", "000"],
    &["11", "000", "001", "011", "010", "101", "100"],
    &["111", "110", "101", "100", "011", "010", "001", "0001", "00001", "000001", "0000001", "00000001", "000000001", "0000000001", "00000000001"],
];

/// Which table codes a block's count.
#[derive(Clone, Copy)]
pub enum Near {
    /// The coefficients of the blocks beside and above, averaged.
    Count(u8),
    ChromaDc,
}

/// Writes a block's coefficients, in zigzag order; how many are not zero.
pub fn block(b: &mut Bits, c: &[i32], near: Near) -> u8 {
    let mut levels = [0i32; 16];
    let mut runs = [0usize; 16];
    let (mut n, mut zeros, mut run) = (0, 0, 0);
    // From the first; coded from the last.
    for &v in c.iter().take(16) {
        if v == 0 {
            run += 1;
        } else {
            (levels[n], runs[n]) = (v, run);
            zeros += run;
            run = 0;
            n += 1;
        }
    }
    let ones = levels[..n].iter().rev().take(3).take_while(|v| v.abs() == 1).count();
    let code = match near {
        Near::ChromaDc => TOKEN_CHROMA_DC.get(n).and_then(|r| r.get(ones)),
        Near::Count(k) if k < 8 => TOKEN.get(usize::from(k / 2).min(2)).and_then(|t| t.get(n)).and_then(|r| r.get(ones)),
        Near::Count(_) => None,
    };
    match code {
        Some(code) => b.text(code),
        None if n == 0 => b.put(3, 6),
        None => b.put(((n - 1) << 2 | ones) as u32, 6),
    }
    if n == 0 {
        return 0;
    }
    for v in levels[n - ones..n].iter().rev() {
        b.put(u32::from(*v < 0), 1);
    }
    let mut suffix = u32::from(n > 10 && ones < 3);
    for (i, &v) in levels[..n - ones].iter().rev().enumerate() {
        let mut code = if v > 0 { 2 * v - 2 } else { -2 * v - 1 } as u32;
        if i == 0 && ones < 3 {
            code -= 2;
        }
        level(b, code, suffix);
        if suffix == 0 {
            suffix = 1;
        }
        if v.unsigned_abs() > 3 << (suffix - 1) && suffix < 6 {
            suffix += 1;
        }
    }
    let most = c.len().min(16);
    if n < most {
        let row = match near {
            Near::ChromaDc => ZEROS_CHROMA_DC.get(n - 1),
            Near::Count(_) => ZEROS.get(n - 1),
        };
        if let Some(code) = row.and_then(|r| r.get(zeros)) {
            b.text(code);
        }
    }
    let mut left = zeros;
    for r in runs[1..n].iter().rev() {
        if left == 0 {
            break;
        }
        if let Some(code) = RUN.get(left.min(7) - 1).and_then(|t| t.get(*r)) {
            b.text(code);
        }
        left -= r;
    }
    n as u8
}

/// A level's prefix and suffix (9.2.2.1).
fn level(b: &mut Bits, code: u32, suffix: u32) {
    if suffix == 0 {
        if code < 14 {
            b.put(1, code + 1);
        } else if code < 30 {
            b.put(1, 15);
            b.put(code - 14, 4);
        } else {
            escape(b, code - 30);
        }
    } else if code < 15 << suffix {
        b.put(1, (code >> suffix) + 1);
        b.put(code, suffix);
    } else {
        escape(b, code - (15 << suffix));
    }
}

/// Prefix 15 with twelve bits after it, or a longer prefix for what does not fit.
fn escape(b: &mut Bits, rest: u32) {
    if rest < 4096 {
        b.put(1, 16);
        b.put(rest, 12);
    } else {
        // Prefix 16: thirteen bits, 4096 taken off. No level of 8-bit pictures needs more.
        b.put(1, 17);
        b.put((rest - 4096).min(8191), 13);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No code starts another, and none is missing: a slip of one digit in a table shows here.
    #[test]
    fn the_tables_are_prefix_codes() {
        let whole = |codes: Vec<&str>, what: &str, full: bool| {
            for (i, a) in codes.iter().enumerate() {
                for (k, b) in codes.iter().enumerate() {
                    assert!(i == k || !b.starts_with(a), "{what}: {a} starts {b}");
                }
            }
            let sum: f64 = codes.iter().map(|c| 0.5f64.powi(c.len() as i32)).sum();
            assert!(sum <= 1.0 && (!full || sum == 1.0), "{what}: {sum}");
        };
        for (i, t) in TOKEN.iter().enumerate() {
            whole(t.iter().flatten().copied().filter(|c| !c.is_empty()).collect(), &format!("token {i}"), false);
        }
        whole(TOKEN_CHROMA_DC.iter().flatten().copied().filter(|c| !c.is_empty()).collect(), "chroma token", false);
        for (i, t) in ZEROS.iter().enumerate() {
            assert_eq!(t.len(), 16 - i);
            whole(t.to_vec(), &format!("zeros {i}"), i != 0);
        }
        for (i, t) in RUN.iter().enumerate().take(6) {
            whole(t.to_vec(), &format!("run {i}"), true);
        }
    }
}
