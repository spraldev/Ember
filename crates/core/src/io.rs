//! atomic output directories that are never overwritten

use crate::{ErrorCode, LcoError, Result};
use std::path::{Path, PathBuf};

/// files go into a folder ending in .partial and [OutputDir::commit] renames it into place
/// so an interrupted run never leaves output that looks complete
#[derive(Debug)]
pub struct OutputDir {
    tmp: PathBuf,
    dest: PathBuf,
}

impl OutputDir {
    pub fn create(dest: &Path) -> Result<Self> {
        if dest.exists() {
            return Err(LcoError::new(
                ErrorCode::AlreadyExists,
                format!("{} already exists; outputs are never overwritten", dest.display()),
            ));
        }
        let mut name = dest.file_name().ok_or_else(|| LcoError::invalid("output path has no final component"))?.to_owned();
        name.push(".partial");
        let tmp = dest.with_file_name(name);
        if tmp.exists() {
            // only ever our own interrupted output since this tool reserves the suffix
            std::fs::remove_dir_all(&tmp)?;
        }
        std::fs::create_dir_all(&tmp)?;
        Ok(Self { tmp, dest: dest.to_owned() })
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.tmp.join(name)
    }
    pub fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let p = self.path(name);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(p, bytes)?;
        Ok(())
    }
    pub fn write_json<T: serde::Serialize>(&self, name: &str, v: &T) -> Result<()> {
        let mut s = serde_json::to_vec_pretty(v).map_err(|e| LcoError::invariant(format!("serialising {name}: {e}")))?;
        s.push(b'\n');
        self.write(name, &s)
    }

    /// write SHA256SUMS then publish the directory in one rename
    pub fn commit(self) -> Result<PathBuf> {
        let mut names = vec![];
        walk(&self.tmp, &self.tmp, &mut names)?;
        names.sort();
        let mut sums = String::new();
        for n in &names {
            sums.push_str(&format!("{}  {n}\n", crate::hash::sha256_file(&self.tmp.join(n))?));
        }

        std::fs::write(self.tmp.join("SHA256SUMS"), sums)?;
        std::fs::rename(&self.tmp, &self.dest)?;
        Ok(self.dest)
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            walk(root, &p, out)?;
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

pub fn verify_dir(dir: &Path) -> Result<()> {
    let sums = std::fs::read_to_string(dir.join("SHA256SUMS"))
        .map_err(|e| LcoError::corrupt(format!("{}: incomplete output, no SHA256SUMS ({e})", dir.display())))?;
    for line in sums.lines() {
        let (want, name) = line.split_once("  ").ok_or_else(|| LcoError::corrupt("malformed SHA256SUMS"))?;
        if crate::hash::sha256_file(&dir.join(name))? != want {
            return Err(LcoError::corrupt(format!("{name} does not match its recorded checksum")));
        }
    }
    Ok(())
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let b = std::fs::read(path).map_err(|e| LcoError::new(LcoError::from(e).code, format!("cannot read {}", path.display())))?;
    serde_json::from_slice(&b).map_err(|e| LcoError::corrupt(format!("{}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_is_atomic_and_never_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("run");
        let o = OutputDir::create(&dest).unwrap();
        o.write("a/b.txt", b"hi").unwrap();
        assert!(!dest.exists());
        o.commit().unwrap();
        verify_dir(&dest).unwrap();
        assert_eq!(OutputDir::create(&dest).unwrap_err().code, ErrorCode::AlreadyExists);
        std::fs::write(dest.join("a/b.txt"), b"tampered").unwrap();
        assert_eq!(verify_dir(&dest).unwrap_err().code, ErrorCode::CorruptData);
    }
}
