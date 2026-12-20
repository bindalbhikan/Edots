//! A GitHub run's encrypted output (Python `integrations/crypto.py` `decrypt` and the tar step of
//! `integrations/github.py` `output`): `openssl enc -aes-256-cbc -pbkdf2 -iter 200000 -salt` (SHA-256) in reverse,
//! then the gzipped tar unpacked the way `tarfile.extractall(filter="data")` does for plain files and folders.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
use anyhow::{Result, bail};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

const ROUNDS: u32 = 200_000;

/// PBKDF2-HMAC-SHA256.
fn pbkdf2(password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) -> Result<()> {
    let mac = <Hmac<Sha256> as KeyInit>::new_from_slice(password).map_err(|e| anyhow::anyhow!("{e}"))?;
    for (i, chunk) in out.chunks_mut(32).enumerate() {
        let mut m = mac.clone();
        m.update(salt);
        m.update(&(i as u32 + 1).to_be_bytes());
        let mut u = m.finalize().into_bytes();
        let mut t = u;
        for _ in 1..rounds {
            let mut m = mac.clone();
            m.update(&u);
            u = m.finalize().into_bytes();
            for (a, b) in t.iter_mut().zip(u.iter()) {
                *a ^= b;
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
    Ok(())
}

/// The plain bytes of an openssl-encrypted file (`Salted__` + 8 bytes of salt + AES-256-CBC, PKCS7).
pub fn decrypt(blob: &[u8], password: &str) -> Result<Vec<u8>> {
    if blob.len() < 16 || &blob[..8] != b"Salted__" {
        bail!("not an openssl-encrypted file");
    }
    let (salt, body) = (&blob[8..16], &blob[16..]);
    let mut key_iv = [0u8; 48];
    pbkdf2(password.as_bytes(), salt, ROUNDS, &mut key_iv)?;
    let mut key = [0u8; 32];
    let mut iv = [0u8; 16];
    key.copy_from_slice(&key_iv[..32]);
    iv.copy_from_slice(&key_iv[32..]);
    let dec = cbc::Decryptor::<aes::Aes256>::new(&key.into(), &iv.into());
    // the cryptography package's words for a wrong key or a cut file
    dec.decrypt_padded_vec::<Pkcs7>(body)
        .map_err(|_| anyhow::anyhow!("Invalid padding bytes."))
}

fn octal(field: &[u8]) -> u64 {
    let text: String = field.iter().take_while(|b| **b != 0).map(|b| *b as char).collect();
    u64::from_str_radix(text.trim(), 8).unwrap_or(0)
}

fn text(field: &[u8]) -> String {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// A member's place under `dest`, or None for a name that would leave it (absolute, `..`).
fn inside(dest: &Path, name: &str) -> Option<PathBuf> {
    let rel = Path::new(name.trim_start_matches("./"));
    let mut out = dest.to_path_buf();
    for c in rel.components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (out != dest).then_some(out)
}

/// Unpacks a gzipped tar into `dest`: files and folders (GNU long names and pax paths read); links, devices and
/// names that leave `dest` are left out, as tarfile's "data" filter refuses them.
pub fn untar_gz(data: &[u8], dest: &Path) -> Result<()> {
    let mut raw = vec![];
    flate2::read::GzDecoder::new(data).read_to_end(&mut raw)?;
    let mut at = 0usize;
    let (mut long, mut pax): (Option<String>, Option<String>) = (None, None);
    while at + 512 <= raw.len() {
        let h = &raw[at..at + 512];
        if h.iter().all(|b| *b == 0) {
            break;
        }
        let size = octal(&h[124..136]) as usize;
        let kind = h[156];
        let start = at + 512;
        let end = start + size;
        if end > raw.len() {
            bail!("the run's output archive is cut short");
        }
        let body = &raw[start..end];
        at = start + size.div_ceil(512) * 512;
        match kind {
            b'L' => {
                long = Some(text(body));
                continue;
            }
            b'x' => {
                // "<len> path=<name>\n" records
                let t = String::from_utf8_lossy(body);
                pax = t.lines().find_map(|l| {
                    l.split_once(' ')
                        .and_then(|(_, kv)| kv.strip_prefix("path="))
                        .map(String::from)
                });
                continue;
            }
            b'g' => continue,
            _ => {}
        }
        let name = match (pax.take(), long.take()) {
            (Some(p), _) => p,
            (None, Some(l)) => l,
            (None, None) => {
                let base = text(&h[0..100]);
                let prefix = if &h[257..262] == b"ustar" {
                    text(&h[345..500])
                } else {
                    String::new()
                };
                if prefix.is_empty() {
                    base
                } else {
                    format!("{prefix}/{base}")
                }
            }
        };
        let Some(path) = inside(dest, &name) else { continue };
        match kind {
            b'0' | 0 | b'7' => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&path, body)?;
            }
            b'5' => std::fs::create_dir_all(&path)?,
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbkdf2_known_answer() {
        // RFC 7914 section 11 test vector for PBKDF2-HMAC-SHA256 (1 round)
        let mut out = [0u8; 64];
        pbkdf2(b"passwd", b"salt", 1, &mut out).expect("pbkdf2");
        assert_eq!(out[..8], [0x55, 0xac, 0x04, 0x6e, 0x56, 0xe3, 0x08, 0x9f]);
    }

    #[test]
    fn names_never_leave_the_folder() {
        let d = Path::new("/tmp/x");
        assert!(inside(d, "../etc/passwd").is_none());
        assert!(inside(d, "/etc/passwd").is_none());
        assert_eq!(inside(d, "./a/b.txt"), Some(PathBuf::from("/tmp/x/a/b.txt")));
    }
}
