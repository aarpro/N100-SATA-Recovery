extern crate std;
use super::*;
use std::vec;
fn fixture() -> (Sector, Sector) {
    let mut a = [0xa5; SIZE];
    a[0x128] = 3;
    a[0x1fa] = 12;
    a[0x1fc] = 31;
    let mut b = a;
    b[0x128] = 0;
    b[0x1fa] = 7;
    b[0x1fc] = 19;
    (a, b)
}
#[test]
fn known_sha() {
    assert_eq!(
        &hash(b"abc"),
        b"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    )
}
#[test]
fn sizes() {
    for n in [0, 1, SIZE - 1, SIZE + 1, FULL - 1, FULL + 1] {
        assert_eq!(plan(&vec![0; n]), Err(Error::Size))
    }
}
#[test]
fn synthetic_not_allowed() {
    let (a, b) = fixture();
    for d in [a, b] {
        assert_eq!(plan(&d), Err(Error::Unknown))
    }
}
#[test]
fn transitions() {
    let (mut a, b) = fixture();
    let p = Profile {
        a: &hash(&a),
        b: &hash(&b),
    };
    assert_eq!(p.plan(&a), Ok(Some(b)));
    assert_eq!(p.plan(&b), Ok(None));
    a[0] ^= 1;
    assert_eq!(p.plan(&a), Err(Error::Unknown));
}
#[test]
fn wrong_target() {
    let (a, _) = fixture();
    assert_eq!(
        Profile {
            a: &hash(&a),
            b: &[0; 64]
        }
        .plan(&a),
        Err(Error::Verification)
    )
}
#[test]
fn wrong_source_byte() {
    let (mut a, b) = fixture();
    a[0x128] |= 128;
    assert_eq!(
        Profile {
            a: &hash(&a),
            b: &hash(&b)
        }
        .plan(&a),
        Err(Error::Unknown)
    )
}
#[test]
fn restore() {
    let (a, b) = fixture();
    let p = Profile {
        a: &hash(&a),
        b: &hash(&b),
    };
    let mut backup = vec![23; FULL];
    backup[..SIZE].copy_from_slice(&a);
    let mut current = backup.clone();
    current[..SIZE].copy_from_slice(&b);
    assert_eq!(p.rollback(&current, &backup), Ok(a));
    verify(&current, &a, &backup).unwrap();
    backup[FULL - 1] ^= 1;
    assert_eq!(p.rollback(&current, &backup), Err(Error::Backup))
}

// Private test harness only. No driver, process execution or reset interface.
#[derive(PartialEq, Debug, Clone, Copy)]
enum Fault {
    None,
    Read,
    Disagree,
    Boundary,
    Denied,
    Corrupt,
    Spill,
}
fn simulate(fault: Fault, calls: &mut usize) -> Result<(), Error> {
    let (a, b) = fixture();
    let profile = Profile {
        a: &hash(&a),
        b: &hash(&b),
    };
    let mut image = vec![0x73; FULL];
    image[..SIZE].copy_from_slice(&a);
    let first = image.clone();
    if fault == Fault::Read {
        return Err(Error::Backup);
    }
    if fault == Fault::Disagree {
        image[SIZE] ^= 1
    }
    if first != image {
        return Err(Error::Backup);
    }
    let change = profile.plan(&first)?.ok_or(Error::Unknown)?;
    let range = if fault == Fault::Boundary {
        0..FULL
    } else {
        0..SIZE
    };
    if range != (0..SIZE) {
        return Err(Error::Size);
    }
    *calls += 1;
    if fault == Fault::Denied {
        return Err(Error::Verification);
    }
    image[range].copy_from_slice(&change);
    if fault == Fault::Corrupt {
        image[0] ^= 1
    }
    if fault == Fault::Spill {
        image[SIZE] ^= 1
    }
    verify(&first, &change, &image)
}
#[test]
fn before_write() {
    for f in [Fault::Read, Fault::Disagree, Fault::Boundary] {
        let mut calls = 0;
        assert!(simulate(f, &mut calls).is_err());
        assert_eq!(calls, 0)
    }
}
#[test]
fn no_retry() {
    for f in [Fault::Denied, Fault::Corrupt, Fault::Spill, Fault::None] {
        let mut calls = 0;
        assert_eq!(simulate(f, &mut calls).is_ok(), f == Fault::None);
        assert_eq!(calls, 1)
    }
}
