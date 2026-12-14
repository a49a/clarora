//! Portable backups and cloud synchronization. Object storage transport lives separately.
use crate::data::schema::{TABLES, table_spec};
use crate::data::{Library, Row, id, insert, text};
use crate::object_storage::check_cancel;
use crate::process::Cancel;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};

mod archive;
mod attachments;
pub mod cloud;
mod compat;
mod legacy;
pub mod local_commit;
mod manifest;
mod restore;
pub mod sync;

/// User-visible backup scope. It only controls portable backups; revision sync
/// keeps its existing media policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupScope {
    #[default]
    Light,
    Full,
}

impl BackupScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "轻量备份",
            Self::Full => "完整备份",
        }
    }
}

/// Internal collection policy. `SyncLegacy` preserves the pre-existing
/// bilibili-links-only behavior for multi-device revision sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MediaPolicy {
    Light,
    Full,
    SyncLegacy,
}

impl From<BackupScope> for MediaPolicy {
    fn from(scope: BackupScope) -> Self {
        match scope {
            BackupScope::Light => Self::Light,
            BackupScope::Full => Self::Full,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackupEstimate {
    pub bytes: u64,
    pub files: usize,
    pub link_only: usize,
}

pub fn estimate(lib: &Library, scope: BackupScope) -> Result<BackupEstimate> {
    let cancel = crate::process::cancel_token();
    estimate_with_cancel(lib, scope, &cancel)
}

pub fn estimate_with_cancel(
    lib: &Library,
    scope: BackupScope,
    cancel: &crate::process::Cancel,
) -> Result<BackupEstimate> {
    let (manifest, files) = manifest::collect_cancellable(lib, cancel, scope.into())?;
    let mut bytes = 0u64;
    for path in files.values() {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            anyhow::bail!("已取消");
        }
        bytes = bytes.saturating_add(fs::metadata(path)?.len());
    }
    Ok(BackupEstimate {
        bytes,
        files: files.len(),
        link_only: manifest.sources.len(),
    })
}

pub fn estimates(lib: &Library) -> Result<(BackupEstimate, BackupEstimate)> {
    Ok((
        estimate(lib, BackupScope::Light)?,
        estimate(lib, BackupScope::Full)?,
    ))
}

pub use crate::object_storage::{
    Storage, StorageConfig, StorageProfile, UploadProgress, UploadStage,
    display_profile_name as display_storage_profile_name, list_profiles, profiles, select_profile,
};
pub use archive::{
    export_local, export_local_cancellable, export_local_scope, import_local,
    import_local_cancellable,
};
pub use cloud::{BackupVersion, CleanupPlan, CleanupResult, Retention};
pub use manifest::{
    BookAttachment, ContextBinding, LibraryState, Manifest, SubtitleAttachment, collect, validate,
};
pub use restore::{import_sqlite, merge};
pub use sync::SyncResult;

use attachments::{attachment_stamps, check_attachments, file_hash};
use manifest::{
    collect_cancellable, hash, map_manifest, material_context, safe_setting_sync, source_paths,
    valid_extension,
};
use restore::finish_restore;

pub(crate) use attachments::file_hash as local_media_hash;
