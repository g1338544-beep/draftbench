//! Modbus TCP, from its public specification (modbus.org): just enough of a client to run a live
//! simulation from a PLC. Each round it writes the simulation's sensors to the PLC and reads the
//! PLC's outputs:
//!
//! - outputs, PLC → simulation: coils (function 1) and holding registers (function 3);
//! - inputs, simulation → PLC: coils (function 15) and holding registers (function 16), at other
//!   addresses, since a client can't write a PLC's discrete inputs.
//!
//! Every length and count from the wire is checked; a wrong answer is an error, never a panic.

use std::io::{Read, Write};

/// Most of each kind in one message (the specification's limits).
const MAX_BITS: usize = 1968;
const MAX_WORDS: usize = 123;

/// Where a simulation's signals are in the PLC (addresses counted from 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Map {
    pub unit: u8,
    /// Coils read: the actuators' switches.
    pub out_bits: u16,
    /// Holding registers read: the robots' points.
    pub out_words: u16,
    /// Coils written: sensors and end switches.
    pub in_bits: u16,
    /// Holding registers written: where the robots stand.
    pub in_words: u16,
}

impl Default for Map {
    fn default() -> Self {
        Map { unit: 1, out_bits: 0, out_words: 0, in_bits: 100, in_words: 100 }
    }
}

pub struct Client<S> {
    stream: S,
    unit: u8,
    id: u16,
}

type Answer<T> = Result<T, String>;

impl<S: Read + Write> Client<S> {
    pub fn new(stream: S, unit: u8) -> Self {
        Client { stream, unit, id: 0 }
    }

    /// Sends `pdu` and gives back the answer's bytes after the function code.
    fn ask(&mut self, pdu: &[u8]) -> Answer<Vec<u8>> {
        let function = *pdu.first().ok_or("empty message")?;
        self.id = self.id.wrapping_add(1);
        let len = u16::try_from(pdu.len() + 1).map_err(|_| "message too long")?;
        let mut out = Vec::with_capacity(7 + pdu.len());
        out.extend(self.id.to_be_bytes());
        out.extend([0, 0]);
        out.extend(len.to_be_bytes());
        out.push(self.unit);
        out.extend(pdu);
        self.stream.write_all(&out).map_err(|e| e.to_string())?;
        let mut head = [0u8; 7];
        self.stream.read_exact(&mut head).map_err(|e| e.to_string())?;
        let [a, b, p, q, l, m, _] = head;
        let size = usize::from(u16::from_be_bytes([l, m]));
        if [p, q] != [0, 0] || !(3..=260).contains(&size) {
            return Err("this is not a Modbus TCP device".into());
        }
        let mut body = vec![0u8; size - 1];
        self.stream.read_exact(&mut body).map_err(|e| e.to_string())?;
        if u16::from_be_bytes([a, b]) != self.id {
            return Err("the PLC answered another question".into());
        }
        let (code, rest) = body.split_first().ok_or("empty answer")?;
        if *code == function | 0x80 {
            return Err(match rest.first() {
                Some(1) => format!("the PLC does not support function {function}"),
                Some(2) => format!("function {function}: the PLC has no such address"),
                Some(3) => format!("function {function}: the PLC refuses that many"),
                other => format!("function {function}: the PLC reports error {}", other.copied().unwrap_or(0)),
            });
        }
        if *code != function {
            return Err("the PLC answered another question".into());
        }
        Ok(rest.to_vec())
    }

    pub fn read_coils(&mut self, at: u16, n: usize) -> Answer<Vec<bool>> {
        if n == 0 {
            return Ok(Vec::new());
        }
        let count = u16::try_from(n).ok().filter(|_| n <= MAX_BITS).ok_or("too many bits")?;
        let mut pdu = vec![1];
        pdu.extend(at.to_be_bytes());
        pdu.extend(count.to_be_bytes());
        let r = self.ask(&pdu)?;
        let bytes = r.get(1..).filter(|b| b.len() >= n.div_ceil(8)).ok_or("the PLC's answer is too short")?;
        Ok((0..n).map(|i| bytes.get(i / 8).is_some_and(|b| b >> (i % 8) & 1 == 1)).collect())
    }

