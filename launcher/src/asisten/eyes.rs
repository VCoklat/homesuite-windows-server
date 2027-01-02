//! Makes the eyes of a model smaller on this PC: what its GGUF file holds in 16 bits is written again in 8 (Q8_0, as
//! llama.cpp does it), from the file that is here already. Nothing is fetched for that, and they stay that model's own:
//! those of a model trained from it see differently (Nemotron Bolt's: `mm.input_projection.weight`).
use std::{
    fs,
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};

const F16: u32 = 1;
const Q8: u32 = 8;

type R<T> = Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// the head of a GGUF file, kept as it is read
struct Head<I: Read> {
    from: I,
    seen: Vec<u8>,
}

impl<I: Read> Head<I> {
    fn take(&mut self, n: u64) -> R<&[u8]> {
        let at = self.seen.len();
        if n > 1 << 28 {
            return Err("berkasnya tidak terbaca".into());
        }
        self.seen.resize(at + n as usize, 0);
        self.from.read_exact(&mut self.seen[at..]).map_err(text)?;
        Ok(&self.seen[at..])
    }
    fn u32(&mut self) -> R<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> R<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn words(&mut self) -> R<String> {
        let n = self.u64()?;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    /// passes over a value of this kind
    fn value(&mut self, kind: u32) -> R<()> {
        let n = match kind {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4..=6 => 4,
            10..=12 => 8,
            8 => self.u64()?,
            9 => {
                let (of, n) = (self.u32()?, self.u64()?);
                for _ in 0..n {
                    self.value(of)?;
                }
                0
            }
            _ => return Err("berkasnya memakai bentuk yang belum dikenal".into()),
        };
        self.take(n).map(|_| ())
    }
}

fn to_f32(h: u16) -> f32 {
    let (s, e, m) = (
        u32::from(h >> 15) << 31,
        u32::from(h >> 10 & 31),
        u32::from(h & 1023),
    );
    match e {
        0 => f32::from_bits(s | 0x3f80_0000) * m as f32 / 16_777_216.0,
        31 => f32::from_bits(s | 0x7f80_0000 | m << 13),
        _ => f32::from_bits(s | (e + 112) << 23 | m << 13),
    }
}

/// (to the nearest, and to the even one in the middle)
fn to_f16(f: f32) -> u16 {
    let b = f.to_bits();
    let s = (b >> 16 & 0x8000) as u16;
    let a = f.abs();
    if a < 6.103_515_6e-5 {
        return s | (a * 16_777_216.0).round_ties_even() as u16;
    }
    let (b, half) = (b & 0x7fff_ffff, b & 0x1fff);
    let up = half > 0x1000 || half == 0x1000 && b >> 13 & 1 == 1;
    let h = (b >> 13) - (112 << 10) + u32::from(up);
    s | h.min(0x7c00) as u16
}

/// 32 numbers in 34 bytes: what the largest of them is measured with, then each as a part of it
fn block(from: &[u8], to: &mut Vec<u8>) {
    let mut x = [0f32; 32];
    for (x, b) in x.iter_mut().zip(from.chunks_exact(2)) {
        *x = to_f32(u16::from_le_bytes([b[0], b[1]]));
    }
    let d = x.iter().fold(0f32, |m, v| m.max(v.abs())) / 127.0;
    let by = if d > 0.0 { 1.0 / d } else { 0.0 };
    to.extend(to_f16(d).to_le_bytes());
    to.extend(x.iter().map(|v| (v * by).round() as i8 as u8));
}

/// Writes `file` again with 8 bits. Only the tables that are multiplied with; the rest stays as exact as it was.
pub fn smaller(file: &Path) -> R<()> {
    let f = fs::File::open(file).map_err(text)?;
    let whole = f.metadata().map_err(text)?.len();
    let mut h = Head {
        from: BufReader::with_capacity(1 << 20, f),
        seen: vec![],
    };
    if h.take(4)? != b"GGUF" || h.u32()? < 2 {
        return Err("bukan berkas GGUF".into());
    }
    let (tables, values) = (h.u64()?, h.u64()?);
    let mut align = 32u64;
    for _ in 0..values {
        let name = h.words()?;
        let kind = h.u32()?;
        if name == "general.alignment" && kind == 4 {
            align = u64::from(h.u32()?).max(8);
        } else {
            h.value(kind)?;
        }
    }
    let mut head = h.seen.clone();
    // where each begins now, its bytes, and whether it gets smaller
    let mut parts: Vec<(u64, u64, bool)> = vec![];
    let mut at = 0u64;
    for _ in 0..tables {
        let begin = h.seen.len();
        let name = h.words()?;
        let n = h.u32()?;
        let sides: Vec<u64> = (0..n).map(|_| h.u64()).collect::<R<_>>()?;
        let same = h.seen.len();
        let (kind, from) = (h.u32()?, h.u64()?);
        let count: u64 = sides.iter().product();
        let bytes = match kind {
            0 => count * 4,
            F16 => count * 2,
            _ => return Err("berkasnya sudah diperkecil".into()),
        };
        let small = kind == F16
            && n == 2
            && sides[0] % 32 == 0
            && name.ends_with(".weight")
            && !name.contains("embd");
        head.extend(&h.seen[begin..same]);
        head.extend((if small { Q8 } else { kind }).to_le_bytes());
        head.extend(at.to_le_bytes());
        at += if small { count / 32 * 34 } else { bytes }.next_multiple_of(align);
        parts.push((from, bytes, small));
    }
    let data = (h.seen.len() as u64).next_multiple_of(align);
    let part = file.with_extension("kecil");
    let done = (|| {
        let mut to = BufWriter::with_capacity(1 << 20, fs::File::create(&part).map_err(text)?);
        head.resize((head.len() as u64).next_multiple_of(align) as usize, 0);
        to.write_all(&head).map_err(text)?;
        let mut b = vec![0u8; 1 << 20];
        let mut out = Vec::with_capacity(1 << 20);
        for (from, bytes, small) in parts {
            if data + from + bytes > whole {
                return Err("berkasnya tidak utuh".into());
            }
            h.from.seek(SeekFrom::Start(data + from)).map_err(text)?;
            let (mut left, mut wrote) = (bytes, 0u64);
            while left > 0 {
                let n = left.min(b.len() as u64) as usize;
                h.from.read_exact(&mut b[..n]).map_err(text)?;
                out.clear();
                if small {
                    b[..n].chunks_exact(64).for_each(|c| block(c, &mut out));
                } else {
                    out.extend(&b[..n]);
                }
                to.write_all(&out).map_err(text)?;
                wrote += out.len() as u64;
                left -= n as u64;
            }
            let gap = wrote.next_multiple_of(align) - wrote;
            to.write_all(&vec![0; gap as usize]).map_err(text)?;
        }
        to.into_inner().map_err(text)?.sync_all().map_err(text)
    })();
    drop(h);
    if let Err(e) = done.and_then(|_| fs::rename(&part, file).map_err(text)) {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves() {
        // every number of 16 bits comes back as it was
        for h in 0..=u16::MAX {
            if h >> 10 & 31 != 31 {
                assert_eq!(to_f16(to_f32(h)), h, "{h:#x}");
            }
        }
        assert_eq!(to_f16(1.0), 0x3c00);
        assert_eq!(to_f16(65504.0), 0x7bff);
    }

    /// a real one, for the trial: MATA=<file>
    #[test]
    #[ignore]
    fn a_real_one() {
        smaller(Path::new(&std::env::var_os("MATA").unwrap())).unwrap();
    }

    #[test]
    fn a_file_gets_smaller() {
        let d = std::env::temp_dir().join(format!("hs-mata-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let f = d.join("mata.gguf");
        let s = |b: &mut Vec<u8>, t: &str| {
            b.extend((t.len() as u64).to_le_bytes());
            b.extend(t.as_bytes());
        };
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(3u64.to_le_bytes());
        b.extend(1u64.to_le_bytes());
        s(&mut b, "a.list");
        b.extend([9u32, 8].map(u32::to_le_bytes).concat());
        b.extend(1u64.to_le_bytes());
        s(&mut b, "x");
        for (name, sides, kind, at) in [
            ("v.a.weight", vec![64u64, 2], 1u32, 0u64),
            ("v.b.weight", vec![3], 0, 256),
            ("v.patch_embd.weight", vec![32, 1], 1, 288),
        ] {
            s(&mut b, name);
            b.extend((sides.len() as u32).to_le_bytes());
            sides.iter().for_each(|n| b.extend(n.to_le_bytes()));
            b.extend(kind.to_le_bytes());
            b.extend(at.to_le_bytes());
        }
        b.resize(b.len().next_multiple_of(32), 0);
        let data = b.len();
        for i in 0..128 {
            b.extend(to_f16((i as f32 - 60.0) / 7.0).to_le_bytes());
        }
        for x in [1.5f32, -2.0, 3.0] {
            b.extend(x.to_le_bytes());
        }
        b.resize(data + 288, 0);
        b.extend([7u8; 64]);
        fs::write(&f, &b).unwrap();
        smaller(&f).unwrap();
        let n = fs::read(&f).unwrap();
        assert_eq!(n.len(), data + 160 + 32 + 64);
        for i in 0..128usize {
            let at = data + i / 32 * 34;
            let d = to_f32(u16::from_le_bytes([n[at], n[at + 1]]));
            let x = f32::from(n[at + 2 + i % 32] as i8) * d;
            assert!((x - (i as f32 - 60.0) / 7.0).abs() < 0.05, "{i}: {x}");
        }
        assert_eq!(n[data + 160..data + 172], b[data + 256..data + 268]);
        assert_eq!(n[data + 192..], b[data + 288..]);
        assert!(!d.join("mata.kecil").exists());
        // once is enough, and what is not whole stays as it is
        assert!(smaller(&f).is_err() && fs::read(&f).unwrap() == n);
        fs::write(&f, &b[..data + 100]).unwrap();
        assert!(smaller(&f).is_err() && fs::metadata(&f).unwrap().len() == data as u64 + 100);
        let _ = fs::remove_dir_all(&d);
    }
}
