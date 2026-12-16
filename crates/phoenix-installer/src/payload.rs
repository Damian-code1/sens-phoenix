use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

pub const MARK: &[u8; 8] = b"PHXPACK1";
const TAIL: u64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Payload {
    pub start: u64,
    pub packed: u64,
    pub unpacked: u64,
}

pub fn find(file: &mut File) -> io::Result<Option<Payload>> {
    let len = file.seek(SeekFrom::End(0))?;
    if len < TAIL {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(len - TAIL))?;
    let (mut unpacked, mut packed, mut mark) = ([0u8; 8], [0u8; 8], [0u8; 8]);
    file.read_exact(&mut unpacked)?;
    file.read_exact(&mut packed)?;
    file.read_exact(&mut mark)?;
    let packed = u64::from_le_bytes(packed);
    Ok((mark == *MARK && packed <= len - TAIL).then(|| Payload { start: len - TAIL - packed, packed, unpacked: u64::from_le_bytes(unpacked) }))
}

pub fn unpack(source: &Path, target: &Path, mut progress: impl FnMut(f32)) -> io::Result<()> {
    let mut file = File::open(source)?;
    let p = find(&mut file)?.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "this installer carries no client"))?;
    file.seek(SeekFrom::Start(p.start))?;
    let mut data = flate2::read::GzDecoder::new(io::BufReader::new(file.take(p.packed)));
    let mut out = File::create(target)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = data.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        done += n as u64;
        progress((done as f64 / p.unpacked.max(1) as f64).min(1.) as f32);
    }
    if done != p.unpacked {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the installer is incomplete, download it again"));
    }
    out.sync_all()
}

pub fn copy_without_payload(source: &Path, target: &Path) -> io::Result<()> {
    let mut file = File::open(source)?;
    let end = match find(&mut file)? {
        Some(p) => p.start,
        None => file.metadata()?.len(),
    };
    file.seek(SeekFrom::Start(0))?;
    io::copy(&mut file.take(end), &mut File::create(target)?).map(drop)
}

#[cfg(test)]
pub fn pack(program: &[u8], client: &[u8]) -> Vec<u8> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(client).unwrap();
    let gz = gz.finish().unwrap();
    [program, &gz, &(client.len() as u64).to_le_bytes(), &(gz.len() as u64).to_le_bytes(), MARK].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("phx-payload-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_client_comes_out_as_it_went_in() {
        let d = scratch("roundtrip");
        let client: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(d.join("setup.exe"), pack(b"MZ program", &client)).unwrap();
        let mut seen = Vec::new();
        unpack(&d.join("setup.exe"), &d.join("client.exe"), |p| seen.push(p)).unwrap();
        assert_eq!(std::fs::read(d.join("client.exe")).unwrap(), client);
        assert!(seen.len() > 1 && seen.is_sorted() && seen.last() == Some(&1.));
        copy_without_payload(&d.join("setup.exe"), &d.join("uninstall.exe")).unwrap();
        assert_eq!(std::fs::read(d.join("uninstall.exe")).unwrap(), b"MZ program");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_truncated_or_empty_installer_is_refused() {
        let d = scratch("broken");
        let mut bytes = pack(b"MZ", &[7; 90_000]);
        std::fs::write(d.join("plain.exe"), b"MZ only a program, without any client in it").unwrap();
        assert!(unpack(&d.join("plain.exe"), &d.join("out"), |_| {}).is_err());
        let damaged = bytes.len() - 40;
        bytes[damaged] ^= 0xFF;
        std::fs::write(d.join("damaged.exe"), bytes).unwrap();
        assert!(unpack(&d.join("damaged.exe"), &d.join("out"), |_| {}).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
