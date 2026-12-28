use super::*;
use std::vec;
const CTX: Context = Context {
    origin: Origin::Files,
    device: [7; 32],
};
struct Source<'a> {
    data: &'a [u8],
    checks: u8,
    reads: u8,
    fail: u8,
    swap: u8,
}
impl Reader for Source<'_> {
    fn check(&mut self, _: &Path) -> Result<Context> {
        self.checks += 1;
        if self.checks == self.swap {
            return Ok(Context {
                device: [8; 32],
                ..CTX
            });
        }
        Ok(CTX)
    }
    fn read_full(&mut self, pass: u8) -> Result<Vec<u8>> {
        self.reads += 1;
        assert_eq!(pass, self.reads);
        assert!(pass <= 2);
        if self.fail == pass {
            return Err(Error::Read(pass));
        }
        let mut d = self.data.to_vec();
        match (pass, self.fail) {
            (2, 3) => d[FULL - 1] ^= 1,
            (2, 4) => d[0] ^= 1,
            (2, 5) => d.truncate(FULL - 1),
            (2, 6) => d.push(0),
            _ => (),
        }
        Ok(d)
    }
}
struct Memory {
    failure: Option<Error>,
    bytes: Vec<u8>,
}
impl Store for Memory {
    fn persist(&mut self, bytes: &[u8]) -> Result<()> {
        assert!(self.bytes.is_empty());
        match self.failure {
            Some(Error::Write) => return Err(Error::Write),
            Some(Error::Sync) => return Err(Error::Sync),
            Some(Error::Create) => return Err(Error::Create),
            _ => (),
        }
        self.bytes = bytes.to_vec();
        Ok(())
    }
    fn reopen(&self) -> Result<Vec<u8>> {
        let mut v = self.bytes.clone();
        match self.failure {
            Some(Error::Reopen) => return Err(Error::Reopen),
            Some(Error::Corrupt) => v[HEADER + FULL - 1] ^= 1,
            Some(Error::Length) => v.truncate(100),
            _ => (),
        }
        Ok(v)
    }
}
fn source(data: &[u8]) -> Source<'_> {
    Source {
        data,
        checks: 0,
        reads: 0,
        fail: 0,
        swap: 0,
    }
}
#[test]
fn invalid_first_pass() {
    let mut store = Memory {
        failure: None,
        bytes: Vec::new(),
    };
    for len in [0, SIZE, FULL - 1, FULL, FULL + 1] {
        let d = vec![0; len];
        let mut s = source(&d);
        assert_eq!(
            run(&mut s, Path::new("."), &mut store),
            Err(if len == FULL {
                Error::Unknown
            } else {
                Error::Length
            })
        );
        assert_eq!(s.reads, 1);
        assert!(store.bytes.is_empty())
    }
}
#[test]
fn no_output_on_bad_target() {
    let mut s = source(&[]);
    assert_eq!(
        capture(&mut s, Path::new("invalid.bin")),
        Err(Error::Destination)
    );
    assert_eq!(s.reads, 0)
}
#[test]
#[ignore = "requires N100_FIXTURES/0.bin, run in release mode"]
fn capture_fault_matrix() {
    let mut data = fs::read(
        std::path::PathBuf::from(std::env::var_os("N100_FIXTURES").unwrap()).join("0.bin"),
    )
    .unwrap();
    assert_eq!(validate(&data), Err(Error::Factory));
    let b = crate::plan(&data).unwrap().unwrap();
    let mut other = data.clone();
    other[..SIZE].copy_from_slice(&b);
    assert_eq!(validate(&other), Err(Error::Factory));
    for byte in [0, 255] {
        other[SIZE..].fill(byte);
        assert_eq!(validate(&other), Err(Error::Blank))
    }
    data[FULL - 1] ^= 1;
    let dir = Path::new(".");
    for (fault, error) in [
        (1, Error::Read(1)),
        (2, Error::Read(2)),
        (3, Error::Mismatch),
        (4, Error::Mismatch),
        (5, Error::Length),
        (6, Error::Length),
    ] {
        let mut s = source(&data);
        s.fail = fault;
        let mut m = Memory {
            failure: None,
            bytes: Vec::new(),
        };
        assert_eq!(run(&mut s, dir, &mut m), Err(error));
        assert!(m.bytes.is_empty())
    }
    for step in 2..=4 {
        let mut s = source(&data);
        s.swap = step;
        let mut m = Memory {
            failure: None,
            bytes: Vec::new(),
        };
        assert_eq!(run(&mut s, dir, &mut m), Err(Error::Changed));
        assert_eq!(m.bytes.is_empty(), step < 4);
    }
    for failure in [
        Error::Create,
        Error::Write,
        Error::Sync,
        Error::Reopen,
        Error::Corrupt,
        Error::Length,
    ] {
        let mut m = Memory {
            failure: Some(failure),
            bytes: Vec::new(),
        };
        let err = run(&mut source(&data), dir, &mut m).unwrap_err();
        if m.failure == Some(Error::Length) {
            assert_eq!(err, Error::Corrupt)
        } else {
            assert_eq!(Some(err), m.failure)
        }
    }
    for state in [State::Original, State::Corrected] {
        if state == State::Corrected {
            data[..SIZE].copy_from_slice(&b)
        }
        let mut s = source(&data);
        let mut m = Memory {
            failure: None,
            bytes: Vec::new(),
        };
        let receipt = run(&mut s, dir, &mut m).unwrap();
        assert_eq!(s.reads, 2);
        assert_eq!(receipt.state, state);
        assert_eq!(&m.bytes[HEADER..HEADER + FULL], data.as_slice());
        assert_eq!(
            decode(
                &m.bytes,
                Context {
                    device: [42; 32],
                    ..CTX
                }
            ),
            Err(Error::Foreign)
        );
        assert_eq!(
            decode(
                &m.bytes,
                Context {
                    origin: Origin::LiveFlashrom,
                    ..CTX
                }
            ),
            Err(Error::Foreign)
        );
        for index in [0, 8, 9, HEADER, HEADER + SIZE, HEADER + FULL - 1, TOTAL - 1] {
            m.bytes[index] ^= 1;
            assert_eq!(decode(&m.bytes, CTX), Err(Error::Corrupt));
            m.bytes[index] ^= 1;
        }
    }
}
