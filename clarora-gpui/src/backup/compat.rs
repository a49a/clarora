//! Wire-format compatibility boundary (Phase C2/D1).
//!
//! Local v2 manifests stay readable. Cloud envelopes are classified separately
//! so callers can reject unknown versions before mutating local state.
use crate::backup::manifest::Manifest;
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireFormat {
    LocalManifestV2,
    LocalManifestV3,
    CloudEnvelopeV3,
    CloudEnvelopeV4,
    Unknown,
}

/// Classify a decoded object without trusting fields that are not present.
pub fn classify(value: &Value) -> WireFormat {
    if value.get("format_version").and_then(Value::as_u64) == Some(3)
        && value.get("manifest").is_some_and(Value::is_object)
    {
        return WireFormat::CloudEnvelopeV3;
    }
    if value.get("format_version").and_then(Value::as_u64) == Some(4)
        && value.get("head").is_some()
        && value.get("vault").is_some()
    {
        return WireFormat::CloudEnvelopeV4;
    }
    match value.get("version").and_then(Value::as_u64) {
        Some(2) if value.get("data").is_some() && value.get("id").is_some() => {
            WireFormat::LocalManifestV2
        }
        Some(3) if value.get("data").is_some() && value.get("id").is_some() => {
            WireFormat::LocalManifestV3
        }
        _ => WireFormat::Unknown,
    }
}

pub fn require_local_manifest(value: &Value) -> Result<()> {
    ensure!(
        matches!(
            classify(value),
            WireFormat::LocalManifestV2 | WireFormat::LocalManifestV3
        ),
        "UNSUPPORTED_BACKUP_VERSION：不支持的本地备份版本"
    );
    Ok(())
}

/// Validate the ZIP attachment index before any file is materialized.
pub fn validate_attachment_index(manifest: &Manifest) -> Result<()> {
    let file_pattern = regex::Regex::new(r"^media/[A-Za-z0-9_.-]{1,160}$")?;
    let sidecar_pattern = regex::Regex::new(r"^media/sidecar-[0-9]+\.json$")?;
    let mut names = BTreeSet::new();
    for name in manifest.files.values() {
        ensure!(file_pattern.is_match(name), "备份附件路径无效：{name}");
        let leaf = name.strip_prefix("media/").unwrap_or(name);
        ensure!(
            !leaf.is_empty() && leaf != "." && leaf != ".." && !leaf.contains('/'),
            "备份附件路径无效：{name}"
        );
        ensure!(names.insert(name), "备份附件路径重复：{name}");
    }
    let mut sidecars = BTreeSet::new();
    for name in manifest.sidecars.values() {
        ensure!(sidecar_pattern.is_match(name), "备份旁车路径无效：{name}");
        ensure!(
            name != "media/." && name != "media/..",
            "备份旁车路径无效：{name}"
        );
        ensure!(sidecars.insert(name), "备份旁车路径重复：{name}");
    }
    ensure!(
        manifest.sources.len() <= 100_000
            && manifest.files.len() <= 100_000
            && manifest.sidecars.len() <= 100_000,
        "备份附件索引过大"
    );
    ensure!(
        names.intersection(&sidecars).next().is_none(),
        "备份附件与旁车索引重名"
    );
    Ok(())
}

#[derive(Clone, Debug, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachmentIndex {
    pub reference: String,
    pub path: String,
}

#[derive(Clone, Default, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DomainGraphV3 {
    #[serde(default)]
    pub videos: Option<crate::video_library::Collection>,
    #[serde(default)]
    pub books: Vec<crate::backup::manifest::BookAttachment>,
    #[serde(default)]
    pub subtitles: Vec<crate::backup::manifest::SubtitleAttachment>,
    #[serde(default)]
    pub contexts: Vec<crate::backup::manifest::ContextBinding>,
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    #[serde(default)]
    pub attachments: Vec<AttachmentIndex>,
    #[serde(default)]
    pub sidecars: BTreeMap<String, String>,
    #[serde(default)]
    pub origins: BTreeMap<String, crate::video_source::Origin>,
}

#[derive(Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManifestV3 {
    pub version: u32,
    pub id: String,
    pub created_at: String,
    pub data: BTreeMap<String, Vec<crate::data::Row>>,
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub sources: BTreeMap<String, String>,
    #[serde(default)]
    pub graph: DomainGraphV3,
}

