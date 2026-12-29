//! Read-only proof of the N100 menu path. Never execute code from the image.
//! Follow the active FFS files. A stray string or a copy in free space cannot
//! qualify a ROM. Unknown layouts, ambiguous modules and truncated data fail.
use super::{hash, inspect, State, FULL};
use lzma_rust2::LzmaReader;
use std::io::Read;

const FV_FILE: &[u8; 16] = b"\x93\xfd\x21\x9e\x72\x9c\x15\x4c\x8c\x4b\xe7\x7f\x1d\xb2\xd7\x92";
const SETUP: &[u8; 16] = b"\xd7\x07\x94\x89\xfe\x99\xd8\x43\x9a\x21\x79\xec\x32\x8c\xac\x21";
const TSE: &[u8; 16] = b"\xdf\x0a\xda\xb1\x77\x4f\x70\x40\xa8\x8e\xbf\xfe\x1c\x60\x52\x9a";
const LZMA: &[u8; 16] = b"\x98\x58\x4e\xee\x14\x39\x59\x42\x9d\x6e\xdc\x7b\xd7\x94\x03\xcf";

fn word(b: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize)
}
fn dword(b: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?) as usize)
}
fn size(b: &[u8], p: usize) -> Option<usize> {
    Some(dword(b, p)? & 0xffffff)
}
fn one(b: &[u8], pat: &[u8]) -> Option<usize> {
    let mut hits = b.windows(pat.len()).enumerate().filter(|(_, w)| *w == pat);
    let (i, _) = hits.next()?;
    hits.next().is_none().then_some(i)
}

fn ffs<'a>(fv: &'a [u8], guid: &[u8; 16], ty: u8) -> Option<&'a [u8]> {
    let header = word(fv, 48)?;
    if header < 56
        || header % 2 != 0
        || fv.get(40..44)? != b"_FVH"
        || dword(fv, 32)? != fv.len()
        || dword(fv, 36)? != 0
        || fv.get(..header)?.chunks_exact(2).fold(0u16, |a, x| {
            a.wrapping_add(u16::from_le_bytes([x[0], x[1]]))
        }) != 0
    {
        return None;
    }
    let mut p = header.next_multiple_of(8);
    let mut found = None;
    while let Some(h) = fv.get(p..p + 24) {
        if h == [255; 24] {
            break;
        }
        let n = size(h, 20)?;
        if n < 24 || n == 0xffffff || p + n > fv.len() {
            return None;
        }
        if &h[..16] == guid {
            if found.is_some()
                || h[18] != ty
                || h[23] != 0xf8
                || h[..23].iter().fold(0u8, |a, v| a.wrapping_add(*v)) != h[17]
            {
                return None;
            }
            found = fv.get(p + 24..p + n);
        }
        p += (n + 7) & !7;
    }
    found
}

fn section(b: &[u8], ty: u8) -> Option<&[u8]> {
    let mut p = 0;
    let mut found = None;
    while p < b.len() {
        let mut n = size(b, p)?;
        let k = b[p + 3];
        let header = if n == 0xffffff {
            n = dword(b, p + 4)?;
            8
        } else {
            4
        };
        if n < header || p + n > b.len() {
            return None;
        }
        if k == ty {
            if found.is_some() {
                return None;
            }
            found = b.get(p + header..p + n);
        }
        p += (n + 3) & !3;
    }
    found
}

fn unpack(file: &[u8], limit: usize) -> Option<Vec<u8>> {
    let s = section(file, 2)?;
    if s.get(..16)? != LZMA || word(s, 16)? != 24 || word(s, 18)? != 1 {
        return None;
    }
    let raw = s.get(20..)?;
    let n = dword(raw, 5)?;
    if n == 0 || n > limit || dword(raw, 9)? != 0 || raw[0] != 0x5d || dword(raw, 1)? > 16 << 20 {
        return None;
    }
    let r = LzmaReader::new_mem_limit(raw, 20 * 1024, None).ok()?;
    let mut out = Vec::with_capacity(n);
    r.take(n as u64 + 1).read_to_end(&mut out).ok()?;
    (out.len() == n).then_some(out)
}

fn pe_part<'a>(pe: &'a [u8], name: &[u8; 8]) -> Option<(usize, &'a [u8])> {
    let p = dword(pe, 60)?;
    if pe.get(..2)? != b"MZ" || pe.get(p..p + 6)? != b"PE\0\0\x64\x86" || word(pe, p + 24)? != 0x20b
    {
        return None;
    }
    let t = p + 24 + word(pe, p + 20)?;
    let mut found = None;
    for h in pe.get(t..t + 40 * word(pe, p + 6)?)?.chunks_exact(40) {
        if &h[..8] != name {
            continue;
        }
        let off = dword(h, 20)?;
        let n = dword(h, 8)?;
        if found.is_some()
            || n > dword(h, 16)?
            || (name == b".text\0\0\0" && dword(h, 36)? & 0x20000000 == 0)
        {
            return None;
        }
        found = Some((dword(h, 12)?, pe.get(off..off + n)?));
    }
    found
}

