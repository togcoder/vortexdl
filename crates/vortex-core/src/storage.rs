use crate::error::VortexError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Remote file validator used to verify resume safety WITHOUT requiring identical URL strings.
/// This allows VortexDL to seamlessly resume when a signed CDN URL expires and is refreshed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileIdentity {
    pub size: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

impl FileIdentity {
    /// Checks whether a newly probed remote file matches an existing partial download.
    pub fn is_compatible(&self, other: &FileIdentity) -> bool {
        if self.size != other.size {
            return false;
        }
        if let (Some(a), Some(b)) = (&self.etag, &other.etag) {
            // Normalize weak ETag prefix `W/` for comparison if CDN toggles weak/strong tags.
            let norm_a = a.trim().trim_start_matches("W/");
            let norm_b = b.trim().trim_start_matches("W/");
            if !norm_a.is_empty() && !norm_b.is_empty() && norm_a != norm_b {
                return false;
            }
        }
        if let (Some(a), Some(b)) = (&self.last_modified, &other.last_modified) {
            if !a.trim().is_empty() && !b.trim().is_empty() && a.trim() != b.trim() {
                return false;
            }
        }
        true
    }
}

/// Persistent download checkpoint stored atomically alongside `<dest>.part`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Checkpoint {
    pub version: u32,
    pub url: String,
    pub identity: FileIdentity,
    pub segments: Vec<(u64, u64)>,
    pub updated_at: DateTime<Utc>,
}

impl Checkpoint {
    pub fn new(url: String, identity: FileIdentity, segments: Vec<(u64, u64)>) -> Self {
        Self {
            version: 1,
            url,
            identity,
            segments,
            updated_at: Utc::now(),
        }
    }
}

pub fn part_path(dest: &Path) -> PathBuf {
    append_extension(dest, "part")
}

pub fn checkpoint_path(dest: &Path) -> PathBuf {
    append_extension(dest, "vortex.json")
}

fn append_extension(path: &Path, ext: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".");
    os.push(ext);
    PathBuf::from(os)
}

/// Writes checkpoint atomically via `<path>.tmp` + `sync_all` + safe replace.
pub fn save_checkpoint_atomic(path: &Path, checkpoint: &Checkpoint) -> Result<(), VortexError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let tmp = append_extension(path, "tmp");
    let json = serde_json::to_vec_pretty(checkpoint)
        .map_err(|e| VortexError::Checkpoint(format!("serialize checkpoint: {e}")))?;

    {
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }

    replace_file_atomic(&tmp, path)?;
    Ok(())
}

pub fn load_checkpoint(path: &Path) -> Result<Checkpoint, VortexError> {
    let data = fs::read(path).map_err(|e| VortexError::Checkpoint(format!("read checkpoint: {e}")))?;
    serde_json::from_slice(&data)
        .map_err(|e| VortexError::Checkpoint(format!("parse checkpoint: {e}")))
}

/// Safely promotes `<dest>.part` to `<dest>` after all file handles are closed.
pub fn promote_part_file(part: &Path, dest: &Path, overwrite: bool) -> Result<(), VortexError> {
    if dest.exists() {
        if overwrite {
            fs::remove_file(dest)?;
        } else {
            return Err(VortexError::Checkpoint(format!(
                "destination already exists: {}",
                dest.display()
            )));
        }
    }
    fs::rename(part, dest)?;
    Ok(())
}

/// Two-step backup swap so Windows never fails `rename` when target already exists.
fn replace_file_atomic(tmp: &Path, target: &Path) -> Result<(), VortexError> {
    if !target.exists() {
        fs::rename(tmp, target)?;
        return Ok(());
    }
    let backup = append_extension(target, "bak");
    if backup.exists() {
        let _ = fs::remove_file(&backup);
    }
    fs::rename(target, &backup)?;
    if let Err(err) = fs::rename(tmp, target) {
        let _ = fs::rename(&backup, target);
        return Err(VortexError::Io(err));
    }
    let _ = fs::remove_file(&backup);
    Ok(())
}

/// Computes lowercase hex SHA-256 of a completed file.
pub fn compute_sha256(path: &Path) -> Result<String, VortexError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn identity_compatible_across_refreshed_signed_urls() {
        let old = FileIdentity {
            size: 1024,
            etag: Some("\"abc\"".to_string()),
            last_modified: Some("Wed, 10 Dec 2026 08:00:00 GMT".to_string()),
        };
        let refreshed = FileIdentity {
            size: 1024,
            etag: Some("W/\"abc\"".to_string()),
            last_modified: Some("Wed, 10 Dec 2026 08:00:00 GMT".to_string()),
        };
        let changed = FileIdentity {
            size: 2048,
            etag: Some("\"def\"".to_string()),
            last_modified: None,
        };
        assert!(old.is_compatible(&refreshed));
        assert!(!old.is_compatible(&changed));
    }

    #[test]
    fn atomic_checkpoint_roundtrip_overwrites_safely() {
        let dir = tempdir().unwrap();
        let ck_path = dir.path().join("sample.bin.vortex.json");

        let cp1 = Checkpoint::new(
            "https://example.com/file?token=1".into(),
            FileIdentity {
                size: 500,
                etag: Some("\"e1\"".into()),
                last_modified: None,
            },
            vec![(0, 500)],
        );
        save_checkpoint_atomic(&ck_path, &cp1).unwrap();

        let cp2 = Checkpoint::new(
            "https://example.com/file?token=2".into(),
            cp1.identity.clone(),
            vec![(250, 500)],
        );
        save_checkpoint_atomic(&ck_path, &cp2).unwrap();

        let loaded = load_checkpoint(&ck_path).unwrap();
        assert_eq!(loaded.url, "https://example.com/file?token=2");
        assert_eq!(loaded.segments, vec![(250, 500)]);
    }
}