/// Build the v3 domain graph from a validated v2 manifest. The attachment
/// index is explicit; no path is inferred from the ZIP entry name alone.
pub fn upgrade_v2_to_v3(manifest: &Manifest) -> ManifestV3 {
    let attachments: Vec<AttachmentIndex> = manifest
        .files
        .iter()
        .map(|(reference, path)| AttachmentIndex {
            reference: reference.clone(),
            path: path.clone(),
        })
        .collect();
    let graph = manifest
        .library
        .clone()
        .map(|library| DomainGraphV3 {
            videos: library.videos,
            books: library.books,
            subtitles: library.subtitles,
            contexts: library.contexts,
            settings: library.settings,
            attachments: attachments.clone(),
            sidecars: manifest.sidecars.clone(),
            origins: manifest.origins.clone(),
        })
        .unwrap_or_else(|| DomainGraphV3 {
            attachments,
            sidecars: manifest.sidecars.clone(),
            origins: manifest.origins.clone(),
            ..DomainGraphV3::default()
        });
    ManifestV3 {
        version: 3,
        id: manifest.id.clone(),
        created_at: manifest.created_at.clone(),
        data: manifest.data.clone(),
        files: manifest.files.clone(),
        sources: manifest.sources.clone(),
        graph,
    }
}

/// Normalize a v3 manifest back to the v2 value model used by the restore
/// engine after validating the explicit attachment index.
pub fn downgrade_v3(mut manifest: ManifestV3) -> Result<Manifest> {
    ensure!(manifest.version == 3, "备份版本不是 3");
    ensure!(
        manifest.graph.attachments.len() == manifest.files.len(),
        "附件索引数量与 files 不一致"
    );
    let mut seen = BTreeSet::new();
    for attachment in &manifest.graph.attachments {
        ensure!(seen.insert(attachment.reference.clone()), "附件引用重复");
        ensure!(
            manifest.files.get(&attachment.reference) == Some(&attachment.path),
            "附件索引与 files 不一致"
        );
    }
    let library = crate::backup::manifest::LibraryState {
        videos: manifest.graph.videos,
        books: manifest.graph.books,
        subtitles: manifest.graph.subtitles,
        contexts: manifest.graph.contexts,
        settings: manifest.graph.settings,
    };
    manifest.version = 2;
    Ok(Manifest {
        version: 2,
        id: manifest.id,
        created_at: manifest.created_at,
        data: manifest.data,
        files: manifest.files,
        sources: manifest.sources,
        sidecars: manifest.graph.sidecars,
        origins: manifest.graph.origins,
        library: Some(library),
    })
}

#[derive(Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotHead {
    pub id: String,
    pub parent: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotVault {
    pub id: String,
    pub epoch: u64,
}

/// Phase D1 v4 cloud snapshot domain. It carries the explicit graph and the
/// content-addressed attachment table, instead of denormalizing both back into
/// the legacy manifest.
#[derive(Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotV4 {
    #[serde(rename = "format_version")]
    pub format_version: u32,
    pub head: SnapshotHead,
    pub vault: SnapshotVault,
    pub graph: DomainGraphV3,
    pub records: BTreeMap<String, Vec<crate::data::Row>>,
    pub attachments: BTreeMap<String, crate::backup::attachments::Attachment>,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub sources: BTreeMap<String, String>,
    #[serde(default)]
    pub sidecars: BTreeMap<String, String>,
    #[serde(default)]
    pub origins: BTreeMap<String, crate::video_source::Origin>,
}

#[cfg(test)]
pub fn snapshot_v4(
    manifest: &Manifest,
    attachments: BTreeMap<String, crate::backup::attachments::Attachment>,
) -> SnapshotV4 {
    snapshot_v4_with_context(manifest, attachments, "local", 1, None)
}

pub fn snapshot_v4_with_context(
    manifest: &Manifest,
    attachments: BTreeMap<String, crate::backup::attachments::Attachment>,
    vault_id: &str,
    vault_epoch: u64,
    parent: Option<String>,
) -> SnapshotV4 {
    let graph = upgrade_v2_to_v3(manifest).graph;
    SnapshotV4 {
        format_version: 4,
        head: SnapshotHead {
            id: manifest.id.clone(),
            parent,
            created_at: manifest.created_at.clone(),
        },
        vault: SnapshotVault {
            id: vault_id.to_owned(),
            epoch: vault_epoch,
        },
        graph,
        records: manifest.data.clone(),
        attachments,
        files: manifest.files.clone(),
        sources: manifest.sources.clone(),
        sidecars: manifest.sidecars.clone(),
        origins: manifest.origins.clone(),
    }
}