// Match the complete registered callback, normalizing only the relative
// displacements of the Setup read/write calls. 0x71 - 0x17 = 0x5A.
// The code reads index 0x6F via ports 70/71 and gates Setup offset 0xC80.
fn callback(pe: &[u8]) -> Option<()> {
    let (rva, code) = pe_part(pe, b".text\0\0\0")?;
    let (_, data) = pe_part(pe, b".data\0\0\0")?;
    let start = one(
        code,
        b"\xba\x70\0\0\0\xb0\x6f\xee\xba\x71\0\0\0\xec\x8d\x72\xe9\x40\x3a\xc6",
    )?
    .checked_sub(11)?;
    let mut block: [u8; 101] = code.get(start..start + 101)?.try_into().ok()?;
    let ptr = ((rva + start) as u64).to_le_bytes();
    if !data.chunks_exact(8).any(|x| x == ptr) {
        return None;
    }
    for (pos, prolog) in [
        (54, b"\x48\x8b\xc4\x48\x89\x58\x08\x48"),
        (90, b"\x4c\x89\x44\x24\x18\x89\x54\x24"),
    ] {
        let disp = i32::from_le_bytes(block[pos + 1..pos + 5].try_into().ok()?);
        let target = (start + pos + 5).checked_add_signed(disp as isize)?;
        if code.get(target..target + 8)? != prolog {
            return None;
        }
        block[pos + 1..pos + 5].fill(0)
    }
    (hash(&block) == *b"9af8b26d72cc7f5fe8c7254e7612d1a6df32a840d6f47c39a625980cb1612837")
        .then_some(())
}

fn titles(pkg: &[u8]) -> Option<[usize; 2]> {
    if pkg.get(46..52)? != b"en-US\0" || pkg[3] != 4 || dword(pkg, 8)? != 52 {
        return None;
    }
    let mut b = pkg.get(52..size(pkg, 0)?)?;
    let mut id = 1usize;
    let mut ids = [0; 2];
    while !b.is_empty() && b[0] != 0 {
        let ty = b[0];
        b = &b[1..];
        match ty {
            0x14 => {
                let n = 2 * b.chunks_exact(2).position(|v| v == [0, 0])?;
                for (i, key) in ["____ Crb Advanced ____", "____ Crb Chipset ____"]
                    .iter()
                    .enumerate()
                {
                    if n == key.len() * 2
                        && b[..n]
                            .chunks_exact(2)
                            .zip(key.bytes())
                            .all(|(a, c)| a == [c, 0])
                    {
                        if ids[i] != 0 {
                            return None;
                        }
                        ids[i] = id;
                    }
                }
                b = b.get(n + 2..)?;
            }
            0x20 => b = b.get(2..)?,
            0x21 => {
                id += word(b, 0)?;
                b = &b[2..];
                continue;
            }
            0x22 => {
                id += *b.first()? as usize;
                b = &b[1..];
                continue;
            }
            _ => return None,
        }
        id += 1;
    }
    (b.first() == Some(&0) && !ids.contains(&0)).then_some(ids)
}

// Bind the IFR question to the Setup variable and both named references.
// SuppressIf(Not(EqIdVal(question, 0x5A))) must guard each reference.
fn forms(pe: &[u8]) -> Option<()> {
    let (_, res) = pe_part(pe, b".rsrc\0\0\0")?;
    let mut candidates = res.windows(16).enumerate().filter_map(|(p, v)| {
        if v != SETUP {
            return None;
        }
        let blob = res.get(p + 20..p + dword(res, p + 16)?)?;
        (blob.get(3) == Some(&2)).then_some(blob)
    });
    let pkg = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let len = size(pkg, 0)?;
    let ids = titles(pkg.get(len..)?)?;
    let forms = pkg.get(4..len)?;
    let mut question = None;
    let mut store = false;
    let mut refs = [None; 2];
    let mut seen = [false; 2];
    let mut last = [usize::MAX; 4];
    let mut p = 0;
    while p < forms.len() {
        let n = (*forms.get(p + 1)? & 127) as usize;
        if n < 2 {
            return None;
        }
        let op = forms.get(p..p + n)?;
        if op[0] == 0x24 && word(op, 18)? == 1 {
            if store
                || op.get(20..)? != b"\x82\x0cSetup\0"
                || op.get(2..18)?
                    != b"\x43\xd6\x87\xec\xa4\xeb\xb5\x4b\xa1\xe5\x3f\x3e\x36\xb2\x0d\xa9"
            {
                return None;
            }
            store = true;
        }
        if op[0] == 7 && op.get(8..12) == Some(&[1, 0, 0x80, 0x0c]) {
            if question.is_some() || op.get(12..)? != [0, 16, 0, 255, 0] {
                return None;
            }
            question = Some(word(op, 6)?)
        }
        if op[0] == 1 {
            let form = word(op, 2)?;
            if (0x2712..=0x2713).contains(&form) {
                let index = form - 0x2712;
                if seen[index] || n != 6 || op[1] != 0x86 {
                    return None;
                }
                seen[index] = true;
            }
        }
        if op[0] == 15 {
            for i in 0..2 {
                if word(op, 2)? != ids[i] {
                    continue;
                }
                let guard = forms.get(p.checked_sub(12)?..p)?;
                if last != [p - 12, p - 10, p - 4, p - 2]
                    || n != 15
                    || op[1] != 15
                    || word(op, 13)? != 0x2712 + i
                    || forms.get(p + n..p + n + 2)? != [41, 2]
                {
                    return None;
                }
                if refs[i].is_some()
                    || guard[..4] != [10, 130, 18, 134]
                    || guard[6..] != [90, 0, 23, 2, 41, 2]
                {
                    return None;
                }
                refs[i] = Some(word(guard, 4)?)
            }
        }
        last.rotate_left(1);
        last[3] = p;
        p += n;
    }
    (store
        && seen == [true, true]
        && question.is_some()
        && question != Some(0)
        && refs == [question; 2])
        .then_some(())
}

