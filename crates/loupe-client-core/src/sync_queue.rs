//! Persistent offline-first upload queue with exponential backoff for `.loupe` archives.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::archive::current_utc_rfc3339;
use crate::error::LoupeError;

static NEXT_ID_SEQ: AtomicU64 = AtomicU64::new(1);

const BASE_BACKOFF_SECS: u64 = 15;
const MAX_BACKOFF_SECS: u64 = 900;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadStatus {
    Pending,
    Uploading,
    Failed,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedUpload {
    pub id: String,
    pub local_path: String,
    #[serde(default)]
    pub body_site_id: Option<String>,
    pub status: UploadStatus,
    pub attempts: u32,
    #[serde(default)]
    pub last_error: Option<String>,
    pub created_at_utc: String,
    pub next_retry_after_unix: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedQueue {
    items: Vec<QueuedUpload>,
}

/// JSON-backed offline upload queue with atomic temp-file + rename persistence.
#[derive(Debug, Clone)]
pub struct UploadQueue {
    path: PathBuf,
    items: Vec<QueuedUpload>,
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn compute_backoff_secs(attempts: u32) -> u64 {
    if attempts == 0 {
        return 0;
    }
    let exp = attempts.saturating_sub(1).min(6);
    let factor = 1u64 << (exp * 2); // 4^(attempts - 1)
    BASE_BACKOFF_SECS
        .saturating_mul(factor)
        .min(MAX_BACKOFF_SECS)
}

fn generate_queue_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = NEXT_ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("uq_{nanos:x}_{seq}")
}

impl UploadQueue {
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let items = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedQueue>(&s).ok())
            .map(|p| p.items)
            .unwrap_or_default();
        Self { path, items }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn list(&self) -> &[QueuedUpload] {
        &self.items
    }

    /// Enqueue a local `.loupe` path. Deduplicates existing pending/uploading/failed
    /// entries for the same `local_path` (updating `body_site_id` if newly provided).
    pub fn enqueue(
        &mut self,
        local_path: impl Into<String>,
        body_site_id: Option<String>,
    ) -> Result<QueuedUpload, LoupeError> {
        let local_path = local_path.into();
        let normalized_site = body_site_id.and_then(|s| {
            let trimmed = s.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        });

        if let Some(existing) = self.items.iter_mut().find(|item| {
            item.local_path == local_path
                && matches!(
                    item.status,
                    UploadStatus::Pending | UploadStatus::Uploading | UploadStatus::Failed
                )
        }) {
            if normalized_site.is_some() {
                existing.body_site_id = normalized_site;
            }
            if existing.status == UploadStatus::Failed {
                existing.status = UploadStatus::Pending;
                existing.next_retry_after_unix = 0;
            }
            let cloned = existing.clone();
            self.save()?;
            return Ok(cloned);
        }

        let item = QueuedUpload {
            id: generate_queue_id(),
            local_path,
            body_site_id: normalized_site,
            status: UploadStatus::Pending,
            attempts: 0,
            last_error: None,
            created_at_utc: current_utc_rfc3339(),
            next_retry_after_unix: 0,
        };
        self.items.push(item.clone());
        self.save()?;
        Ok(item)
    }

    pub fn remove(&mut self, id: &str) -> Result<bool, LoupeError> {
        let before = self.items.len();
        self.items.retain(|i| i.id != id);
        let removed = self.items.len() != before;
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    pub fn mark_uploading(&mut self, id: &str) -> Result<(), LoupeError> {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.status = UploadStatus::Uploading;
            item.attempts = item.attempts.saturating_add(1);
            item.last_error = None;
            self.save()?;
        }
        Ok(())
    }

    pub fn mark_completed(&mut self, id: &str) -> Result<(), LoupeError> {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.status = UploadStatus::Completed;
            item.last_error = None;
            item.next_retry_after_unix = 0;
            self.save()?;
        }
        Ok(())
    }

    pub fn mark_failed(
        &mut self,
        id: &str,
        error: impl Into<String>,
        now_unix: u64,
    ) -> Result<(), LoupeError> {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.status = UploadStatus::Failed;
            item.last_error = Some(error.into());
            let delay = compute_backoff_secs(item.attempts);
            item.next_retry_after_unix = now_unix.saturating_add(delay);
            self.save()?;
        }
        Ok(())
    }

    pub fn due_items(&self, now_unix: u64) -> Vec<QueuedUpload> {
        self.items
            .iter()
            .filter(|item| {
                matches!(item.status, UploadStatus::Pending | UploadStatus::Failed)
                    && item.next_retry_after_unix <= now_unix
            })
            .cloned()
            .collect()
    }

    fn save(&self) -> Result<(), LoupeError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let payload = serde_json::to_vec_pretty(&PersistedQueue {
            items: self.items.clone(),
        })?;
        let tmp_path = self.path.with_extension("json.tmp");
        fs::write(&tmp_path, &payload)?;
        fs::rename(&tmp_path, &self.path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_queue_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("loupe_sync_queue_{label}_{nanos}.json"))
    }

    #[test]
    fn enqueue_dedup_persist_and_remove() {
        let path = temp_queue_path("persist");
        let mut q = UploadQueue::load(&path);
        let first = q
            .enqueue("/tmp/a.loupe", Some("site-1".into()))
            .expect("enqueue first");
        let dup = q
            .enqueue("/tmp/a.loupe", Some("site-2".into()))
            .expect("enqueue dup");
        assert_eq!(first.id, dup.id);
        assert_eq!(dup.body_site_id.as_deref(), Some("site-2"));
        assert_eq!(q.list().len(), 1);

        let reloaded = UploadQueue::load(&path);
        assert_eq!(reloaded.list().len(), 1);
        assert_eq!(reloaded.list()[0].body_site_id.as_deref(), Some("site-2"));

        let mut q2 = reloaded;
        assert!(q2.remove(&first.id).expect("remove"));
        assert!(q2.list().is_empty());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn backoff_and_due_items() {
        let path = temp_queue_path("backoff");
        let mut q = UploadQueue::load(&path);
        let item = q.enqueue("/tmp/b.loupe", None).expect("enqueue");
        assert_eq!(q.due_items(1000).len(), 1);

        q.mark_uploading(&item.id).expect("uploading 1");
        q.mark_failed(&item.id, "offline", 1000).expect("failed 1");
        assert_eq!(q.list()[0].attempts, 1);
        assert_eq!(q.list()[0].next_retry_after_unix, 1015);
        assert!(q.due_items(1014).is_empty());
        assert_eq!(q.due_items(1015).len(), 1);

        q.mark_uploading(&item.id).expect("uploading 2");
        q.mark_failed(&item.id, "still offline", 1015)
            .expect("failed 2");
        assert_eq!(q.list()[0].next_retry_after_unix, 1015 + 60);

        q.mark_uploading(&item.id).expect("uploading 3");
        q.mark_failed(&item.id, "still offline", 2000)
            .expect("failed 3");
        assert_eq!(q.list()[0].next_retry_after_unix, 2000 + 240);

        q.mark_uploading(&item.id).expect("uploading 4");
        q.mark_failed(&item.id, "still offline", 3000)
            .expect("failed 4");
        assert_eq!(q.list()[0].next_retry_after_unix, 3000 + 900);

        q.mark_completed(&item.id).expect("completed");
        assert!(q.due_items(99999).is_empty());
        let _ = fs::remove_file(&path);
    }
}