pub fn downgrade_snapshot_v4(
    snapshot: SnapshotV4,
) -> Result<(
    Manifest,
    BTreeMap<String, crate::backup::attachments::Attachment>,
)> {
    ensure!(snapshot.format_version == 4, "云快照版本不是 4");
    ensure!(
        snapshot.graph.attachments.len() == snapshot.files.len()
            && snapshot.graph.sidecars == snapshot.sidecars
            && snapshot.graph.origins == snapshot.origins
            && snapshot.attachments.keys().eq(snapshot.files.keys()),
        "v4 快照索引不一致"
    );
    let mut references = BTreeSet::new();
    for attachment in &snapshot.graph.attachments {
        ensure!(
            references.insert(attachment.reference.clone()),
            "v4 附件引用重复"
        );
        ensure!(
            snapshot.files.get(&attachment.reference) == Some(&attachment.path),
            "v4 附件索引与 files 不一致"
        );
    }
    let manifest = Manifest {
        version: 2,
        id: snapshot.head.id,
        created_at: snapshot.head.created_at,
        data: snapshot.records,
        files: snapshot.files,
        sources: snapshot.sources,
        sidecars: snapshot.sidecars,
        origins: snapshot.origins,
        library: Some(crate::backup::manifest::LibraryState {
            videos: snapshot.graph.videos,
            books: snapshot.graph.books,
            subtitles: snapshot.graph.subtitles,
            contexts: snapshot.graph.contexts,
            settings: snapshot.graph.settings,
        }),
    };
    Ok((manifest, snapshot.attachments))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_local_v2_and_cloud_shapes() {
        assert_eq!(
            classify(&json!({"version":2,"id":"a","data":{}})),
            WireFormat::LocalManifestV2
        );
        assert_eq!(
            classify(&json!({"version":3,"id":"a","data":{}})),
            WireFormat::LocalManifestV3
        );
        assert_eq!(
            classify(&json!({"format_version":3,"manifest":{}})),
            WireFormat::CloudEnvelopeV3
        );
        assert_eq!(
            classify(&json!({"format_version":4,"head":{},"vault":{}})),
            WireFormat::CloudEnvelopeV4
        );
        assert_eq!(classify(&json!({"version":3})), WireFormat::Unknown);
        assert_eq!(classify(&json!({"version":2})), WireFormat::Unknown);
    }

    #[test]
    fn v2_v3_roundtrip_keeps_attachment_index() {
        let manifest: Manifest = serde_json::from_value(json!({
            "version":2,"id":"a","createdAt":"now","data":{},
            "files":{"media:1":"media/1.mp4"},
            "sidecars":{"media:1":"media/sidecar-0.json"}
        }))
        .unwrap();
        let v3 = upgrade_v2_to_v3(&manifest);
        assert_eq!(v3.graph.attachments.len(), 1);
        let back = downgrade_v3(v3).unwrap();
        assert_eq!(back.files, manifest.files);
        assert_eq!(back.sidecars, manifest.sidecars);
    }

    #[test]
    fn rejects_unsafe_or_duplicate_attachment_paths() {
        let mut manifest: Manifest = serde_json::from_value(json!({
            "version": 2,
            "id": "x",
            "createdAt": "now",
            "data": {},
            "files": {"media:1": "media/1.mp4"},
        }))
        .unwrap();
        assert!(validate_attachment_index(&manifest).is_ok());
        manifest
            .files
            .insert("media:2".into(), "../escape.mp4".into());
        assert!(validate_attachment_index(&manifest).is_err());
        manifest
            .files
            .insert("media:2".into(), "media/1.mp4".into());
        assert!(validate_attachment_index(&manifest).is_err());
    }

    #[test]
    fn v4_snapshot_roundtrip_keeps_graph_and_attachments() {
        let manifest: Manifest = serde_json::from_value(json!({
            "version":2,"id":"a","createdAt":"now","data":{"words":[]},"files":{},
            "library":{"settings":{"last_page":"reader"}}
        }))
        .unwrap();
        let snapshot = snapshot_v4(&manifest, BTreeMap::new());
        assert_eq!(snapshot.format_version, 4);
        assert_eq!(snapshot.graph.settings["last_page"], "reader");
        let (back, attachments) = downgrade_snapshot_v4(snapshot).unwrap();
        assert_eq!(back.id, "a");
        assert!(attachments.is_empty());
        assert_eq!(back.library.unwrap().settings["last_page"], "reader");
    }

    #[test]
    fn v4_rejects_inconsistent_indexes() {
        let manifest: Manifest = serde_json::from_value(json!({
            "version":2,"id":"a","createdAt":"now","data":{},"files":{}
        }))
        .unwrap();
        let mut snapshot = snapshot_v4(&manifest, BTreeMap::new());
        snapshot
            .files
            .insert("media:1".into(), "media/1.mp4".into());
        assert!(downgrade_snapshot_v4(snapshot).is_err());
    }

    #[test]
    fn rejects_unknown_fields() {
        assert!(
            serde_json::from_value::<Manifest>(json!({
                "version":2,"id":"a","createdAt":"now","data":{},
                "future":true
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<ManifestV3>(json!({
                "version":3,"id":"a","createdAt":"now","data":{}, "future":true
            }))
            .is_err()
        );
    }

    #[test]
    fn rejects_unknown_versions() {
        assert!(require_local_manifest(&json!({"version":2,"id":"a","data":{}})).is_ok());
        assert!(require_local_manifest(&json!({"version":3,"id":"a","data":{}})).is_ok());
        assert!(require_local_manifest(&json!({"version":4,"id":"a","data":{}})).is_err());
    }
}
