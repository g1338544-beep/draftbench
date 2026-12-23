//! H.264 constrained baseline: whole pictures (16×16 intra blocks) every few seconds, between
//! them only what moved (16×16 blocks at whole-pixel motion). One reference picture, no
//! deblocking, so the decoder's picture is exactly the one kept here.

use super::cavlc::{Bits, Near, block};

const ZIGZAG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
/// Quantiser and rescaler by QP % 6, for positions (even, even), (odd, odd) and the rest.
const MF: [[i32; 3]; 6] = [[13107, 5243, 8066], [11916, 4660, 7490], [10082, 4194, 6554], [9362, 3647, 5825], [8192, 3355, 5243], [7282, 2893, 4559]];
const V: [[i32; 3]; 6] = [[10, 16, 13], [11, 18, 14], [13, 20, 16], [14, 23, 18], [16, 25, 20], [18, 29, 23]];
const CHROMA_QP: [i32; 22] = [29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39];
/// `coded_block_pattern` numbers of inter blocks (table 9-4).
const INTER_CBP: [u8; 48] = [
    0, 16, 1, 2, 4, 8, 32, 3, 5, 10, 12, 15, 47, 7, 11, 13, 14, 6, 9, 31, 35, 37, 42, 44, 33, 34, 36, 40, 39, 43, 45, 46, 17, 18, 20, 24, 19, 21, 26, 28,
    23, 27, 29, 30, 22, 25, 38, 41,
];
/// How far (whole pixels) a block is looked for.
const FAR: i32 = 96;

type Mv = (i32, i32);

#[derive(Clone, Default)]
struct Planes {
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

/// What a macroblock was coded as, for its neighbours' predictions.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Intra,
    Inter(Mv),
}

pub struct Encoder {
    pub width: usize,
    pub height: usize,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    mbw: usize,
    mbh: usize,
    qp: i32,
    qpc: i32,
    frame_num: u32,
    idr: u32,
    /// The picture as the decoder has it.
    shown: Planes,
    /// Coefficient counts: four by four for luma, two by two for each chroma, per macroblock.
    counts: Vec<[u8; 24]>,
    kinds: Vec<Kind>,
}

/// A coded unit: `head` and `body` with emulation prevention bytes.
fn unit(head: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 16);
    out.push(head);
    let mut zeros = 0;
    for &b in body {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        out.push(b);
        zeros = if b == 0 { zeros + 1 } else { 0 };
    }
    out
}

fn position(i: usize) -> usize {
    match (i % 4 % 2, i / 4 % 2) {
        (0, 0) => 0,
        (1, 1) => 1,
        _ => 2,
    }
}

fn forward(r: &[i32; 16]) -> [i32; 16] {
    let mut t = [0; 16];
    for i in 0..4 {
        let (a, b, c, d) = (r[4 * i], r[4 * i + 1], r[4 * i + 2], r[4 * i + 3]);
        let (s, u, w, x) = (a + d, b + c, b - c, a - d);
        (t[4 * i], t[4 * i + 1], t[4 * i + 2], t[4 * i + 3]) = (s + u, 2 * x + w, s - u, x - 2 * w);
    }
    let mut o = [0; 16];
    for i in 0..4 {
        let (a, b, c, d) = (t[i], t[4 + i], t[8 + i], t[12 + i]);
        let (s, u, w, x) = (a + d, b + c, b - c, a - d);
        (o[i], o[4 + i], o[8 + i], o[12 + i]) = (s + u, 2 * x + w, s - u, x - 2 * w);
    }
    o
}

fn inverse(c: &[i32; 16]) -> [i32; 16] {
    let mut t = [0; 16];
    for i in 0..4 {
        let (a, b, c, d) = (c[4 * i], c[4 * i + 1], c[4 * i + 2], c[4 * i + 3]);
        let (s, u, w, x) = (a + c, a - c, (b >> 1) - d, b + (d >> 1));
        (t[4 * i], t[4 * i + 1], t[4 * i + 2], t[4 * i + 3]) = (s + x, u + w, u - w, s - x);
    }
    let mut o = [0; 16];
    for i in 0..4 {
        let (a, b, c, d) = (t[i], t[4 + i], t[8 + i], t[12 + i]);
        let (s, u, w, x) = (a + c, a - c, (b >> 1) - d, b + (d >> 1));
        (o[i], o[4 + i], o[8 + i], o[12 + i]) = ((s + x + 32) >> 6, (u + w + 32) >> 6, (u - w + 32) >> 6, (s - x + 32) >> 6);
    }
    o
}

