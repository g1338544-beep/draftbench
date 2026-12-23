//! Parasolid XT transmit files (`.x_t` text, `.x_b` binary), written from the published
//! "Parasolid XT Format Reference". This module is the node stream both directions share: the
//! base schema, the schema edits newer files carry, and the text and binary encodings.
//! [`read`] restates a file as STEP for the STEP reader; [`write`] restates our STEP export.
//!
//! Files are untrusted: every length is checked against the bytes left, and references that lead
//! nowhere read as null.

use std::collections::HashMap;
use std::rc::Rc;

pub(crate) mod read;
#[cfg(test)]
mod tests;
pub(crate) mod write;

/// Largest XT file we read.
pub const MAX_XT_BYTES: usize = 512 << 20;
const MAX_NODES: usize = 20_000_000;
/// The null real of the format; null integers are -32764.
const NULL_REAL: f64 = -3.14158e13;
const NULL_INT: i32 = -32764;

/// Fields of the node types in schema 13006, one type per line:
/// `type name:code:count[:-]` (count 0 a single value, 1 as many as the node says, else fixed;
/// `:-` not transmitted). Restated from cadmpeg-parasolid (Apache-2.0, see ATTRIBUTION.md).
const SCHEMA: &str = include_str!("schema_13006.txt");

type R<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
struct Field {
    name: String,
    ty: u8,
    count: usize,
    sent: bool,
}

#[derive(Debug, Default)]
struct Def {
    fields: Vec<Field>,
}

/// Numbers one value of a type holds (a vector three).
fn width(ty: u8) -> usize {
    match ty {
        b'v' | b'h' => 3,
        b'i' => 2,
        b'b' => 6,
        _ => 1,
    }
}

impl Def {
    fn variable(&self) -> bool {
        self.fields.iter().any(|f| f.count == 1 && f.sent)
    }
}

/// A node: its values flat, in field order; null is NaN, a pointer the node's index (0 none), a
/// character its code.
#[derive(Clone, Debug)]
pub(crate) struct Node {
    kind: u16,
    def: Rc<Def>,
    var: usize,
    vals: Vec<f64>,
}

impl Node {
    fn span(&self, name: &str) -> Option<(usize, usize)> {
        let mut at = 0;
        for f in self.def.fields.iter().filter(|f| f.sent) {
            let n = width(f.ty) * if f.count == 1 { self.var } else { f.count.max(1) };
            if f.name == name {
                return Some((at, n));
            }
            at += n;
        }
        None
    }
    fn all(&self, name: &str) -> &[f64] {
        self.span(name).and_then(|(a, n)| self.vals.get(a..a + n)).unwrap_or(&[])
    }
    fn f(&self, name: &str) -> Option<f64> {
        self.all(name).first().copied().filter(|x| x.is_finite())
    }
    fn ptr(&self, name: &str) -> u32 {
        self.f(name).filter(|x| *x >= 0.0 && *x < 4e9).map_or(0, |x| x as u32)
    }
    fn ptrs(&self, name: &str) -> Vec<u32> {
        self.all(name).iter().map(|x| if *x >= 0.0 && *x < 4e9 { *x as u32 } else { 0 }).collect()
    }
    fn v(&self, name: &str) -> Option<[f64; 3]> {
        match self.all(name) {
            [x, y, z] if x.is_finite() && y.is_finite() && z.is_finite() => Some([*x, *y, *z]),
            _ => None,
        }
    }
    fn ch(&self, name: &str) -> u8 {
        self.f(name).filter(|x| (0.0..256.0).contains(x)).map_or(b'?', |x| x as u8)
    }
    /// `+` is true.
    fn plus(&self) -> bool {
        self.ch("sense") != b'-'
    }
    fn set(&mut self, name: &str, v: &[f64]) {
        if let Some((a, n)) = self.span(name)
            && n == v.len()
            && let Some(s) = self.vals.get_mut(a..a + n)
        {
            s.copy_from_slice(v);
        }
    }
}