fn modules(image: &[u8]) -> Result<(Vec<u8>, Vec<u8>), &'static str> {
    if image.len() != FULL || !matches!(inspect(image), Ok(State::Original | State::Corrected)) {
        return Err("descriptor");
    }
    let parse = || -> Option<Vec<u8>> {
        let start = 0x671000;
        let outer = image.get(start..start + dword(image, start + 32)?)?;
        unpack(ffs(outer, FV_FILE, 11)?, 32 << 20)
    };
    let raw = parse().ok_or("volume")?;
    let fv = section(&raw, 0x17).ok_or("volume")?;
    let tse = ffs(fv, TSE, 7)
        .and_then(|b| unpack(b, 2 << 20))
        .ok_or("volume")?;
    let exe = section(&tse, 16).ok_or("volume")?;

    let setup = ffs(fv, SETUP, 7)
        .and_then(|b| section(b, 16))
        .ok_or("volume")?;
    Ok((exe.to_vec(), setup.to_vec()))
}

pub(super) fn check(image: &[u8]) -> Result<String, &'static str> {
    let (exe, setup) = modules(image)?;
    callback(&exe).ok_or("callback")?;
    forms(&setup).ok_or("forms")?;
    Ok(super::hex(
        &[hash(&image[..4096]), hash(&exe), hash(&setup)].concat(),
    ))
}

#[test]
fn rejects_partial_or_ambiguous_evidence() {
    assert_eq!(check(&[0; 4096]), Err("descriptor"));
    assert_eq!(check(&vec![0; FULL]), Err("descriptor"));
    assert!(one(b"ABAB", b"AB").is_none());
    assert!(section(&[4, 0, 0, 16, 4, 0, 0, 16], 16).is_none());
    assert!(section(&[255, 255, 255, 16, 0, 0, 0, 1], 16).is_none());
    for n in 0..256 {
        let b = vec![0xff; n];
        assert!(callback(&b).is_none() && forms(&b).is_none() && unpack(&b, 4096).is_none());
    }
}

// Optional local integration tests. No third-party firmware in the repository.
#[test]
#[ignore = "requires NSR_FACTORY_DIR with four original SPI images"]
fn factory_menu() {
    let dir = std::env::var_os("NSR_FACTORY_DIR").unwrap();
    for i in 0..4 {
        let mut b = std::fs::read(std::path::Path::new(&dir).join(format!("{i}.bin"))).unwrap();
        assert!(n100_sata_recovery::known_factory(&b));
        let original = check(&b).unwrap();
        let (mut exe, mut setup) = modules(&b).unwrap();
        let pos = one(&exe, b"\xba\x70\0\0\0\xb0\x6f\xee\xba\x71\0\0\0\xec").unwrap();
        for delta in [6, 16, 44] {
            exe[pos + delta] ^= 1;
            assert!(callback(&exe).is_none());
            exe[pos + delta] ^= 1;
        }
        for id in [0x12, 0x13] {
            let positions: Vec<_> = setup
                .windows(29)
                .enumerate()
                .filter(|(_, w)| {
                    w[..4] == [10, 130, 18, 134]
                        && w[12..14] == [15, 15]
                        && w[25..29] == [id, 0x27, 41, 2]
                })
                .map(|(p, _)| p)
                .collect();
            assert_eq!(positions.len(), 1);
            let pos = positions[0];
            for delta in [4, 6, 8, 25] {
                setup[pos + delta] ^= 1;
                assert!(forms(&setup).is_none());
                setup[pos + delta] ^= 1;
            }
        }
        for (p, _, v, _) in super::EDITS {
            b[p] = v
        }
        assert_ne!(original, check(&b).unwrap());
        println!("Image {i}: A, B and altered menu checks passed");
        b[0x129] ^= 1;
        assert_eq!(check(&b), Err("descriptor"));
    }
}
