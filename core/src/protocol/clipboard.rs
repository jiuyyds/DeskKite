//! Portable bidirectional shared clipboard wire protocol (text, lossless PNG images, and chunked files/folders).

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Maximum UTF-8 text payload auto-synced across clipboard (4 MB).
pub const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
/// Maximum PNG-compressed image payload synced across clipboard (20 MB).
pub const MAX_IMAGE_PNG_BYTES: usize = 20 * 1024 * 1024;
/// Files/folders up to 50 MB total (and <= 500 entries) auto-sync immediately in background
/// over the isolated `/clipboard` TCP channel. Larger transfers prompt the user first.
pub const AUTO_PULL_FILE_LIMIT_BYTES: u64 = 50 * 1024 * 1024;
pub const AUTO_PULL_MAX_FILES: usize = 500;
/// Hard safety cap for a single clipboard file batch (4 GB / 10,000 entries).
pub const MAX_FILE_BATCH_BYTES: u64 = 4 * 1024 * 1024 * 1024;
pub const MAX_FILE_BATCH_ENTRIES: usize = 10_000;
/// Binary chunk size for streaming file transfers (256 KB).
pub const FILE_CHUNK_BYTES: usize = 256 * 1024;

pub const BIN_TYPE_IMAGE_PNG: u8 = 0x30;
pub const BIN_TYPE_FILE_CHUNK: u8 = 0x31;

#[derive(Debug, Clone)]
pub enum LocalClipboardItem {
    Text {
        hash: String,
        text: String,
    },
    ImagePng {
        hash: String,
        png_bytes: Vec<u8>,
        width: u32,
        height: u32,
    },
    Files {
        hash: String,
        paths: Vec<PathBuf>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipFileEntry {
    pub rel_path: String,
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClipWireMessage {
    Hello {
        machine_id: String,
        role: String,
    },
    Text {
        hash: String,
        text: String,
    },
    ImageMeta {
        id: String,
        hash: String,
        width: u32,
        height: u32,
        size: usize,
    },
    FilesOffer {
        id: String,
        hash: String,
        total_bytes: u64,
        file_count: usize,
        top_level: Vec<String>,
        entries: Vec<ClipFileEntry>,
        /// When true, the peer pulls immediately even if > 50 MB (user explicitly clicked Send).
        #[serde(default)]
        auto_accept: bool,
    },
    FilesPull {
        id: String,
    },
    FilesComplete {
        id: String,
    },
    FilesApplied {
        id: String,
        file_count: usize,
        total_bytes: u64,
    },
    FilesError {
        id: String,
        message: String,
    },
}

/// Lightweight status events emitted by the clipboard sync engine to client UIs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardUiEvent {
    /// "synced_text" | "synced_image" | "synced_files" | "progress" | "offer_pending" | "error" | "loopback_skipped"
    pub kind: String,
    /// "inbound" (remote -> local) | "outbound" (local -> remote) | "system"
    pub direction: String,
    pub offer_id: Option<String>,
    pub file_count: usize,
    pub total_bytes: u64,
    pub transferred_bytes: u64,
    pub label: String,
}

pub fn sha256_tagged(tag: &str, data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(tag.as_bytes());
    h.update(b":");
    h.update(data);
    hex::encode(h.finalize())
}

pub fn encode_image_binary(id: &str, png_bytes: &[u8]) -> Vec<u8> {
    let id_b = id.as_bytes();
    let id_len = id_b.len().min(255);
    let mut out = Vec::with_capacity(2 + id_len + png_bytes.len());
    out.push(BIN_TYPE_IMAGE_PNG);
    out.push(id_len as u8);
    out.extend_from_slice(&id_b[..id_len]);
    out.extend_from_slice(png_bytes);
    out
}

pub fn decode_image_binary(frame: &[u8]) -> Option<(String, &[u8])> {
    if frame.len() < 2 || frame[0] != BIN_TYPE_IMAGE_PNG {
        return None;
    }
    let id_len = frame[1] as usize;
    if frame.len() < 2 + id_len {
        return None;
    }
    let id = std::str::from_utf8(&frame[2..2 + id_len]).ok()?.to_string();
    Some((id, &frame[2 + id_len..]))
}

pub fn encode_file_chunk_binary(
    id: &str,
    entry_idx: u32,
    offset: u64,
    chunk: &[u8],
) -> Vec<u8> {
    let id_b = id.as_bytes();
    let id_len = id_b.len().min(255);
    let mut out = Vec::with_capacity(2 + id_len + 12 + chunk.len());
    out.push(BIN_TYPE_FILE_CHUNK);
    out.push(id_len as u8);
    out.extend_from_slice(&id_b[..id_len]);
    out.extend_from_slice(&entry_idx.to_le_bytes());
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(chunk);
    out
}

pub fn decode_file_chunk_binary(frame: &[u8]) -> Option<(String, u32, u64, &[u8])> {
    if frame.len() < 2 || frame[0] != BIN_TYPE_FILE_CHUNK {
        return None;
    }
    let id_len = frame[1] as usize;
    let header_end = 2 + id_len + 12;
    if frame.len() < header_end {
        return None;
    }
    let id = std::str::from_utf8(&frame[2..2 + id_len]).ok()?.to_string();
    let entry_idx = u32::from_le_bytes(frame[2 + id_len..6 + id_len].try_into().ok()?);
    let offset = u64::from_le_bytes(frame[6 + id_len..14 + id_len].try_into().ok()?);
    Some((id, entry_idx, offset, &frame[header_end..]))
}

/// Validates and converts a wire relative path (`a/b/c.txt`) into a safe platform `PathBuf`,
/// rejecting path traversal (`..`), absolute paths, drive prefixes, and empty names.
pub fn sanitize_rel_path(raw: &str) -> Result<PathBuf, String> {
    let normalized = raw.replace('\\', "/");
    let p = Path::new(&normalized);
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.is_empty() || s.contains(':') {
                    return Err(format!("invalid path segment in '{raw}'"));
                }
                clean.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("unsafe path traversal rejected: '{raw}'"));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("empty relative path".to_string());
    }
    Ok(clean)
}