/// The base schema.
fn base() -> HashMap<u16, Rc<Def>> {
    let mut out = HashMap::new();
    for line in SCHEMA.lines() {
        let mut it = line.split_whitespace();
        let Some(kind) = it.next().and_then(|k| k.parse().ok()) else { continue };
        let fields = it
            .filter_map(|f| {
                let mut p = f.split(':');
                Some(Field {
                    name: p.next()?.to_string(),
                    ty: *p.next()?.as_bytes().first()?,
                    count: p.next()?.parse().ok()?,
                    sent: p.next().is_none(),
                })
            })
            .collect();
        out.insert(kind, Rc::new(Def { fields }));
    }
    out
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Enc {
    Text,
    Big,
    Little,
}

struct Rd<'a> {
    b: &'a [u8],
    at: usize,
    enc: Enc,
}

const SHORT: &str = "the Parasolid file ends too early";

impl Rd<'_> {
    fn take<const N: usize>(&mut self) -> R<[u8; N]> {
        let s = self.b.get(self.at..self.at + N).and_then(|s| <[u8; N]>::try_from(s).ok()).ok_or(SHORT)?;
        self.at += N;
        Ok(if self.enc == Enc::Little {
            let mut s = s;
            s.reverse();
            s
        } else {
            s
        })
    }
    fn left(&self) -> usize {
        self.b.len().saturating_sub(self.at)
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }
    /// A number of a text file and the space that ends it; `?` is null and has no space.
    fn num(&mut self) -> R<f64> {
        while self.peek() == Some(b' ') {
            self.at += 1;
        }
        let a = self.at;
        if self.peek() == Some(b'?') {
            self.at += 1;
            return Ok(f64::NAN);
        }
        while self.peek().is_some_and(|c| matches!(c, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E')) {
            self.at += 1;
        }
        let s = self.b.get(a..self.at).and_then(|s| std::str::from_utf8(s).ok()).unwrap_or("");
        let x = s
            .parse::<f64>()
            .map_err(|_| if self.at >= self.b.len() { SHORT.to_string() } else { format!("unreadable number in the Parasolid file at byte {a}") })?;
        if self.peek() == Some(b' ') {
            self.at += 1;
        }
        Ok(x)
    }
    fn char(&mut self) -> R<f64> {
        let [c] = self.take::<1>()?;
        if self.enc == Enc::Text && c == b'\\' {
            let [e] = self.take::<1>()?;
            return Ok(f64::from(match e {
                b'n' => b'\n',
                b'r' => b'\r',
                b'0' => 0,
                b'9' => b' ',
                e => e,
            }));
        }
        Ok(f64::from(c))
    }
    fn short(&mut self) -> R<i32> {
        if self.enc == Enc::Text { Ok(self.num()? as i32) } else { Ok(i32::from(i16::from_be_bytes(self.take()?))) }
    }
    fn long(&mut self) -> R<i64> {
        if self.enc == Enc::Text { Ok(self.num()? as i64) } else { Ok(i64::from(i32::from_be_bytes(self.take()?))) }
    }
    /// A small non-negative number (a pointer or an element count).
    fn positive(&mut self) -> R<f64> {
        if self.enc == Enc::Text {
            return self.num();
        }
        let r = i64::from(self.short()?);
        let (q, r) = if r < 0 { (i64::from(self.short()?), -r) } else { (0, r) };
        let x = q * 32767 + r - 1;
        if x < 0 { Err("bad pointer in the Parasolid file".into()) } else { Ok(x as f64) }
    }
    fn real(&mut self) -> R<f64> {
        if self.enc == Enc::Text {
            return self.num();
        }
        let x = f64::from_be_bytes(self.take()?);
        Ok(if (x - NULL_REAL).abs() < 1.0 { f64::NAN } else { x })
    }
    fn text(&mut self, n: usize) -> R<String> {
        if n > self.left() {
            return Err(SHORT.into());
        }
        let s = self.b.get(self.at..self.at + n).unwrap_or(&[]);
        self.at += n;
        Ok(String::from_utf8_lossy(s).to_string())
    }
    fn short_string(&mut self) -> R<String> {
        let n = if self.enc == Enc::Text { self.num()? as usize } else { usize::from(self.take::<1>()?[0]) };
        self.text(n)
    }
    fn value(&mut self, ty: u8, single: bool, out: &mut Vec<f64>) -> R<()> {
        let text = self.enc == Enc::Text;
        match ty {
            b'p' => out.push(self.positive()?),
            b'f' => out.push(self.real()?),
            b'v' | b'h' | b'i' | b'b' => {
                let n = width(ty);
                if text && matches!(ty, b'v' | b'h') {
                    let x = self.num()?;
                    if x.is_nan() {
                        out.extend([f64::NAN; 3]);
                    } else {
                        out.extend([x, self.num()?, self.num()?]);
                    }
                } else {
                    for _ in 0..n {
                        let x = self.real()?;
                        out.push(x);
                    }
                }
            }
            b'c' => {
                while text && single && self.peek() == Some(b' ') {
                    self.at += 1;
                }
                out.push(self.char()?);
            }
            b'l' => {
                while text && self.peek() == Some(b' ') {
                    self.at += 1;
                }
                let [c] = self.take::<1>()?;
                out.push(f64::from(u8::from(matches!(c, b'T' | b'1' | 1))));
            }
            b'u' if text => out.push(self.num()?),
            b'u' => out.push(f64::from(self.take::<1>()?[0])),
            b'n' | b'w' if text => out.push(self.num()?),
            b'n' | b'w' => {
                let x = self.short()?;
                out.push(if ty == b'n' && x == NULL_INT {
                    f64::NAN
                } else if ty == b'w' {
                    f64::from(x as u16)
                } else {
                    f64::from(x)
                });
            }
            b'd' | b't' if text => out.push(self.num()?),
            b'd' | b't' => {
                let x = self.long()?;
                out.push(if x == i64::from(NULL_INT) { f64::NAN } else { x as f64 });
            }
            t => return Err(format!("field type '{}' is not supported", char::from(t))),
        }
        Ok(())
    }
    /// A field description inside a schema edit.
    fn field(&mut self) -> R<Field> {
        let name = self.short_string()?;
        let class = self.short()?;
        let count = self.positive()? as usize;
        let ty = if class != 0 { b'p' } else { self.short_string()?.bytes().next().ok_or("empty field type")? };
        let mut sent = true;
        if count == 1 {
            let mut l = Vec::new();
            self.value(b'l', true, &mut l)?;
            sent = l.first() == Some(&1.0);
            if self.enc == Enc::Text && self.peek() == Some(b' ') {
                self.at += 1;
            }
        }
        Ok(Field { name, ty, count, sent })
    }
    /// The fields of a node type where it is first used, as edits of the base schema's.
    fn edits(&mut self, base: Option<&Rc<Def>>) -> R<Rc<Def>> {
        let n = if self.enc == Enc::Text { self.num()? as usize } else { usize::from(self.take::<1>()?[0]) };
        if n == 255
            && let Some(b) = base
        {
            return Ok(b.clone());
        }
        let mut fields = Vec::new();
        let Some(base) = base else {
            self.short_string()?;
            self.short_string()?;
            for _ in 0..n {
                fields.push(self.field()?);
            }
            return Ok(Rc::new(Def { fields }));
        };
        let mut old = base.fields.iter();
        loop {
            while self.enc == Enc::Text && self.peek() == Some(b' ') {
                self.at += 1;
            }
            match self.text(1)?.as_str() {
                "C" => fields.push(old.next().cloned().ok_or("schema edit past the end of a node type")?),
                "D" => {
                    old.next();
                }
                "I" | "A" => fields.push(self.field()?),
                "Z" => break,
                c => return Err(format!("unknown schema edit '{c}'")),
            }
            if fields.len() > 4096 {
                return Err("schema with too many fields".into());
            }
        }
        if fields.len() != n {
            return Err("schema edits do not add up".into());
        }
        Ok(Rc::new(Def { fields }))
    }
}

