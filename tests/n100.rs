use n100_sata_recovery::*;
use std::{fs, path::PathBuf};

#[test]
fn partial_files_are_not_factory_images() {
    assert!(!known_factory(&[0; SIZE]));
    assert!(!known_factory(&[]));
}

// Opt-in offline regression. Use only the public reference files in docs/images.md.
#[test]
#[ignore = "requires four local public N100 images numbered 0.bin through 3.bin"]
fn n100_public_images() {
    let base = PathBuf::from(std::env::var_os("N100_FIXTURES").expect("N100_FIXTURES"));
    let mut seen = std::collections::HashSet::new();
    let mut reference: Option<Vec<u8>> = None;
    for i in 0..4 {
        let a = fs::read(base.join(format!("{i}.bin"))).unwrap();
        assert!(known_factory(&a));
        assert!(seen.insert(hash(&a)));
        assert_eq!(inspect(&a), Ok(State::Original));
        let mut b = a.clone();
        b[0x128] = 0;
        b[0x1fa] = 7;
        b[0x1fc] = 19;
        let sector = plan(&a).unwrap().unwrap();
        assert_eq!(sector[..], b[..SIZE]);
        verify(&a, &sector, &b).unwrap();
        assert_eq!(plan(&b), Ok(None));
        assert_eq!(rollback(&b, &a), Err(Error::Backup));
        if let Some(ref other) = reference {
            verify(&a, &sector, other).unwrap_err();
        } else {
            reference = Some(b);
        }
    }
}
#[test]
#[ignore = "requires local public N100 factory image 0.bin"]
fn reject_every_single_bit_change() {
    let base = PathBuf::from(std::env::var_os("N100_FIXTURES").expect("N100_FIXTURES"));
    let data = fs::read(base.join("0.bin")).unwrap();
    assert!(known_factory(&data));
    let a: Sector = data[..SIZE].try_into().unwrap();
    for mut sector in [a, plan(&a).unwrap().unwrap()] {
        for bit in 0..SIZE * 8 {
            let mask = 1 << (bit % 8);
            sector[bit / 8] ^= mask;
            assert_eq!(plan(&sector), Err(Error::Unknown), "bit {bit}");
            sector[bit / 8] ^= mask;
        }
    }
}