#[derive(Debug, Clone)]
pub struct CollectedFileBatch {
    pub hash: String,
    pub total_bytes: u64,
    pub file_count: usize,
    pub top_level: Vec<String>,
    pub entries: Vec<ClipFileEntry>,
    /// Source disk paths aligned 1:1 with `entries` (empty PathBuf for directories).
    pub source_paths: Vec<PathBuf>,
}

/// Walks copied top-level file/folder paths into a flat manifest preserving folder hierarchy.
pub fn collect_files_for_paths(paths: &[PathBuf]) -> Result<CollectedFileBatch, String> {
    let mut entries = Vec::new();
    let mut source_paths = Vec::new();
    let mut top_level = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut file_count: usize = 0;
    let mut used_top_names = std::collections::HashSet::new();
    let mut hasher = Sha256::new();
    hasher.update(b"files:");

    for root_path in paths {
        let meta = std::fs::metadata(root_path)
            .map_err(|e| format!("cannot access {}: {e}", root_path.display()))?;
        let base_name = root_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("missing filename for {}", root_path.display()))?;

        let mut unique_name = base_name.clone();
        let mut suffix = 2usize;
        while !used_top_names.insert(unique_name.to_ascii_lowercase()) {
            unique_name = format!("{suffix}_{base_name}");
            suffix += 1;
        }
        top_level.push(unique_name.clone());

        if meta.is_file() {
            let sz = meta.len();
            total_bytes = total_bytes.saturating_add(sz);
            if total_bytes > MAX_FILE_BATCH_BYTES {
                return Err("copied files exceed 4 GB clipboard transfer limit".to_string());
            }
            file_count += 1;
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            hasher.update(format!("F|{unique_name}|{sz}|{mtime}\n").as_bytes());
            entries.push(ClipFileEntry {
                rel_path: unique_name,
                size: sz,
                is_dir: false,
            });
            source_paths.push(root_path.clone());
        } else if meta.is_dir() {
            walk_dir_recursive(
                root_path,
                &unique_name,
                &mut entries,
                &mut source_paths,
                &mut total_bytes,
                &mut file_count,
                &mut hasher,
            )?;
        }
    }

    if entries.is_empty() {
        return Err("no transferable files or directories found".to_string());
    }

    Ok(CollectedFileBatch {
        hash: hex::encode(hasher.finalize()),
        total_bytes,
        file_count,
        top_level,
        entries,
        source_paths,
    })
}