    pub fn read_registers(&mut self, at: u16, n: usize) -> Answer<Vec<u16>> {
        if n == 0 {
            return Ok(Vec::new());
        }
        let count = u16::try_from(n).ok().filter(|_| n <= MAX_WORDS).ok_or("too many registers")?;
        let mut pdu = vec![3];
        pdu.extend(at.to_be_bytes());
        pdu.extend(count.to_be_bytes());
        let r = self.ask(&pdu)?;
        let words: Vec<u16> =
            r.get(1..).unwrap_or_default().chunks_exact(2).filter_map(|b| Some(u16::from_be_bytes([*b.first()?, *b.get(1)?]))).collect();
        if words.len() < n { Err("the PLC's answer is too short".into()) } else { Ok(words.into_iter().take(n).collect()) }
    }

    pub fn write_coils(&mut self, at: u16, bits: &[bool]) -> Answer<()> {
        if bits.is_empty() {
            return Ok(());
        }
        let count = u16::try_from(bits.len()).ok().filter(|_| bits.len() <= MAX_BITS).ok_or("too many bits")?;
        let bytes: Vec<u8> = bits.chunks(8).map(|c| c.iter().enumerate().fold(0, |b, (i, on)| b | u8::from(*on) << i)).collect();
        let mut pdu = vec![15];
        pdu.extend(at.to_be_bytes());
        pdu.extend(count.to_be_bytes());
        pdu.push(u8::try_from(bytes.len()).map_err(|_| "too many bits")?);
        pdu.extend(bytes);
        self.ask(&pdu).map(|_| ())
    }

    pub fn write_registers(&mut self, at: u16, words: &[u16]) -> Answer<()> {
        if words.is_empty() {
            return Ok(());
        }
        let count = u16::try_from(words.len()).ok().filter(|_| words.len() <= MAX_WORDS).ok_or("too many registers")?;
        let mut pdu = vec![16];
        pdu.extend(at.to_be_bytes());
        pdu.extend(count.to_be_bytes());
        pdu.push(u8::try_from(words.len() * 2).map_err(|_| "too many registers")?);
        pdu.extend(words.iter().flat_map(|w| w.to_be_bytes()));
        self.ask(&pdu).map(|_| ())
    }
}

/// The signals a link carries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Signals {
    pub bits: Vec<bool>,
    pub words: Vec<u16>,
}

/// How a link is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Connecting,
    Connected,
    Failed(String),
}

#[cfg(not(target_arch = "wasm32"))]
pub use link::Link;

#[cfg(not(target_arch = "wasm32"))]
mod link {
    use std::net::{TcpStream, ToSocketAddrs};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use super::{Answer, Client, Map, Signals, State};

    #[derive(Default)]
    struct Shared {
        inputs: Signals,
        outputs: Signals,
        state: State,
        rounds: u64,
    }

    /// A connection kept up in the background: signals go round about 30 times a second.
    pub struct Link {
        shared: Arc<Mutex<Shared>>,
        stop: Arc<AtomicBool>,
    }

    fn connect(address: &str) -> Answer<TcpStream> {
        let address = address.trim();
        let full = if address.contains(':') { address.to_string() } else { format!("{address}:502") };
        let to = full.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no such address")?;
        let stream = TcpStream::connect_timeout(&to, Duration::from_secs(3)).map_err(|e| e.to_string())?;
        let wait = Some(Duration::from_secs(2));
        stream
            .set_read_timeout(wait)
            .and_then(|()| stream.set_write_timeout(wait))
            .and_then(|()| stream.set_nodelay(true))
            .map_err(|e| e.to_string())?;
        Ok(stream)
    }

