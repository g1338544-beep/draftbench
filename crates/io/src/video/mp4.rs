//! The .mp4 file round the pictures: one video track, its index first so players start at once.

use super::h264::Encoder;

pub struct Frame {
    pub size: usize,
    pub key: bool,
}

fn boxed(name: &[u8; 4], body: &[&[u8]]) -> Vec<u8> {
    let len = 8 + body.iter().map(|b| b.len()).sum::<usize>();
    let mut out = Vec::with_capacity(len);
    out.extend((len as u32).to_be_bytes());
    out.extend(name);
    for b in body {
        out.extend(*b);
    }
    out
}

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}

const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

pub fn file(e: &Encoder, fps: u32, frames: &[Frame], data: &[u8]) -> Vec<u8> {
    let ftyp = boxed(b"ftyp", &[b"isom", &words(&[512]), b"isomiso2avc1mp41"]);
    let (tick, n) = (512u32, frames.len() as u32);
    let (scale, long) = (fps * tick, n * tick);
    // The index is as long whatever the offset in it says.
    let index = |at: u32| {
        let (sps, pps) = (&e.sps, &e.pps);
        let part = |k: usize| sps.get(k).copied().unwrap_or(0);
        let mut avcc = vec![1, part(1), part(2), part(3), 0xff, 0xe1];
        avcc.extend((sps.len() as u16).to_be_bytes());
        avcc.extend(sps);
        avcc.push(1);
        avcc.extend((pps.len() as u16).to_be_bytes());
        avcc.extend(pps);
        let mut entry = vec![0, 0, 0, 0, 0, 0, 0, 1];
        entry.extend([0; 16]);
        entry.extend((e.width as u16).to_be_bytes());
        entry.extend((e.height as u16).to_be_bytes());
        entry.extend(words(&[0x0048_0000, 0x0048_0000, 0]));
        entry.extend([0, 1]);
        entry.extend([0; 32]);
        entry.extend([0, 0x18, 0xff, 0xff]);
        let colour = boxed(b"colr", &[b"nclx", &[0, 1, 0, 1, 0, 1, 0]]);
        let avc1 = boxed(b"avc1", &[&entry, &boxed(b"avcC", &[&avcc]), &colour]);
        let sizes: Vec<u32> = frames.iter().map(|f| f.size as u32).collect();
        let keys: Vec<u32> = frames.iter().enumerate().filter(|(_, f)| f.key).map(|(i, _)| i as u32 + 1).collect();
        let stbl = boxed(
            b"stbl",
            &[
                &boxed(b"stsd", &[&words(&[0, 1]), &avc1]),
                &boxed(b"stts", &[&words(&[0, 1, n, tick])]),
                &boxed(b"stss", &[&words(&[0, keys.len() as u32]), &words(&keys)]),
                &boxed(b"stsc", &[&words(&[0, 1, 1, n, 1])]),
                &boxed(b"stsz", &[&words(&[0, 0, n]), &words(&sizes)]),
                &boxed(b"stco", &[&words(&[0, 1, at])]),
            ],
        );
        let dinf = boxed(b"dinf", &[&boxed(b"dref", &[&words(&[0, 1]), &boxed(b"url ", &[&words(&[1])])])]);
        let minf = boxed(b"minf", &[&boxed(b"vmhd", &[&words(&[1, 0, 0])]), &dinf, &stbl]);
        let mdia = boxed(
            b"mdia",
            &[
                &boxed(b"mdhd", &[&words(&[0, 0, 0, scale, long, 0x55c4_0000])]),
                &boxed(b"hdlr", &[&words(&[0, 0]), b"vide", &words(&[0, 0, 0]), b"Video\0"]),
                &minf,
            ],
        );
        let millis = (u64::from(long) * 1000 / u64::from(scale.max(1))) as u32;
        let mut tkhd = words(&[3, 0, 0, 1, 0, millis, 0, 0, 0, 0]);
        tkhd.extend(words(&MATRIX));
        tkhd.extend(words(&[(e.width as u32) << 16, (e.height as u32) << 16]));
        let mut mvhd = words(&[0, 0, 0, 1000, millis, 0x10000, 0x0100_0000, 0, 0]);
        mvhd.extend(words(&MATRIX));
        mvhd.extend(words(&[0, 0, 0, 0, 0, 0, 2]));
        boxed(b"moov", &[&boxed(b"mvhd", &[&mvhd]), &boxed(b"trak", &[&boxed(b"tkhd", &[&tkhd]), &mdia])])
    };
    let at = ftyp.len() + index(0).len() + 8;
    let mut out = ftyp;
    out.extend(index(at as u32));
    out.extend(boxed(b"mdat", &[data]));
    out
}