fn walk_dir_recursive(
    disk_dir: &Path,
    rel_prefix: &str,
    entries: &mut Vec<ClipFileEntry>,
    source_paths: &mut Vec<PathBuf>,
    total_bytes: &mut u64,
    file_count: &mut usize,
    hasher: &mut Sha256,
) -> Result<(), String> {
    if entries.len() >= MAX_FILE_BATCH_ENTRIES {
        return Err(format!("exceeded max {MAX_FILE_BATCH_ENTRIES} clipboard entries"));
    }
    hasher.update(format!("D|{rel_prefix}\n").as_bytes());
    entries.push(ClipFileEntry {
        rel_path: rel_prefix.to_string(),
        size: 0,
        is_dir: true,
    });
    source_paths.push(PathBuf::new());

    let mut children: Vec<PathBuf> = std::fs::read_dir(disk_dir)
        .map_err(|e| format!("cannot read dir {}: {e}", disk_dir.display()))?
        .filter_map(|res| res.ok().map(|e| e.path()))
        .collect();
    children.sort();

    for child in children {
        let Ok(meta) = std::fs::symlink_metadata(&child) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let Some(name) = child.file_name().map(|s| s.to_string_lossy().to_string()) else {
            continue;
        };
        if entries.len() >= MAX_FILE_BATCH_ENTRIES {
            return Err(format!("exceeded max {MAX_FILE_BATCH_ENTRIES} clipboard entries"));
        }
        let child_rel = format!("{rel_prefix}/{name}");
        if meta.is_file() {
            let sz = meta.len();
            *total_bytes = total_bytes.saturating_add(sz);
            if *total_bytes > MAX_FILE_BATCH_BYTES {
                return Err("copied folder exceeds 4 GB clipboard transfer limit".to_string());
            }
            *file_count += 1;
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            hasher.update(format!("F|{child_rel}|{sz}|{mtime}\n").as_bytes());
            entries.push(ClipFileEntry {
                rel_path: child_rel,
                size: sz,
                is_dir: false,
            });
            source_paths.push(child);
        } else if meta.is_dir() {
            walk_dir_recursive(
                &child,
                &child_rel,
                entries,
                source_paths,
                total_bytes,
                file_count,
                hasher,
            )?;
        }
    }
    Ok(())
}

/// Keeps only the newest `keep_count` incoming clipboard transfer directories to avoid disk bloat.
pub fn prune_old_staging_dirs(incoming_root: &Path, keep_count: usize) {
    let Ok(rd) = std::fs::read_dir(incoming_root) else {
        return;
    };
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let p = e.path();
            if p.is_dir() {
                let m = e
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(std::time::UNIX_EPOCH);
                Some((m, p))
            } else {
                None
            }
        })
        .collect();
    dirs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old_dir) in dirs.into_iter().skip(keep_count) {
        let _ = std::fs::remove_dir_all(old_dir);
    }
}

/// Stable per-machine identifier used by `/clipboard` handshake to skip same-PC localhost loopback.
pub fn local_machine_fingerprint() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "unknown-host".to_string())
        .trim()
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_binary_image_and_file_chunks() {
        let img = encode_image_binary("img-42", b"\x89PNG\r\n\x1a\nPAYLOAD");
        let (id, payload) = decode_image_binary(&img).expect("decode image");
        assert_eq!(id, "img-42");
        assert_eq!(payload, b"\x89PNG\r\n\x1a\nPAYLOAD");

        let chunk = encode_file_chunk_binary("xfer-9", 7, 1048576, b"hello chunk");
        let (fid, idx, off, data) = decode_file_chunk_binary(&chunk).expect("decode chunk");
        assert_eq!(fid, "xfer-9");
        assert_eq!(idx, 7);
        assert_eq!(off, 1048576);
        assert_eq!(data, b"hello chunk");
    }

    #[test]
    fn rejects_unsafe_relative_paths() {
        assert!(sanitize_rel_path("../evil.exe").is_err());
        assert!(sanitize_rel_path("a/../../etc/passwd").is_err());
        assert!(sanitize_rel_path("C:/Windows/win.ini").is_err());
        assert!(sanitize_rel_path("/abs/path").is_err());
        assert!(sanitize_rel_path("").is_err());

        let ok = sanitize_rel_path("ProjectA/src/main.rs").expect("valid rel path");
        assert_eq!(ok, PathBuf::from("ProjectA").join("src").join("main.rs"));
    }

    #[test]
    fn collects_nested_folder_and_files_preserving_structure() {
        let base = std::env::temp_dir().join(format!("steeddesk_clip_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let folder = base.join("FolderA");
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("a.txt"), b"alpha").unwrap();
        std::fs::write(folder.join("sub").join("b.bin"), b"1234567890").unwrap();
        let single = base.join("solo.md");
        std::fs::write(&single, b"# hi").unwrap();

        let batch = collect_files_for_paths(&[folder, single]).expect("collect batch");
        assert_eq!(batch.top_level, vec!["FolderA", "solo.md"]);
        assert_eq!(batch.file_count, 3);
        assert_eq!(batch.total_bytes, 5 + 10 + 4);
        assert!(batch
            .entries
            .iter()
            .any(|e| e.rel_path == "FolderA/sub/b.bin" && e.size == 10));
        assert!(batch
            .entries
            .iter()
            .any(|e| e.rel_path == "solo.md" && e.size == 4));

        let _ = std::fs::remove_dir_all(&base);
    }
}
