use std::io::Read;
use std::{fs, path::Path};

use sha1::{Digest, Sha1};

use crate::error::Result;

pub fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn get_sha1_from_file<I: AsRef<Path>>(path: I) -> Result<String> {
    let mut hasher = Sha1::new();
    let mut file = fs::File::open(&path)?;
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(bytes_to_hex(&hasher.finalize()))
}

pub fn rinth_hash(path: &Path) -> Result<String> {
    get_sha1_from_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestResult;

    #[test]
    fn bytes_to_hex_formats_lowercase_with_leading_zeros() {
        assert_eq!(bytes_to_hex(&[0x00, 0x0a, 0x1f, 0xff]), "000a1fff");
        assert_eq!(bytes_to_hex(&[]), "");
    }

    #[test]
    fn rinth_hash_computes_known_sha1_vectors() -> TestResult<()> {
        let dir = tempfile::tempdir()?;

        let empty = dir.path().join("empty.bin");
        std::fs::write(&empty, b"")?;
        assert_eq!(
            rinth_hash(&empty)?,
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );

        let hello = dir.path().join("hello.txt");
        std::fs::write(&hello, b"hello world")?;
        assert_eq!(
            rinth_hash(&hello)?,
            "2aae6c35c94fcfb415dbe95f408b9ce91ee846ed"
        );
        Ok(())
    }

    #[test]
    fn rinth_hash_errors_on_missing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir
            .path()
            .join("does-not-exist.jar");
        assert!(rinth_hash(&missing).is_err());
    }
}