/// A read file: its nodes by index, and the index of the first (the root).
pub(crate) struct File {
    nodes: HashMap<u32, Node>,
    root: u32,
}

/// Where the data starts: after the text header, when there is one.
fn data_start(b: &[u8]) -> usize {
    const END: &[u8] = b"**END_OF_HEADER";
    let head = b.get(..b.len().min(1 << 20)).unwrap_or(b);
    match head.windows(END.len()).position(|w| w == END) {
        Some(p) => head.iter().skip(p).position(|c| *c == b'\n').map_or(p + END.len(), |n| p + n + 1),
        None => head.iter().position(|c| !c.is_ascii_whitespace()).unwrap_or(0),
    }
}

/// Is this a partition: a session's bodies with their history, not a part handed over?
fn is_partition(b: &[u8]) -> bool {
    let d = b.get(data_start(b)..).unwrap_or(&[]);
    d.get(..d.len().min(200)).is_some_and(|h| h.windows(11).any(|w| w == b"(partition)"))
}

/// Does this look like an XT file?
pub fn is_xt(b: &[u8]) -> bool {
    let d = b.get(data_start(b)..).unwrap_or(&[]);
    let near = d.get(..d.len().min(400)).unwrap_or(d);
    near.windows(4).any(|w| w == b"SCH_")
}