    impl Link {
        /// Connects to `address` (`host` or `host:port`, port 502 by default) and keeps `bits`
        /// and `words` outputs read. Lost, it tries again every second, its outputs all off.
        pub fn open(address: String, map: Map, bits: usize, words: usize) -> Link {
            let shared = Arc::new(Mutex::new(Shared::default()));
            let stop = Arc::new(AtomicBool::new(false));
            let (sh, st) = (shared.clone(), stop.clone());
            let run = move || {
                while !st.load(Ordering::Relaxed) {
                    let e = match connect(&address) {
                        Ok(stream) => rounds(Client::new(stream, map.unit), map, bits, words, &sh, &st).err(),
                        Err(e) => Some(e),
                    };
                    let Some(e) = e else { return };
                    {
                        let mut s = sh.lock().unwrap_or_else(PoisonError::into_inner);
                        s.state = State::Failed(e);
                        s.outputs = Signals { bits: vec![false; bits], words: vec![0; words] };
                    }
                    for _ in 0..10 {
                        if st.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            };
            if let Err(e) = std::thread::Builder::new().name("plc".into()).spawn(run) {
                shared.lock().unwrap_or_else(PoisonError::into_inner).state = State::Failed(e.to_string());
            }
            Link { shared, stop }
        }

        /// Gives the simulation's signals to be sent; the PLC's, how the link is, and how many
        /// rounds it has made.
        pub fn exchange(&self, inputs: Signals) -> (Signals, State, u64) {
            let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
            s.inputs = inputs;
            (s.outputs.clone(), s.state.clone(), s.rounds)
        }
    }

    impl Drop for Link {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn rounds(mut c: Client<TcpStream>, map: Map, bits: usize, words: usize, shared: &Mutex<Shared>, stop: &AtomicBool) -> Answer<()> {
        while !stop.load(Ordering::Relaxed) {
            let inputs = shared.lock().unwrap_or_else(PoisonError::into_inner).inputs.clone();
            c.write_coils(map.in_bits, &inputs.bits)?;
            c.write_registers(map.in_words, &inputs.words)?;
            let outputs = Signals { bits: c.read_coils(map.out_bits, bits)?, words: c.read_registers(map.out_words, words)? };
            {
                let mut s = shared.lock().unwrap_or_else(PoisonError::into_inner);
                s.outputs = outputs;
                s.state = State::Connected;
                s.rounds += 1;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Ok(())
    }
}

/// A small PLC for tests and for trying a program without one: 1000 coils and registers behind
/// Modbus TCP, and a program that runs on them.
#[cfg(test)]
pub(crate) mod soft {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    pub struct Memory {
        pub coils: Vec<bool>,
        pub words: Vec<u16>,
    }

    /// Listens on a free local port and runs `scan` on its memory before every answer.
    pub fn plc(mut scan: impl FnMut(&mut Memory) + Send + 'static) -> (String, Arc<Mutex<Memory>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = l.local_addr().unwrap().to_string();
        let mem = Arc::new(Mutex::new(Memory { coils: vec![false; 1000], words: vec![0; 1000] }));
        let m = mem.clone();
        std::thread::spawn(move || {
            for stream in l.incoming() {
                let mut s = stream.unwrap();
                let mut head = [0u8; 7];
                while s.read_exact(&mut head).is_ok() {
                    let mut pdu = vec![0u8; usize::from(u16::from_be_bytes([head[4], head[5]])) - 1];
                    s.read_exact(&mut pdu).unwrap();
                    let mut m = m.lock().unwrap();
                    scan(&mut m);
                    let at = usize::from(u16::from_be_bytes([pdu[1], pdu[2]]));
                    let n = usize::from(u16::from_be_bytes([pdu[3], pdu[4]]));
                    let body = match pdu[0] {
                        _ if at + n > 1000 => vec![pdu[0] | 0x80, 2],
                        1 => {
                            let mut b = vec![0u8; n.div_ceil(8)];
                            for i in 0..n {
                                b[i / 8] |= u8::from(m.coils[at + i]) << (i % 8);
                            }
                            [vec![1, b.len() as u8], b].concat()
                        }
                        3 => [vec![3, 2 * n as u8], m.words[at..at + n].iter().flat_map(|w| w.to_be_bytes()).collect()].concat(),
                        15 => {
                            for i in 0..n {
                                m.coils[at + i] = pdu[6 + i / 8] >> (i % 8) & 1 == 1;
                            }
                            pdu[..5].to_vec()
                        }
                        16 => {
                            for i in 0..n {
                                m.words[at + i] = u16::from_be_bytes([pdu[6 + 2 * i], pdu[7 + 2 * i]]);
                            }
                            pdu[..5].to_vec()
                        }
                        f => vec![f | 0x80, 1],
                    };
                    let mut out = head.to_vec();
                    out[4..6].copy_from_slice(&(body.len() as u16 + 1).to_be_bytes());
                    out.extend(body);
                    if s.write_all(&out).is_err() {
                        break;
                    }
                }
            }
        });
        (address, mem)
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn bits_and_registers_go_both_ways() {
        let (address, mem) = soft::plc(|_| {});
        let mut c = Client::new(TcpStream::connect(&address).unwrap(), 1);
        let bits: Vec<bool> = (0..19).map(|i| i % 3 == 0).collect();
        c.write_coils(5, &bits).unwrap();
        assert_eq!(c.read_coils(5, 19).unwrap(), bits);
        assert!(!mem.lock().unwrap().coils[4] && mem.lock().unwrap().coils[5]);
        c.write_registers(7, &[1, 65535, 300]).unwrap();
        assert_eq!(c.read_registers(6, 5).unwrap(), [0, 1, 65535, 300, 0]);
        let e = c.read_coils(995, 10).unwrap_err();
        assert!(e.contains("no such address"), "{e}");
    }

    /// Whatever comes back, an error at most.
    #[test]
    fn hostile_answers_are_refused() {
        struct Fake(std::io::Cursor<Vec<u8>>);
        impl Read for Fake {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                self.0.read(b)
            }
        }
        impl Write for Fake {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        for answer in [
            vec![],
            vec![0, 1, 0, 0, 0, 0, 1],
            vec![0, 1, 0, 0, 255, 255, 1, 1],
            vec![0, 1, 9, 9, 0, 3, 1, 1, 0],
            vec![0, 1, 0, 0, 0, 3, 1, 1, 200],
            vec![0, 1, 0, 0, 0, 3, 1, 0x81, 77],
            b"HTTP/1.1 400 Bad Request".to_vec(),
        ] {
            assert!(Client::new(Fake(std::io::Cursor::new(answer.clone())), 1).read_coils(0, 9).is_err(), "{answer:?}");
            assert!(Client::new(Fake(std::io::Cursor::new(answer)), 1).read_registers(0, 9).is_err());
        }
    }

    /// The conveyor line run by a PLC's own logic over the network: a step sequence on the
    /// sensors and end switches the simulation sends it.
    #[test]
    fn a_plc_runs_the_line() {
        use crate::Session;
        use crate::cmd::motion::sim::live::Live;
        let mut s = Session::default();
        s.execute("sim.example", &serde_json::json!({})).unwrap();
        let mut live = Live::new(&s).unwrap();
        let out = |n: &str| live.outputs.iter().filter(|o| !o.is_word()).position(|o| o.name == n).unwrap();
        let inp = |n: &str| 100 + live.inputs.iter().filter(|o| !o.is_word()).position(|o| o.name == n).unwrap();
        let (belt, away, lift, travel, grip) = (out("Infeed"), out("Outfeed"), out("Gantry Lift"), out("Gantry Travel"), out("Gantry Grip"));
        let (s1, held) = (inp("S1"), inp("Gantry Grip holds"));
        let (down, up) = (inp("Gantry Lift out"), inp("Gantry Lift back"));
        let (over, back) = (inp("Gantry Travel out"), inp("Gantry Travel back"));
        let mut step = 0;
        let (address, mem) = soft::plc(move |m| {
            let i = |a: usize| m.coils[a];
            let next = match step {
                0 => i(s1),
                1 | 5 => i(down),
                2 => i(held),
                3 | 7 => i(up),
                4 => i(over),
                6 => !i(held),
                _ => i(back),
            };
            if next {
                step = (step + 1) % 9;
                m.words[500] += u16::from(step == 0);
            }
            m.coils[belt] = step == 0;
            m.coils[away] = step >= 7 || step == 0;
            m.coils[lift] = [1, 2, 5, 6].contains(&step);
            m.coils[grip] = (2..6).contains(&step);
            m.coils[travel] = (4..8).contains(&step);
        });
        let n = live.outputs.iter().filter(|o| !o.is_word()).count();
        let link = Link::open(address, Map::default(), n, 0);
        let start = Instant::now();
        while mem.lock().unwrap().words[500] < 2 {
            assert!(start.elapsed() < Duration::from_secs(60), "the line stood still: {:?} {:?}", live.outputs, live.inputs);
            let (o, state, _) = link.exchange(live.signals());
            if state == State::Connected {
                live.command(&o);
                live.tick(0.03).unwrap();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_link_to_nothing_says_so() {
        let link = Link::open("127.0.0.1:1".into(), Map::default(), 3, 1);
        let start = Instant::now();
        loop {
            let (o, state, _) = link.exchange(Signals::default());
            if let State::Failed(e) = state {
                assert!(!e.is_empty() && o.bits == [false; 3] && o.words == [0]);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
