//! Shared only by the verifier and the optional offline release tool. Sign
//! the ordered UTF-8 JSON encoding of Payload, never an asset URL from a feed.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const REPOSITORY: &str = "E1LlAS/FastClipper";
pub const FILE: &str = "FastClipper.exe";
pub const NAME: &str = "FastClipper-update-v1.json";
pub const LIMIT: u64 = 8192;
pub const MAX_EXE: u64 = 256 * 1024 * 1024;
pub const MIN_EXE: u64 = 1_000_000;
pub const PLATFORM: &str = "windows-x86_64";
pub const SCHEMA: &str = "FastClipper-update-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    pub schema: String,
    pub repository: String,
    pub version: String,
    pub build: u64,
    pub platform: String,
    pub asset: String,
    pub size: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub release: Payload,
    pub signature: String,
}
pub fn canonical_version(v: &str) -> bool {
    v.len() <= 32
        && (3..=4).contains(&v.split('.').count())
        && v.split('.')
            .all(|s| s.parse::<u32>().is_ok_and(|n| n.to_string() == s))
}
pub fn public(s: &str) -> Option<[u8; 32]> {
    STANDARD.decode(s).ok()?.try_into().ok()
}
pub fn number(s: &str) -> Option<u64> {
    s.parse::<u64>()
        .ok()
        .filter(|n| *n > 0 && n.to_string() == s)
}
impl Payload {
    pub fn bytes(&self) -> Option<Vec<u8>> {
        (self.schema == SCHEMA
            && self.repository == REPOSITORY
            && canonical_version(&self.version)
            && self.build > 0
            && self.platform == PLATFORM
            && self.asset == FILE
            && (MIN_EXE..=MAX_EXE).contains(&self.size)
            && self.sha256.len() == 64
            && self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .then(|| serde_json::to_vec(self).ok())
        .flatten()
    }
}
impl Envelope {
    pub fn authentic(&self, key: &[u8; 32]) -> bool {
        let Some(body) = self.release.bytes() else {
            return false;
        };
        let Ok(sig) = STANDARD.decode(&self.signature) else {
            return false;
        };
        sig.len() == 64
            && UnparsedPublicKey::new(&ED25519, key)
                .verify(&body, &sig)
                .is_ok()
    }
    pub fn read(bytes: &[u8], key: &[u8; 32]) -> Option<Self> {
        if bytes.len() as u64 > LIMIT {
            return None;
        }
        let data = serde_json::from_slice::<Self>(bytes).ok()?;
        data.authentic(key).then_some(data)
    }
}

// Fixed-size fields bind the actual PE image to this key, version and build.
// In particular an older exe cannot accidentally be signed under a new number.
const PREFIX: &[u8] = b"\0FastClipper-build-v1/";
const STAMP_SIZE: usize = PREFIX.len() + 32 + 20 + 44;
pub const fn stamp(version: &str, number: &str, public: &str) -> [u8; STAMP_SIZE] {
    let sections = [
        PREFIX,
        version.as_bytes(),
        number.as_bytes(),
        public.as_bytes(),
    ];
    let caps = [PREFIX.len(), 32, 20, 44];
    let mut result = [0; STAMP_SIZE];
    let mut offset = 0;
    let mut i = 0;
    while i < sections.len() {
        if sections[i].len() > caps[i] {
            return [0; STAMP_SIZE];
        }
        let mut j = 0;
        while j < sections[i].len() {
            result[offset + j] = sections[i][j];
            j += 1;
        }
        offset += caps[i];
        i += 1;
    }
    result
}

/// Bound the read, reject non-x64 PE files and require one unambiguous stamp.
/// Scan with an overlap so a stamp split by a buffer boundary is still found.
pub fn matches_image(path: &Path, version: &str, build: u64, key: &[u8; 32]) -> bool {
    // The prefix alone also occurs as a program constant. A second complete
    // identity, even with a different build number or key, is ambiguous.
    fn another_identity(bytes: &[u8]) -> bool {
        let fields = &bytes[PREFIX.len()..];
        std::str::from_utf8(&fields[..32])
            .is_ok_and(|s| canonical_version(s.trim_end_matches('\0')))
            && std::str::from_utf8(&fields[32..52])
                .is_ok_and(|s| number(s.trim_end_matches('\0')).is_some())
            && std::str::from_utf8(&fields[52..]).is_ok_and(|s| public(s).is_some())
    }
    fn contains(path: &Path, wanted: &[u8; STAMP_SIZE]) -> std::io::Result<bool> {
        let mut file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        if !(MIN_EXE..=MAX_EXE).contains(&size) {
            return Ok(false);
        }
        let mut dos = [0; 64];
        file.read_exact(&mut dos)?;
        let offset = u32::from_le_bytes(dos[60..].try_into().unwrap()) as u64;
        if &dos[..2] != b"MZ" || offset < 64 || offset > size - 6 {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut pe = [0; 6];
        file.read_exact(&mut pe)?;
        if &pe != b"PE\0\0\x64\x86" {
            return Ok(false);
        }
        file.rewind()?;
        let mut input = file.take(size);
        let mut buf = vec![0u8; 65536 + STAMP_SIZE];
        let mut carry = 0;
        let mut found = false;
        loop {
            let n = input.read(&mut buf[carry..])?;
            if n == 0 {
                break;
            }
            let used = carry + n;
            // Seek the rare first nonzero byte first. The prefix also occurs
            // in the executable as a standalone constant, which is not a stamp.
            if used >= STAMP_SIZE {
                for (i, &byte) in buf[1..=used - STAMP_SIZE + 1].iter().enumerate() {
                    if byte == b'F' && buf[i..].starts_with(PREFIX) {
                        let identity = &buf[i..i + STAMP_SIZE];
                        if identity == wanted {
                            if found {
                                return Ok(false);
                            }
                            found = true;
                        } else if another_identity(identity) {
                            return Ok(false);
                        }
                    }
                }
            }
            carry = used.min(STAMP_SIZE - 1);
            buf.copy_within(used - carry..used, 0);
        }
        Ok(found && input.limit() == 0)
    }
    canonical_version(version)
        && build > 0
        && contains(
            path,
            &stamp(version, &build.to_string(), &STANDARD.encode(key)),
        )
        .unwrap_or(false)
}