pub(crate) fn parse(bytes: &[u8]) -> R<File> {
    if bytes.len() > MAX_XT_BYTES {
        return Err("Parasolid file too large".into());
    }
    let data = bytes.get(data_start(bytes)..).unwrap_or(&[]);
    let stripped: Vec<u8>;
    let mut r = match data {
        [b'T', rest @ ..] => {
            stripped = rest.iter().copied().filter(|c| !matches!(c, b'\r' | b'\n')).collect();
            Rd { b: &stripped, at: 0, enc: Enc::Text }
        }
        [b'P', b'S', 0, 0, rest @ ..] => Rd { b: rest, at: 0, enc: Enc::Big },
        [b'P', b'S', 0, 1, order, real, _, rest @ ..] => {
            if *real != 0 {
                return Err("this binary Parasolid file uses a number format of old VAX machines".into());
            }
            Rd { b: rest, at: 0, enc: if *order == 0 { Enc::Big } else { Enc::Little } }
        }
        [b'B', a, _, rest @ ..] => {
            let (at, enc) = if *a == 0 { (0, Enc::Big) } else { (0, Enc::Little) };
            let _ = rest;
            Rd { b: data.get(1..).unwrap_or(&[]), at, enc }
        }
        _ => return Err("this is not a Parasolid transmit file".into()),
    };
    let n = r.short()?;
    r.text(usize::try_from(n).map_err(|_| SHORT)?)?;
    let n = r.long()?;
    let schema = r.text(usize::try_from(n).map_err(|_| SHORT)?)?;
    let parts: Vec<&str> = schema.split('_').collect();
    if parts.first() != Some(&"SCH") || parts.len() < 3 {
        return Err("Parasolid file without a schema name".into());
    }
    let embedded = parts.len() >= 4;
    if embedded {
        r.short()?;
    }
    let user = usize::try_from(r.long()?).unwrap_or(0);
    if user > 1024 {
        return Err("Parasolid file with a bad user field size".into());
    }
    let version = parts.last().and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
    let start = r.at;
    if embedded {
        return nodes(&mut r, HashMap::new(), true, user, &schema);
    }
    // A file in a schema of its own names no fields. The layouts known are tried, the likeliest
    // for its version first: a wrong one soon stops making sense.
    let order = match version {
        0..13_000 => [Layout::Twelve, Layout::Thirteen, Layout::Nineteen],
        13_000..15_000 => [Layout::Thirteen, Layout::Nineteen, Layout::Twelve],
        _ => [Layout::Nineteen, Layout::Thirteen, Layout::Twelve],
    };
    let mut first = None;
    for l in order {
        r.at = start;
        match nodes(&mut r, layout(l), false, user, &schema) {
            Ok(f) => return Ok(f),
            Err(e) => first = first.or(Some(e)),
        }
    }
    Err(first.unwrap_or_else(|| SHORT.into()))
}

/// Node layouts of schemas that files do not spell out.
#[derive(Clone, Copy)]
enum Layout {
    /// Up to 12: attribute definitions without field names.
    Twelve,
    /// The base schema.
    Thirteen,
    /// 19 and its neighbours: lists in another order, and index maps on bodies and pointer lists (as
    /// newer files describe the same fields in their schema edits).
    Nineteen,
}

