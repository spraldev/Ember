//! source ledger: where every input came from and whether the local copy is still the same

use lco_core::hash::sha256_file;
use lco_core::io::read_json;
use lco_core::{ErrorCode, LcoError, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MANIFEST_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: u32,
    pub dataset: String,
    /// [west, south, east, north] in degrees
    pub bbox: [f64; 4],
    pub snapshot_time: String,
    pub timezone: String,
    #[serde(default)]
    pub notice: String,
    pub source: Vec<Source>,
    #[serde(default)]
    pub normalized: Vec<Table>,
    #[serde(flatten)]
    pub other: toml::Table,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub local_path: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub critical: bool,
    #[serde(flatten)]
    pub other: toml::Table,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Table {
    pub name: String,
    pub path: String,
    pub sha256: String,
    pub rows: u64,
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Gap {
    pub id: String,
    pub source: String,
    pub what: String,
    pub impact: String,
    pub critical: bool,
    pub remedy: String,
    pub fallback: String,
}

#[derive(Debug, Clone)]
pub struct Ledger {
    pub manifest: Manifest,
    pub gaps: Vec<Gap>,
    pub dir: PathBuf,
    pub root: PathBuf,
}

impl Ledger {
    pub fn open(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).map_err(|e| LcoError::new(LcoError::from(e).code, format!("cannot read {}", path.display())))?;
        let manifest: Manifest = toml::from_str(&text).map_err(|e| LcoError::invalid(format!("{}: {e}", path.display())))?;
        if manifest.schema_version != MANIFEST_SCHEMA {
            return Err(LcoError::new(ErrorCode::UnsupportedSchema, format!("source manifest version {}", manifest.schema_version)));
        }
        let dir = path.parent().unwrap_or(Path::new(".")).to_owned();
        let gaps = if dir.join("missing_data.json").exists() { read_json(&dir.join("missing_data.json"))? } else { vec![] };

        // ledger paths start at the project root
        // that is the nearest ancestor where they resolve
        let probe = manifest.source.iter().find(|s| !s.local_path.is_empty()).map(|s| s.local_path.clone());
        let full = dir.canonicalize().map_err(LcoError::from)?;
        let root =
            full.ancestors().find(|a| probe.as_ref().is_none_or(|p| a.join(p).exists())).map_or_else(|| full.clone(), Path::to_path_buf);
        Ok(Self { manifest, gaps, dir, root })
    }

    /// local copy of a source after checking it against the recorded hash
    pub fn file(&self, id: &str) -> Result<PathBuf> {
        let s = self
            .manifest
            .source
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| LcoError::new(ErrorCode::MissingData, format!("source {id:?} is not in the manifest")))?;
        self.checked(s)
    }
    fn checked(&self, s: &Source) -> Result<PathBuf> {
        let p = self.root.join(&s.local_path);
        if s.local_path.is_empty() || !p.exists() {
            let how = self.gaps.iter().find(|g| g.source == s.id).map_or("", |g| g.remedy.as_str());
            return Err(LcoError::new(ErrorCode::MissingData, format!("source {} has no local copy; {how}", s.id)));
        }
        same(&p, &s.sha256, &s.id)?;
        Ok(p)
    }
    pub fn table(&self, name: &str) -> Result<PathBuf> {
        let t = self.manifest.normalized.iter().find(|t| t.name == name);
        let t = t.ok_or_else(|| LcoError::new(ErrorCode::MissingData, format!("table {name:?} is not in the manifest")))?;
        let p = self.root.join(&t.path);
        if !p.exists() {
            return Err(LcoError::new(ErrorCode::MissingData, format!("table {name}: {} does not exist; see DATA.md", t.path)));
        }
        same(&p, &t.sha256, name)?;
        Ok(p)
    }
    /// check every local copy
    /// returns the sources that have none
    pub fn verify_all(&self) -> Result<Vec<String>> {
        let mut absent = vec![];
        for t in &self.manifest.normalized {
            self.table(&t.name)?;
        }
        for s in &self.manifest.source {
            match self.checked(s) {
                Ok(_) => {}
                Err(e) if e.code == ErrorCode::MissingData && !s.critical => absent.push(s.id.clone()),
                Err(e) => return Err(e),
            }
        }
        if let Some(g) = self.gaps.iter().find(|g| g.critical) {
            return Err(LcoError::new(ErrorCode::MissingData, format!("critical input missing: {}. {}", g.what, g.remedy)));
        }
        Ok(absent)
    }
}

fn same(p: &Path, want: &str, id: &str) -> Result<()> {
    let have = sha256_file(p)?;
    if have == want {
        Ok(())
    } else {
        Err(LcoError::corrupt(format!("{id} changed: {} has SHA-256 {have}, the manifest says {want}", p.display())))
    }
}