/// The 4×4 Hadamard transform, its own inverse but for scale.
fn hadamard(m: &[i32; 16]) -> [i32; 16] {
    let turn = |a: i32, b: i32, c: i32, d: i32| (a + b + c + d, a + b - c - d, a - b - c + d, a - b + c - d);
    let (mut t, mut o) = ([0; 16], [0; 16]);
    for i in 0..4 {
        (t[4 * i], t[4 * i + 1], t[4 * i + 2], t[4 * i + 3]) = turn(m[4 * i], m[4 * i + 1], m[4 * i + 2], m[4 * i + 3]);
    }
    for i in 0..4 {
        (o[i], o[4 + i], o[8 + i], o[12 + i]) = turn(t[i], t[4 + i], t[8 + i], t[12 + i]);
    }
    o
}

fn quant(w: i32, mf: i32, f: i32, shift: i32) -> i32 {
    let z = ((i64::from(w.abs()) * i64::from(mf) + i64::from(f)) >> shift) as i32;
    if w < 0 { -z } else { z }
}

/// A macroblock's quantised levels, ready to be written.
#[derive(Default)]
struct Levels {
    dc: [i32; 16],
    luma: [[i32; 16]; 16],
    chroma_dc: [[i32; 4]; 2],
    chroma: [[[i32; 16]; 4]; 2],
}

fn sad(a: &[u8], b: &[u8]) -> u32 {
    a.iter().zip(b).map(|(x, y)| u32::from(x.abs_diff(*y))).sum()
}

/// The `n`×`n` block of plane `p` (`w` wide) at (`x`, `y`), its edge pixels going on outside.
fn fetch(p: &[u8], w: usize, h: usize, x: i32, y: i32, n: usize, out: &mut [u8]) {
    if x >= 0 && y >= 0 && x as usize + n <= w && y as usize + n <= h {
        for (r, row) in out.chunks_exact_mut(n).enumerate() {
            let at = (y as usize + r) * w + x as usize;
            row.copy_from_slice(&p[at..at + n]);
        }
        return;
    }
    for (r, row) in out.chunks_exact_mut(n).enumerate() {
        let yy = (y + r as i32).clamp(0, h as i32 - 1) as usize * w;
        for (c, o) in row.iter_mut().enumerate() {
            *o = p[yy + (x + c as i32).clamp(0, w as i32 - 1) as usize];
        }
    }
}

impl Encoder {
    pub fn new(width: usize, height: usize, qp: i32) -> Encoder {
        let (mbw, mbh) = (width.div_ceil(16), height.div_ceil(16));
        let qp = qp.clamp(12, 40);
        let level = if mbw * mbh > 8192 { 51 } else { 40 };
        let mut b = Bits::default();
        b.put(66, 8);
        b.put(0xc0, 8);
        b.put(level, 8);
        b.ue(0);
        b.ue(0); // frame numbers of 4 bits
        b.ue(2); // shown in the order they come
        b.ue(1); // one reference picture
        b.put(0, 1);
        b.ue(mbw as u32 - 1);
        b.ue(mbh as u32 - 1);
        b.put(0b11, 2);
        let (right, bottom) = ((mbw * 16 - width) / 2, (mbh * 16 - height) / 2);
        let crop = right + bottom > 0;
        b.put(u32::from(crop), 1);
        if crop {
            for v in [0, right, 0, bottom] {
                b.ue(v as u32);
            }
        }
        // Colours: BT.709, 16 to 235; nothing is reordered.
        b.put(1, 1);
        b.put(0b00, 2);
        b.put(1, 1);
        b.put(5, 3);
        b.put(0, 1);
        b.put(1, 1);
        b.put(0x01_01_01, 24);
        b.put(0, 5);
        b.put(0b1, 1);
        b.put(1, 1);
        for v in [0, 0, 11, 11, 0, 1] {
            b.ue(v);
        }
        let sps = unit(0x67, &b.finish());
        let mut b = Bits::default();
        b.ue(0);
        b.ue(0);
        b.put(0, 2);
        b.ue(0);
        b.ue(0);
        b.ue(0);
        b.put(0, 3);
        b.se(0);
        b.se(0);
        b.se(0);
        b.put(0b100, 3);
        let pps = unit(0x68, &b.finish());
        let qpc = if qp < 30 { qp } else { CHROMA_QP[(qp - 30) as usize] };
        let n = mbw * mbh;
        let shown = Planes { y: vec![0; n * 256], u: vec![0; n * 64], v: vec![0; n * 64] };
        Encoder { width, height, sps, pps, mbw, mbh, qp, qpc, frame_num: 0, idr: 0, shown, counts: vec![[0; 24]; n], kinds: vec![Kind::Intra; n] }
    }