fn layout(l: Layout) -> HashMap<u16, Rc<Def>> {
    let mut defs = base();
    let field = |name: &str, ty: u8, count: usize| Field { name: name.into(), ty, count, sent: true };
    let mut set = |kind: u16, f: &dyn Fn(&[Field]) -> Vec<Field>| {
        if let Some(d) = defs.get(&kind) {
            let fields = f(&d.fields);
            defs.insert(kind, Rc::new(Def { fields }));
        }
    };
    match l {
        Layout::Twelve => set(80, &|f| f.iter().filter(|f| f.name != "field_names").cloned().collect()),
        Layout::Thirteen => {}
        Layout::Nineteen => {
            set(12, &|f| {
                let mut f = f.to_vec();
                f.push(field("index_map_offset", b'd', 0));
                f.extend(["index_map", "node_id_index_map", "schema_embedding_map"].map(|n| field(n, b'p', 0)));
                f
            });
            set(70, &|_| {
                vec![
                    field("node_id", b'd', 0),
                    field("list_type", b'u', 0),
                    field("notransmit", b'l', 0),
                    field("owner", b'p', 0),
                    field("next", b'p', 0),
                    field("previous", b'p', 0),
                    field("list_length", b'd', 0),
                    field("block_length", b'd', 0),
                    field("finger_index", b'd', 0),
                    field("finger_block", b'p', 0),
                    field("list_block", b'p', 0),
                ]
            });
            set(74, &|f| {
                let mut f = f.to_vec();
                f.insert(1, field("index_map_offset", b'd', 0));
                f
            });
        }
    }
    defs
}

/// The nodes that follow a file's header.
fn nodes(r: &mut Rd, mut defs: HashMap<u16, Rc<Def>>, embedded: bool, user: usize, schema: &str) -> R<File> {
    let base = if embedded { base() } else { HashMap::new() };
    let mut file = File { nodes: HashMap::new(), root: 0 };
    loop {
        let kind = u16::try_from(r.short()?).map_err(|_| "bad node type in the Parasolid file")?;
        if kind == 1 {
            break;
        }
        let def = match defs.get(&kind) {
            Some(d) => d.clone(),
            None if embedded => {
                let d = r.edits(base.get(&kind)).map_err(|e| format!("node type {kind}: {e}"))?;
                defs.insert(kind, d.clone());
                d
            }
            None => return Err(format!("unknown Parasolid node type {kind} (schema {schema})")),
        };
        let var = if def.variable() { usize::try_from(r.long()?).map_err(|_| SHORT)? } else { 0 };
        if var > r.left() {
            return Err(SHORT.into());
        }
        let index = r.positive()? as u32;
        let mut vals = Vec::new();
        for f in def.fields.iter().filter(|f| f.sent) {
            let n = if f.count == 1 { var } else { f.count.max(1) };
            if n > r.left() {
                return Err(SHORT.into());
            }
            for k in 0..n {
                // Older files list fewer owner kinds.
                if r.enc == Enc::Text && f.name == "legal_owners" && !matches!(r.peek(), Some(b'T' | b'F' | b' ')) {
                    vals.extend(std::iter::repeat_n(0.0, n - k));
                    break;
                }
                r.value(f.ty, f.count == 0, &mut vals).map_err(|e| format!("node type {kind}, field {}: {e}", f.name))?;
            }
        }
        if user > 0 && (kind == 17 || def.fields.first().is_some_and(|f| f.name.ends_with("node_id"))) {
            for _ in 0..user {
                r.long()?;
            }
        }
        if file.root == 0 {
            file.root = index;
        }
        file.nodes.insert(index, Node { kind, def, var, vals });
        if file.nodes.len() > MAX_NODES {
            return Err("Parasolid file with too many nodes".into());
        }
    }
    if file.nodes.is_empty() {
        return Err("the Parasolid file is empty".into());
    }
    Ok(file)
}

