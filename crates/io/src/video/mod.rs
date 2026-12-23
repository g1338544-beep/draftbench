//! MP4 films (H.264 baseline), written here in plain Rust so the desktop app and the browser
//! make the same file with nothing else installed. Made from the public specifications (ITU-T
//! H.264, ISO/IEC 14496-12 and -15); for drawn pictures: still backgrounds cost nothing.

mod cavlc;
mod h264;
mod mp4;

use h264::Encoder;

/// Largest side of a film, and most frames of one.
pub const MAX_SIDE: usize = 4096;
pub const MAX_FRAMES: usize = 36_000;

/// A film being made, frame by frame.
pub struct Film {
    encoder: Encoder,
    fps: u32,
    frames: Vec<mp4::Frame>,
    data: Vec<u8>,
}

impl Film {
    /// `quality` 0 (small file) to 10 (sharpest); none when the size or rate makes no film.
    pub fn new(width: usize, height: usize, fps: u32, quality: u8) -> Option<Film> {
        let sound = (16..=MAX_SIDE).contains(&width) && (16..=MAX_SIDE).contains(&height) && (1..=60).contains(&fps);
        // H.264 pictures have even sides.
        sound.then(|| Film { encoder: Encoder::new(width & !1, height & !1, 34 - i32::from(quality.min(10)) * 3 / 2), fps, frames: Vec::new(), data: Vec::new() })
    }

    /// Adds a picture: `rgba` rows of the film's own width (as given to `new`), top first.
    /// False when it is too short or the film is full.
    pub fn add(&mut self, rgba: &[u8], width: usize) -> bool {
        if self.frames.len() >= MAX_FRAMES || rgba.len() < width * self.encoder.height * 4 || width < self.encoder.width {
            return false;
        }
        let key = self.frames.len() % (self.fps as usize * 8) == 0;
        let nal = self.encoder.frame(rgba, width, key);
        self.frames.push(mp4::Frame { size: nal.len() + 4, key });
        self.data.extend((nal.len() as u32).to_be_bytes());
        self.data.extend(nal);
        true
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Bytes made so far.
    pub fn bytes(&self) -> usize {
        self.data.len()
    }

    /// The whole .mp4 file.
    pub fn finish(self) -> Vec<u8> {
        mp4::file(&self.encoder, self.fps, &self.frames, &self.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with a moving square, a still pattern and noise.
    fn picture(w: usize, h: usize, k: usize) -> Vec<u8> {
        let mut out = vec![255u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let p = &mut out[(y * w + x) * 4..][..3];
                let c = if x / 7 % 2 == y / 5 % 2 { [230, 235, 240] } else { [30, 60, 120] };
                p.copy_from_slice(&c);
                if y > h / 2 {
                    p.copy_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, 90]);
                }
                let (sx, sy) = (10 + k * 5, 12 + k * 3);
                if (sx..sx + 40).contains(&x) && (sy..sy + 30).contains(&y) {
                    p.copy_from_slice(&[240, (x * 9 % 256) as u8, (y * 13 % 256) as u8]);
                }
            }
        }
        out
    }

    /// What a player shows is what was drawn: decoded with ffmpeg where there is one.
    #[test]
    fn a_film_plays_back_as_drawn() {
        let (w, h, n) = (198, 118, 12);
        let mut film = Film::new(w, h, 10, 8).unwrap();
        for k in 0..n {
            assert!(film.add(&picture(w, h, k), w));
        }
        let recon = film.encoder.shown_rgb();
        let bytes = film.finish();
        assert_eq!(&bytes[4..8], b"ftyp");
        let dir = std::env::temp_dir().join(format!("solidcraft-film-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.mp4");
        std::fs::write(&path, &bytes).unwrap();
        let out = std::process::Command::new("ffmpeg").args(["-v", "error", "-xerror", "-i"]).arg(&path).args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-"]).output();
        let Ok(out) = out else { return };
        assert!(out.status.success() && out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
        let each = w * h * 3 / 2;
        assert_eq!(out.stdout.len(), each * n);
        // The decoder and the encoder agree to the last bit.
        assert!(out.stdout[each * (n - 1)..][..w * h] == recon[..w * h], "luma differs");
        // And both are close to the picture: over 34 dB.
        let last = picture(w, h, n - 1);
        let luma = |p: &[u8]| 16.0 + (0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2])) * 219.0 / 255.0;
        let mse = last.chunks_exact(4).zip(&recon).map(|(p, y)| (luma(p) - f64::from(*y)).powi(2)).sum::<f64>() / (w * h) as f64;
        assert!(10.0 * (255.0f64.powi(2) / mse).log10() > 34.0, "mse {mse}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Frames that don't change cost next to nothing.
    #[test]
    fn a_still_film_is_small() {
        let (w, h) = (320, 240);
        let mut film = Film::new(w, h, 30, 8).unwrap();
        film.add(&picture(w, h, 0), w);
        let first = film.bytes();
        for _ in 0..60 {
            film.add(&picture(w, h, 0), w);
        }
        assert!(film.bytes() < first * 2, "{first} {}", film.bytes());
        assert!(Film::new(8, 8, 30, 5).is_none() && Film::new(100, 100, 0, 5).is_none());
        assert!(!film.add(&[0; 10], w));
    }
}