    /// The decoder's picture, as planar YUV of the film's own size.
    #[cfg(test)]
    pub fn shown_rgb(&self) -> Vec<u8> {
        let crop = |p: &[u8], w: usize, cw: usize, ch: usize| p.chunks_exact(w).take(ch).flat_map(|r| r[..cw].to_vec()).collect::<Vec<u8>>();
        let (w, h) = (self.width, self.height);
        [crop(&self.shown.y, self.mbw * 16, w, h), crop(&self.shown.u, self.mbw * 8, w / 2, h / 2), crop(&self.shown.v, self.mbw * 8, w / 2, h / 2)].concat()
    }

    fn planes(&self, rgba: &[u8], stride: usize) -> Planes {
        let (w, h) = (self.mbw * 16, self.mbh * 16);
        let mut p = Planes { y: vec![0; w * h], u: vec![0; w * h / 4], v: vec![0; w * h / 4] };
        let at = |x: usize, y: usize| {
            let i = (y.min(self.height - 1) * stride + x.min(self.width - 1)) * 4;
            [i32::from(rgba[i]), i32::from(rgba[i + 1]), i32::from(rgba[i + 2])]
        };
        for y in 0..h {
            for (x, o) in p.y[y * w..(y + 1) * w].iter_mut().enumerate() {
                let [r, g, b] = at(x, y);
                *o = ((11966 * r + 40254 * g + 4064 * b + (16 << 16) + 32768) >> 16) as u8;
            }
        }
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let mut s = [0; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let c = at(2 * x + dx, 2 * y + dy);
                    (s[0], s[1], s[2]) = (s[0] + c[0], s[1] + c[1], s[2] + c[2]);
                }
                let [r, g, b] = s;
                let i = y * w / 2 + x;
                p.u[i] = ((-6596 * r - 22189 * g + 28785 * b + (128 << 18) + (1 << 17)) >> 18) as u8;
                p.v[i] = ((28785 * r - 26145 * g - 2640 * b + (128 << 18) + (1 << 17)) >> 18) as u8;
            }
        }
        p
    }

    /// The next picture as one coded unit; `key` makes it stand alone.
    pub fn frame(&mut self, rgba: &[u8], stride: usize, key: bool) -> Vec<u8> {
        let src = self.planes(rgba, stride);
        let mut b = Bits::default();
        b.ue(0);
        b.ue(if key { 7 } else { 5 });
        b.ue(0);
        if key {
            self.frame_num = 0;
        }
        b.put(self.frame_num % 16, 4);
        if key {
            b.ue(self.idr % 2);
            self.idr += 1;
            b.put(0, 2);
        } else {
            b.put(0, 2);
            b.put(0, 1);
        }
        b.se(self.qp - 26);
        b.ue(1);
        self.frame_num += 1;
        let before = if key { Planes::default() } else { self.shown.clone() };
        let mut skipped = 0;
        for my in 0..self.mbh {
            for mx in 0..self.mbw {
                self.macroblock(&mut b, &src, &before, (mx, my), key, &mut skipped);
            }
        }
        if skipped > 0 {
            b.ue(skipped);
        }
        unit(if key { 0x65 } else { 0x61 }, &b.finish())
    }

    /// Motion predicted from the blocks beside, above and above right (8.4.1.3); and the motion
    /// of a block left out altogether.
    fn predicted(&self, mx: usize, my: usize) -> (Mv, Mv) {
        let i = my * self.mbw + mx;
        let a = (mx > 0).then(|| self.kinds[i - 1]);
        let b = (my > 0).then(|| self.kinds[i - self.mbw]);
        let c = if my > 0 && mx + 1 < self.mbw {
            Some(self.kinds[i - self.mbw + 1])
        } else {
            (my > 0 && mx > 0).then(|| self.kinds[i - self.mbw - 1])
        };
        let mv = |k: Option<Kind>| match k {
            Some(Kind::Inter(v)) => Some(v),
            _ => None,
        };
        let all = [mv(a), mv(b), mv(c)];
        let median = |f: fn(Mv) -> i32| {
            let mut v = all.map(|x| x.map_or(0, f));
            v.sort_unstable();
            v[1]
        };
        let p = if b.is_none() && c.is_none() && a.is_some() {
            all[0].unwrap_or_default()
        } else if all.iter().flatten().count() == 1 {
            all.iter().flatten().copied().next().unwrap_or_default()
        } else {
            (median(|v| v.0), median(|v| v.1))
        };
        let still = a.is_none() || b.is_none() || all[0] == Some((0, 0)) || all[1] == Some((0, 0));
        (p, if still { (0, 0) } else { p })
    }

    /// Where the block `y` comes from in the last picture: the motion and how far off it is.
    fn search(&self, y: &[u8; 256], before: &Planes, at: (i32, i32), tries: &[Mv]) -> (Mv, u32) {
        let (w, h) = (self.mbw * 16, self.mbh * 16);
        let mut p = [0u8; 256];
        let first = tries.first().copied().unwrap_or_default();
        let mut cost = |v: Mv| {
            fetch(&before.y, w, h, at.0 + v.0, at.1 + v.1, 16, &mut p);
            let far = (v.0 - first.0).unsigned_abs() + (v.1 - first.1).unsigned_abs();
            sad(y, &p) + if far == 0 { 0 } else { 24 + 4 * (32 - far.leading_zeros()) }
        };
        let mut best = (first, cost(first));
        for v in tries.iter().skip(1) {
            if best.1 < 128 {
                return best;
            }
            let c = cost(*v);
            if c < best.1 {
                best = (*v, c);
            }
        }
        for step in [8, 4, 2, 1] {
            for _ in 0..8 {
                let mid = best.0;
                for d in [(step, 0), (-step, 0), (0, step), (0, -step)] {
                    let v = (mid.0 + d.0, mid.1 + d.1);
                    if v.0.abs() <= FAR && v.1.abs() <= FAR {
                        let c = cost(v);
                        if c < best.1 {
                            best = (v, c);
                        }
                    }
                }
                if best.0 == mid || best.1 < 128 {
                    break;
                }
            }
        }
        best
    }

    fn macroblock(&mut self, b: &mut Bits, src: &Planes, before: &Planes, (mx, my): (usize, usize), key: bool, skipped: &mut u32) {
        let (w, cw) = (self.mbw * 16, self.mbw * 8);
        let (h, ch) = (self.mbh * 16, self.mbh * 8);
        let i = my * self.mbw + mx;
        let (x, y) = (mx as i32 * 16, my as i32 * 16);
        let mut sy = [0u8; 256];
        let mut sc = [[0u8; 64]; 2];
        fetch(&src.y, w, h, x, y, 16, &mut sy);
        fetch(&src.u, cw, ch, x / 2, y / 2, 8, &mut sc[0]);
        fetch(&src.v, cw, ch, x / 2, y / 2, 8, &mut sc[1]);
        // Whole-block prediction from what is already drawn, for a picture that stands alone.
        let (mode, py, intra) = self.intra_luma(&sy, mx, my);
        if !key {
            let (pred, still) = self.predicted(mx, my);
            let mut tries = vec![pred, still, (0, 0)];
            for k in [(mx > 0).then(|| i - 1), (my > 0).then(|| i - self.mbw), Some(i)].into_iter().flatten() {
                if let Kind::Inter(v) = self.kinds[k] {
                    tries.push(v);
                }
            }
            let (mv, off) = self.search(&sy, before, (x, y), &tries);
            if off <= intra + 200 {
                let mut p = [0u8; 256];
                fetch(&before.y, w, h, x + mv.0, y + mv.1, 16, &mut p);
                let pc = [&before.u, &before.v].map(|plane| moved_chroma(plane, cw, ch, x / 2, y / 2, mv));
                let l = self.levels(&sy, &p, &sc, &pc, false);
                let cbp = pattern(&l, false);
                self.draw(&l, &p, &pc, (mx, my), false);
                if cbp == 0 && mv == still {
                    *skipped += 1;
                } else {
                    b.ue(*skipped);
                    *skipped = 0;
                    b.ue(0);
                    b.se(4 * (mv.0 - pred.0));
                    b.se(4 * (mv.1 - pred.1));
                    b.ue(INTER_CBP.iter().position(|c| *c == cbp).unwrap_or(0) as u32);
                    if cbp != 0 {
                        b.se(0);
                    }
                }
                self.counts[i] = [0; 24];
                self.write(b, &l, cbp, (mx, my), false);
                self.kinds[i] = Kind::Inter(mv);
                return;
            }
            b.ue(*skipped);
            *skipped = 0;
        }
        let pc = [self.dc_chroma(&self.shown.u, mx, my), self.dc_chroma(&self.shown.v, mx, my)];
        let l = self.levels(&sy, &py, &sc, &pc, true);
        let cbp = pattern(&l, true);
        self.draw(&l, &py, &pc, (mx, my), true);
        let kind = 1 + mode + 4 * u32::from(cbp >> 4) + 12 * u32::from(cbp & 15 != 0);
        b.ue(if key { kind } else { 5 + kind });
        b.ue(0);
        b.se(0);
        self.counts[i] = [0; 24];
        self.write(b, &l, cbp, (mx, my), true);
        self.kinds[i] = Kind::Intra;
    }

    /// The best of the block above going down, the one beside going across, or their mean.
    fn intra_luma(&self, src: &[u8; 256], mx: usize, my: usize) -> (u32, [u8; 256], u32) {
        let w = self.mbw * 16;
        let at = my * 16 * w + mx * 16;
        let top = (my > 0).then(|| &self.shown.y[at - w..at - w + 16]);
        let left = (mx > 0).then(|| -> [u8; 16] { std::array::from_fn(|r| self.shown.y[at + r * w - 1]) });
        let sum = |s: &[u8]| s.iter().map(|v| u32::from(*v)).sum::<u32>();
        let mean = match (top, &left) {
            (Some(t), Some(l)) => (sum(t) + sum(l) + 16) >> 5,
            (Some(t), None) => (sum(t) + 8) >> 4,
            (None, Some(l)) => (sum(l) + 8) >> 4,
            (None, None) => 128,
        };
        let flat = [mean as u8; 256];
        let mut best = (2, flat, sad(src, &flat));
        if let Some(t) = top {
            let p: [u8; 256] = std::array::from_fn(|k| t[k % 16]);
            let c = sad(src, &p);
            if c < best.2 {
                best = (0, p, c);
            }
        }
        if let Some(l) = left {
            let p: [u8; 256] = std::array::from_fn(|k| l[k / 16]);
            let c = sad(src, &p);
            if c < best.2 {
                best = (1, p, c);
            }
        }
        best
    }

    /// Chroma from the means of its edges, each quarter from the nearer (8.3.4.1).
    fn dc_chroma(&self, plane: &[u8], mx: usize, my: usize) -> [u8; 64] {
        let w = self.mbw * 8;
        let at = my * 8 * w + mx * 8;
        let top = |q: usize| (my > 0).then(|| (0..4).map(|k| u32::from(plane[at - w + 4 * q + k])).sum::<u32>());
        let left = |q: usize| (mx > 0).then(|| (0..4).map(|k| u32::from(plane[at + (4 * q + k) * w - 1])).sum::<u32>());
        let mean = |a: Option<u32>, b: Option<u32>| match (a, b) {
            (Some(a), Some(b)) => (a + b + 4) >> 3,
            (Some(a), None) | (None, Some(a)) => (a + 2) >> 2,
            (None, None) => 128,
        };
        let quarter = [
            mean(top(0), left(0)),
            if my > 0 { mean(top(1), None) } else { mean(None, left(0)) },
            if mx > 0 { mean(None, left(1)) } else { mean(top(0), None) },
            mean(top(1), left(1)),
        ];
        std::array::from_fn(|k| quarter[k / 32 * 2 + k % 8 / 4] as u8)
    }

    fn levels(&self, sy: &[u8; 256], py: &[u8; 256], sc: &[[u8; 64]; 2], pc: &[[u8; 64]; 2], intra: bool) -> Levels {
        let mut l = Levels::default();
        if sy == py && sc == pc {
            return l;
        }
        let third = if intra { 3 } else { 6 };
        let diff = |s: &[u8], p: &[u8], n: usize, bx: usize, by: usize| -> [i32; 16] {
            std::array::from_fn(|k| {
                let at = (by * 4 + k / 4) * n + bx * 4 + k % 4;
                i32::from(s[at]) - i32::from(p[at])
            })
        };
        let (mf, shift) = (MF[(self.qp % 6) as usize], 15 + self.qp / 6);
        let f = (1 << shift) / third;
        let mut dc = [0; 16];
        for by in 0..4 {
            for bx in 0..4 {
                let c = forward(&diff(sy, py, 16, bx, by));
                let out = &mut l.luma[by * 4 + bx];
                for k in 0..16 {
                    out[k] = quant(c[k], mf[position(k)], f, shift);
                }
                if intra {
                    dc[by * 4 + bx] = c[0];
                    out[0] = 0;
                }
            }
        }
        if intra {
            l.dc = hadamard(&dc).map(|v| quant(if v < 0 { -(-v >> 1) } else { v >> 1 }, mf[0], 2 * f, shift + 1));
        }
        let (mf, shift) = (MF[(self.qpc % 6) as usize], 15 + self.qpc / 6);
        let f = (1 << shift) / third;
        for p in 0..2 {
            let mut dc = [0; 4];
            for q in 0..4 {
                let c = forward(&diff(&sc[p], &pc[p], 8, q % 2, q / 2));
                dc[q] = c[0];
                for k in 1..16 {
                    l.chroma[p][q][k] = quant(c[k], mf[position(k)], f, shift);
                }
            }
            let [a, b, c, d] = dc;
            l.chroma_dc[p] = [a + b + c + d, a - b + c - d, a + b - c - d, a - b - c + d].map(|v| quant(v, mf[0], 2 * f, shift + 1));
        }
        l
    }

    /// Rebuilds the block as a decoder does.
    fn draw(&mut self, l: &Levels, py: &[u8; 256], pc: &[[u8; 64]; 2], (mx, my): (usize, usize), intra: bool) {
        let w = self.mbw * 16;
        let (v, per) = (V[(self.qp % 6) as usize], self.qp / 6);
        let dc = intra.then(|| {
            hadamard(&l.dc).map(|f| if per >= 2 { (f * v[0]) << (per - 2) } else { (f * v[0] + (1 << (1 - per))) >> (2 - per) })
        });
        let at = my * 16 * w + mx * 16;
        for k in 0..16 {
            let mut c: [i32; 16] = std::array::from_fn(|i| (l.luma[k][i] * v[position(i)]) << per);
            if let Some(dc) = &dc {
                c[0] = dc[k];
            }
            place(&mut self.shown.y, w, at, py, 16, k % 4, k / 4, &c);
        }
        let w = self.mbw * 8;
        let at = my * 8 * w + mx * 8;
        let (v, per) = (V[(self.qpc % 6) as usize], self.qpc / 6);
        for (p, plane) in [&mut self.shown.u, &mut self.shown.v].into_iter().enumerate() {
            let [a, b, c, d] = l.chroma_dc[p];
            let dc = [a + b + c + d, a - b + c - d, a + b - c - d, a - b - c + d].map(|f| ((f * v[0]) << per) >> 1);
            for q in 0..4 {
                let mut c: [i32; 16] = std::array::from_fn(|i| (l.chroma[p][q][i] * v[position(i)]) << per);
                c[0] = dc[q];
                place(plane, w, at, &pc[p], 8, q % 2, q / 2, &c);
            }
        }
    }

    /// What codes the count of the block at (`bx`, `by`) of the grid `side` wide from `base`.
    fn near(&self, (mx, my): (usize, usize), base: usize, side: usize, bx: usize, by: usize) -> Near {
        let i = my * self.mbw + mx;
        let get = |m: usize, x: usize, y: usize| self.counts[m][base + y * side + x];
        let a = if bx > 0 { Some(get(i, bx - 1, by)) } else { (mx > 0).then(|| get(i - 1, side - 1, by)) };
        let b = if by > 0 { Some(get(i, bx, by - 1)) } else { (my > 0).then(|| get(i - self.mbw, bx, side - 1)) };
        Near::Count(match (a, b) {
            (Some(a), Some(b)) => (a + b + 1) >> 1,
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => 0,
        })
    }

    /// The coefficients the pattern says are there, in their order.
    fn write(&mut self, b: &mut Bits, l: &Levels, cbp: u8, at: (usize, usize), intra: bool) {
        let i = at.1 * self.mbw + at.0;
        let zig = |c: &[i32; 16]| -> [i32; 16] { std::array::from_fn(|k| c[ZIGZAG[k]]) };
        if intra {
            block(b, &zig(&l.dc), self.near(at, 0, 4, 0, 0));
        }
        for e in 0..4 {
            if cbp >> e & 1 == 0 {
                continue;
            }
            for k in 0..4 {
                let (bx, by) = (e % 2 * 2 + k % 2, e / 2 * 2 + k / 2);
                let near = self.near(at, 0, 4, bx, by);
                let c = zig(&l.luma[by * 4 + bx]);
                self.counts[i][by * 4 + bx] = block(b, if intra { &c[1..] } else { &c }, near);
            }
        }
        if cbp >> 4 != 0 {
            for p in 0..2 {
                block(b, &l.chroma_dc[p], Near::ChromaDc);
            }
        }
        if cbp >> 4 == 2 {
            for p in 0..2 {
                for q in 0..4 {
                    let base = 16 + 4 * p;
                    let near = self.near(at, base, 2, q % 2, q / 2);
                    self.counts[i][base + q] = block(b, &zig(&l.chroma[p][q])[1..], near);
                }
            }
        }
    }
}