/// The nodes (the first is index 1) as a transmit file.
pub(crate) fn emit(nodes: &[Node], binary: bool, thirteen: bool) -> Vec<u8> {
    let (version, name) = if thirteen { ("1300000", "SCH_1300000_13006") } else { ("1200000", "SCH_1200000_12006") };
    let version = format!(": TRANSMIT FILE created by modeller version {version}");
    let mut out = String::from("**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz**************************\n");
    out.push_str("**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789**************************\n");
    // Every value has at least one character and every line at most 80.
    out.push_str("**PART1;\nMC=unknown;\nMC_MODEL=unknown;\nMC_ID=unknown;\nOS=unknown;\nOS_RELEASE=unknown;\nFRU=DraftNew;\nAPPL=DraftNew;\nSITE=unknown;\nUSER=unknown;\n");
    out.push_str(if binary { "FORMAT=binary;\n" } else { "FORMAT=text;\n" });
    out.push_str(&format!("GUISE=transmit;\n**PART2;\nSCH={name};\nUSFLD_SIZE=0;\n**PART3;\n"));
    out.push_str("**END_OF_HEADER*****************************************************************\n");
    if binary {
        let mut b = out.into_bytes();
        b.extend(b"PS\0\0");
        b.extend((version.len() as i16).to_be_bytes());
        b.extend(version.as_bytes());
        b.extend((name.len() as i32).to_be_bytes());
        b.extend(name.as_bytes());
        b.extend(0i32.to_be_bytes());
        let positive = |b: &mut Vec<u8>, x: f64| {
            let x = x as i64;
            if x < 32766 {
                b.extend(((x + 1) as i16).to_be_bytes());
            } else {
                b.extend((-((x % 32767 + 1) as i16)).to_be_bytes());
                b.extend(((x / 32767) as i16).to_be_bytes());
            }
        };
        for (i, n) in nodes.iter().enumerate() {
            b.extend((n.kind as i16).to_be_bytes());
            if n.def.variable() {
                b.extend((n.var as i32).to_be_bytes());
            }
            positive(&mut b, i as f64 + 1.0);
            each(n, |ty, v| match ty {
                b'p' => positive(&mut b, v.first().copied().unwrap_or(0.0)),
                b'c' | b'u' | b'l' => b.extend(v.iter().map(|x| *x as u8)),
                b'n' | b'w' => b.extend(v.iter().flat_map(|x| (if x.is_nan() { NULL_INT as i16 } else { *x as i16 }).to_be_bytes())),
                b'd' | b't' => b.extend(v.iter().flat_map(|x| (if x.is_nan() { NULL_INT } else { *x as i32 }).to_be_bytes())),
                _ => b.extend(v.iter().flat_map(|x| (if x.is_nan() { NULL_REAL } else { *x }).to_be_bytes())),
            });
        }
        b.extend(1i16.to_be_bytes());
        positive(&mut b, 0.0);
        return b;
    }
    use std::fmt::Write as _;
    let mut s = String::new();
    let _ = write!(s, "T{} {version}{} {name}0 ", version.len(), name.len());
    for (i, n) in nodes.iter().enumerate() {
        let _ = write!(s, "{} ", n.kind);
        if n.def.variable() {
            let _ = write!(s, "{} ", n.var);
        }
        let _ = write!(s, "{} ", i + 1);
        each(n, |ty, v| match ty {
            b'c' => s.extend(v.iter().map(|x| char::from(*x as u8))),
            b'l' => s.push(if v.first() == Some(&1.0) { 'T' } else { 'F' }),
            b'v' | b'h' if v.iter().any(|x| x.is_nan()) => s.push('?'),
            _ => {
                for x in v {
                    if x.is_nan() {
                        s.push('?');
                    } else if *x == 0.0 {
                        s.push_str("0 ");
                    } else if x.abs() < 1e-5 || x.abs() >= 1e15 {
                        let _ = write!(s, "{x:e} ");
                    } else {
                        let _ = write!(s, "{x} ");
                    }
                }
            }
        });
    }
    s.push_str("1 0 ");
    // Lines of at most 80 characters, broken before a space: line ends are no part of the data,
    // and a space at the end of a line gets lost in mail and editors.
    let mut rest = s.as_str();
    while rest.len() > 80 {
        let cut = rest.get(1..80).and_then(|h| h.rfind(' ')).map_or(80, |p| p + 1);
        let (line, tail) = rest.split_at(cut);
        out.push_str(line);
        out.push('\n');
        rest = tail;
    }
    out.push_str(rest);
    out.push('\n');
    out.into_bytes()
}

/// The sent values of a node with their type.
fn each(n: &Node, mut f: impl FnMut(u8, &[f64])) {
    let mut at = 0;
    for d in n.def.fields.iter().filter(|f| f.sent) {
        let w = width(d.ty);
        for _ in 0..if d.count == 1 { n.var } else { d.count.max(1) } {
            f(d.ty, n.vals.get(at..at + w).unwrap_or(&[]));
            at += w;
        }
    }
}
