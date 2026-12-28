//! Small, read-only RIFF reader. Only the signal the model expects is accepted.
//! ffmpeg writes metadata chunks (LIST, JUNK, ...) before the data section.
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn u32le(x: &[u8]) -> u32 {
    u32::from_le_bytes(x[..4].try_into().unwrap())
}

pub struct Pcm<R> {
    stream: R,
    left: usize,
    pub samples: usize,
}

impl Pcm<File> {
    pub fn file(path: &Path) -> io::Result<Self> {
        Self::open(File::open(path)?)
    }
}

impl<R: Read + Seek> Pcm<R> {
    fn open(mut stream: R) -> io::Result<Self> {
        let total = stream.seek(SeekFrom::End(0))?;
        stream.rewind()?;
        let mut header = [0; 12];
        stream.read_exact(&mut header)?;
        if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
            return Err(invalid("Expected a RIFF/WAVE file"));
        }
        let limit = u32le(&header[4..]) as u64 + 8;
        if limit > total {
            return Err(invalid("Incomplete WAV file"));
        }
        let mut format_found = false;
        while stream.stream_position()? + 8 <= limit {
            let mut chunk = [0; 8];
            stream.read_exact(&mut chunk)?;
            let n = u32le(&chunk[4..]) as u64;
            let end = stream.stream_position()? + n;
            if end > limit {
                return Err(invalid("Incomplete WAV chunk"));
            }
            match &chunk[..4] {
                b"fmt " => {
                    let mut fmt = [0; 16];
                    if n < 16 || format_found {
                        return Err(invalid("Invalid WAV format header"));
                    }
                    stream.read_exact(&mut fmt)?;
                    if fmt[..4] != [1, 0, 1, 0]
                        || u32le(&fmt[4..]) != tinyasr::SAMPLE_RATE
                        || fmt[12..] != [2, 0, 16, 0]
                    {
                        return Err(invalid("Use mono PCM16 at 16000 Hz"));
                    }
                    format_found = true;
                }
                b"data" => {
                    if !format_found || n == 0 || !n.is_multiple_of(2) {
                        return Err(invalid("Expected non-empty mono PCM16 data"));
                    }
                    let samples = (n / 2) as usize;
                    return Ok(Self {
                        stream,
                        left: samples,
                        samples,
                    });
                }
                _ => {}
            }
            stream.seek(SeekFrom::Start(end + (n & 1)))?;
        }
        Err(invalid("Missing WAV data"))
    }

    pub fn read(&mut self, max_samples: usize) -> io::Result<Vec<f32>> {
        let n = max_samples.min(self.left);
        let mut raw = vec![0; n * 2];
        self.stream.read_exact(&mut raw)?;
        self.left -= n;
        Ok(raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b) as f32 / 32768.)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    fn wav() -> Vec<u8> {
        b"RIFF\x32\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0JUNK\x01\0\0\0x\0data\x04\0\0\0\0\x80\0\x40".to_vec()
    }
    #[test]
    fn padded_metadata_and_bounded_reads() {
        let mut f = Pcm::open(Cursor::new(wav())).unwrap();
        assert_eq!(f.read(1).unwrap(), [-1.]);
        assert_eq!(f.read(16000).unwrap(), [0.5]);
        assert!(f.read(1).unwrap().is_empty());
    }
    #[test]
    fn rejects_cut_off_audio_and_stereo() {
        let mut b = wav();
        b[22] = 2;
        assert!(Pcm::open(Cursor::new(&b)).is_err());
        let b = wav();
        for n in 0..b.len() {
            assert!(Pcm::open(Cursor::new(&b[..n])).is_err());
        }
    }
}