/// Which quarters of the luma, and what of the chroma, have coefficients.
fn pattern(l: &Levels, intra: bool) -> u8 {
    let any = |c: &[i32]| c.iter().any(|v| *v != 0);
    let mut luma = 0;
    for (k, c) in l.luma.iter().enumerate() {
        if any(c) {
            luma |= 1 << (k / 8 * 2 + k % 4 / 2);
        }
    }
    if intra && luma != 0 {
        luma = 15;
    }
    let chroma = if l.chroma.iter().flatten().any(|c| any(c)) {
        2
    } else {
        u8::from(l.chroma_dc.iter().any(|c| any(c)))
    };
    luma | chroma << 4
}

/// Adds the transformed residue `c` to the prediction, block (`bx`, `by`) of a macroblock.
#[allow(clippy::too_many_arguments)]
fn place(plane: &mut [u8], w: usize, at: usize, pred: &[u8], n: usize, bx: usize, by: usize, c: &[i32; 16]) {
    let r = if c.iter().all(|v| *v == 0) { [0; 16] } else { inverse(c) };
    for (k, d) in r.iter().enumerate() {
        let (x, y) = (bx * 4 + k % 4, by * 4 + k / 4);
        plane[at + y * w + x] = (i32::from(pred[y * n + x]) + d).clamp(0, 255) as u8;
    }
}

/// Chroma moved by half the luma's whole pixels: halfway is the mean of its neighbours.
fn moved_chroma(p: &[u8], w: usize, h: usize, x: i32, y: i32, mv: Mv) -> [u8; 64] {
    let (dx, dy) = (mv.0 & 1, mv.1 & 1);
    let mut a = [0u8; 81];
    fetch(p, w, h, x + (mv.0 >> 1), y + (mv.1 >> 1), 9, &mut a);
    std::array::from_fn(|k| {
        let i = k / 8 * 9 + k % 8;
        let g = |j: usize| i32::from(a[j]);
        let (fx, fy) = (4 * dx, 4 * dy);
        (((8 - fx) * (8 - fy) * g(i) + fx * (8 - fy) * g(i + 1) + (8 - fx) * fy * g(i + 9) + fx * fy * g(i + 10) + 32) >> 6) as u8
    })
}
