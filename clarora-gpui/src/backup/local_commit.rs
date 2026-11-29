//! Durable local file commit protocol (Phase C1).
//!
//! File intents are journaled before any target is touched. A SQLite marker in
//! `local_commit_markers` is written in the same transaction as the caller's
//! SQL changes; it is the authority for recovery. Startup recovery rolls an
//! unfinished journal back, or finishes cleanup when the marker exists.
use anyhow::{Context, Result, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
};

const JOURNAL_DIR: &str = ".local-commit";
const JOURNAL: &str = "journal.json";
const LOCK: &str = ".local-commit.lock";
const UNDO: &str = "undo";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Create,
    Replace,
    Remove,
    /// Target already exists from staging; publish verifies it and rollback
    /// removes it on SQL failure.
    Adopt,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileChange {
    pub kind: Kind,
    /// Target path relative to the library root.
    pub target: PathBuf,
    /// Staged source path relative to the library root (Create/Replace only).
    #[serde(default)]
    pub staged: Option<PathBuf>,
    /// Whether the target existed before publishing. Filled by `commit`.
    #[serde(default)]
    pub had_target: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Journal {
    pub id: String,
    pub changes: Vec<FileChange>,
}

fn operation_dir(root: &Path, id: &str) -> PathBuf {
    root.join(JOURNAL_DIR).join(id)
}

fn relative(root: &Path, path: &Path) -> Result<PathBuf> {
    ensure!(!path.as_os_str().is_empty(), "提交路径为空");
    let relative = if path.is_absolute() {
        path.strip_prefix(root)
            .map(Path::to_path_buf)
            .with_context(|| format!("提交路径无效：{}", path.display()))?
    } else {
        path.to_path_buf()
    };
    ensure!(
        relative
            .components()
            .all(|component| { matches!(component, Component::Normal(_) | Component::CurDir) }),
        "提交路径包含 .. 或根组件：{}",
        relative.display()
    );
    let normalized: PathBuf = relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(value) => Some(value),
            _ => None,
        })
        .collect();
    ensure!(!normalized.as_os_str().is_empty(), "提交路径为空");
    ensure!(
        normalized != Path::new("clarora.db")
            && !normalized.starts_with(JOURNAL_DIR)
            && !normalized.to_string_lossy().starts_with("clarora.db-"),
        "提交路径指向资料库内部文件"
    );
    Ok(normalized)
}

fn absolute(root: &Path, path: &Path) -> PathBuf {
    root.join(path)
}

fn write_journal(dir: &Path, journal: &Journal) -> Result<()> {
    fs::create_dir_all(dir)?;
    let temporary = dir.join(format!("{JOURNAL}.tmp"));
    {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(&serde_json::to_vec(journal)?)?;
        file.sync_all()?;
    }
    fs::rename(&temporary, dir.join(JOURNAL))?;
    if let Ok(parent) = fs::File::open(dir) {
        let _ = parent.sync_all();
    }
    Ok(())
}

fn read_journal(dir: &Path) -> Result<Option<Journal>> {
    match fs::read(dir.join(JOURNAL)) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).context("本地提交 journal 损坏")?,
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn undo_path(dir: &Path, index: usize) -> PathBuf {
    dir.join(UNDO).join(index.to_string())
}

fn lock(root: &Path) -> Result<fs::File> {
    fs::create_dir_all(root.join(JOURNAL_DIR))?;
    let file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(root.join(JOURNAL_DIR).join(LOCK))?;
    file.try_lock_exclusive()
        .context("LOCAL_COMMIT_BUSY：另一个本地提交正在进行")?;
    Ok(file)
}

fn publish(root: &Path, dir: &Path, change: &FileChange, index: usize) -> Result<()> {
    let target = absolute(root, &change.target);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    match change.kind {
        Kind::Create => {
            ensure!(!target.exists(), "创建目标已存在：{}", target.display());
            let staged = change
                .staged
                .as_ref()
                .map(|path| absolute(root, path))
                .context("staged path missing")?;
            ensure!(
                staged.is_file(),
                "staged file missing: {}",
                staged.display()
            );
            fs::rename(&staged, &target)?;
        }
        Kind::Replace => {
            ensure!(target.exists(), "替换目标不存在：{}", target.display());
            let staged = change
                .staged
                .as_ref()
                .map(|path| absolute(root, path))
                .context("staged path missing")?;
            ensure!(
                staged.is_file(),
                "staged file missing: {}",
                staged.display()
            );
            fs::create_dir_all(dir.join(UNDO))?;
            fs::rename(&target, undo_path(dir, index))?;
            fs::rename(&staged, &target)?;
        }
        Kind::Remove => {
            if target.exists() {
                fs::create_dir_all(dir.join(UNDO))?;
                fs::rename(&target, undo_path(dir, index))?;
            }
        }
        Kind::Adopt => ensure!(
            target.exists(),
            "adopt target missing: {}",
            target.display()
        ),
    }
    if let Some(parent) = target.parent()
        && let Ok(handle) = fs::File::open(parent)
    {
        let _ = handle.sync_all();
    }
    Ok(())
}

fn rollback(root: &Path, dir: &Path, journal: &Journal) -> Result<()> {
    for (index, change) in journal.changes.iter().enumerate().rev() {
        let target = absolute(root, &change.target);
        match change.kind {
            Kind::Create => {
                // A failed Create may still see a pre-existing target; only a
                // missing staged file proves that this operation published it.
                let published = change
                    .staged
                    .as_ref()
                    .is_some_and(|staged| !absolute(root, staged).exists());
                if published && target.exists() && !change.had_target {
                    let _ = fs::remove_file(&target);
                }
            }
            Kind::Replace => {
                let undo = undo_path(dir, index);
                if undo.exists() {
                    if target.exists() {
                        let _ = fs::remove_file(&target);
                    }
                    fs::rename(&undo, &target)?;
                } else if !change.had_target {
                    let _ = fs::remove_file(&target);
                }
            }
            Kind::Remove => {
                let undo = undo_path(dir, index);
                if undo.exists() {
                    if target.exists() {
                        let _ = fs::remove_file(&target);
                    }
                    fs::rename(&undo, &target)?;
                }
            }
            Kind::Adopt => {
                let _ = fs::remove_file(&target);
            }
        }
        if let Some(staged) = &change.staged {
            let _ = fs::remove_file(absolute(root, staged));
        }
    }
    Ok(())
}

fn cleanup(root: &Path, dir: &Path, journal: &Journal) -> Result<()> {
    for (index, change) in journal.changes.iter().enumerate() {
        if let Some(staged) = &change.staged {
            let _ = fs::remove_file(absolute(root, staged));
        }
        let _ = fs::remove_file(undo_path(dir, index));
    }
    let _ = fs::remove_dir_all(dir);
    Ok(())
}

fn marker_exists(root: &Path, id: &str) -> Result<bool> {
    let db = rusqlite::Connection::open(root.join("clarora.db"))?;
    db.busy_timeout(std::time::Duration::from_secs(10))?;
    let table: i64 = db.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='local_commit_markers'",
        [],
        |row| row.get(0),
    )?;
    if table == 0 {
        return Ok(false);
    }
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM local_commit_markers WHERE operation_id=?)",
        [id],
        |row| row.get(0),
    )?)
}

fn delete_marker(root: &Path, id: &str) -> Result<()> {
    let db = rusqlite::Connection::open(root.join("clarora.db"))?;
    db.busy_timeout(std::time::Duration::from_secs(10))?;
    db.execute(
        "DELETE FROM local_commit_markers WHERE operation_id=?",
        [id],
    )?;
    Ok(())
}

/// Execute a local commit. The SQL closure receives the same transaction that
/// records the durable marker; it must not commit itself.
pub fn commit(
    root: &Path,
    mut changes: Vec<FileChange>,
    sql: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<()>,
) -> Result<()> {
    let _guard = lock(root)?;
    ensure!(!changes.is_empty(), "本地提交没有变更");
    let mut seen = std::collections::BTreeSet::new();
    for change in &mut changes {
        let target = relative(root, &change.target)?;
        ensure!(
            seen.insert(target.clone()),
            "本地提交目标重复：{}",
            target.display()
        );
        change.target = target;
        if let Some(staged) = &change.staged {
            change.staged = Some(relative(root, staged)?);
        }
        change.had_target = if change.kind == Kind::Adopt {
            false
        } else {
            absolute(root, &change.target).exists()
        };
    }
    let id = crate::data::id();
    let dir = operation_dir(root, &id);
    let journal = Journal {
        id: id.clone(),
        changes,
    };
    write_journal(&dir, &journal)?;
    for (index, change) in journal.changes.iter().enumerate() {
        if let Err(error) = publish(root, &dir, change, index) {
            if let Err(rollback_error) = rollback(root, &dir, &journal) {
                return Err(error.context(format!(
                    "发布失败且回滚失败，保留 journal：{rollback_error:#}"
                )));
            }
            let _ = fs::remove_dir_all(&dir);
            return Err(error);
        }
    }
    let committed = (|| -> Result<()> {
        let db = rusqlite::Connection::open(root.join("clarora.db"))?;
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")?;
        let tx =
            rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO local_commit_markers(operation_id, created_ms) VALUES(?,?)",
            rusqlite::params![journal.id, crate::focus_timer::now_ms()],
        )?;
        sql(&tx)?;
        tx.commit()?;
        Ok(())
    })();
    if let Err(error) = committed {
        if let Err(rollback_error) = rollback(root, &dir, &journal) {
            return Err(error.context(format!(
                "本地提交失败且回滚失败，保留 journal：{rollback_error:#}"
            )));
        }
        let _ = fs::remove_dir_all(&dir);
        return Err(error);
    }
    // DB is committed: failures here leave the marker/journal for startup cleanup.
    let _ = cleanup(root, &dir, &journal);
    let _ = delete_marker(root, &journal.id);
    Ok(())
}

/// Run a SQL-only local commit with the same durable marker protocol. File
/// publication is handled by callers that have no files to publish.
pub fn commit_db(
    root: &Path,
    cancel: Option<&crate::process::Cancel>,
    sql: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<()>,
) -> Result<()> {
    let _guard = lock(root)?;
    let id = crate::data::id();
    let dir = operation_dir(root, &id);
    let journal = Journal {
        id: id.clone(),
        changes: Vec::new(),
    };
    write_journal(&dir, &journal)?;
    let committed = (|| -> Result<()> {
        let db = rusqlite::Connection::open(root.join("clarora.db"))?;
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")?;
        db.busy_timeout(std::time::Duration::from_millis(50))?;
        let waiting = std::time::Instant::now();
        let tx = loop {
            if cancel.is_some_and(|cancel| cancel.load(std::sync::atomic::Ordering::SeqCst)) {
                anyhow::bail!("已取消");
            }
            match rusqlite::Transaction::new_unchecked(
                &db,
                rusqlite::TransactionBehavior::Immediate,
            ) {
                Ok(tx) => break tx,
                Err(error)
                    if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)
                        && waiting.elapsed() < std::time::Duration::from_secs(10) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(error) => return Err(error.into()),
            }
        };
        tx.busy_timeout(std::time::Duration::from_secs(10))?;
        tx.execute(
            "INSERT INTO local_commit_markers(operation_id, created_ms) VALUES(?,?)",
            rusqlite::params![journal.id, crate::focus_timer::now_ms()],
        )?;
        sql(&tx)?;
        tx.commit()?;
        Ok(())
    })();
    if let Err(error) = committed {
        let _ = fs::remove_dir_all(&dir);
        return Err(error);
    }
    let _ = cleanup(root, &dir, &journal);
    let _ = delete_marker(root, &journal.id);
    Ok(())
}

pub fn recover(root: &Path) -> Result<usize> {
    let dir = root.join(JOURNAL_DIR);
    if !dir.exists() {
        return Ok(0);
    }
    let _guard = lock(root)?;
    let mut recovered = 0;
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let operation = entry.path();
        let Some(journal) = read_journal(&operation)? else {
            continue;
        };
        if marker_exists(root, &journal.id)? {
            cleanup(root, &operation, &journal)?;
            delete_marker(root, &journal.id)?;
        } else {
            rollback(root, &operation, &journal)?;
            fs::remove_dir_all(&operation)?;
        }
        recovered += 1;
    }
    Ok(recovered)
}

/// True when an unfinished operation directory exists.
pub fn has_pending(root: &Path) -> bool {
    let Ok(entries) = root.join(JOURNAL_DIR).read_dir() else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry.file_type().is_ok_and(|kind| kind.is_dir()) && entry.path().join(JOURNAL).exists()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("clarora-local-commit-{}", crate::data::id()));
        fs::create_dir_all(&root).unwrap();
        crate::data::Library::open(root.clone()).unwrap();
        root
    }

    fn staged(root: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = root.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn commit_publishes_and_cleans_journal() {
        let root = root();
        staged(&root, "new.tmp", b"new");
        commit(
            &root,
            vec![FileChange {
                kind: Kind::Create,
                target: PathBuf::from("media/new.mp4"),
                staged: Some(PathBuf::from("new.tmp")),
                had_target: false,
            }],
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read(root.join("media/new.mp4")).unwrap(), b"new");
        assert!(!has_pending(&root));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn sql_failure_rolls_back_replace_and_remove() {
        let root = root();
        fs::create_dir_all(root.join("media")).unwrap();
        fs::write(root.join("media/keep.mp4"), b"old").unwrap();
        fs::write(root.join("media/remove.mp4"), b"remove").unwrap();
        staged(&root, "replacement.tmp", b"replacement");
        let result = commit(
            &root,
            vec![
                FileChange {
                    kind: Kind::Replace,
                    target: PathBuf::from("media/keep.mp4"),
                    staged: Some(PathBuf::from("replacement.tmp")),
                    had_target: true,
                },
                FileChange {
                    kind: Kind::Remove,
                    target: PathBuf::from("media/remove.mp4"),
                    staged: None,
                    had_target: true,
                },
            ],
            |_| anyhow::bail!("sql failed"),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(root.join("media/keep.mp4")).unwrap(), b"old");
        assert_eq!(fs::read(root.join("media/remove.mp4")).unwrap(), b"remove");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn recovery_rolls_back_unfinished_journal() {
        let root = root();
        fs::create_dir_all(root.join("media")).unwrap();
        fs::write(root.join("media/old.mp4"), b"old").unwrap();
        let id = "crash-test";
        let dir = operation_dir(&root, id);
        fs::create_dir_all(dir.join(UNDO)).unwrap();
        let journal = Journal {
            id: id.into(),
            changes: vec![FileChange {
                kind: Kind::Replace,
                target: PathBuf::from("media/old.mp4"),
                staged: None,
                had_target: true,
            }],
        };
        write_journal(&dir, &journal).unwrap();
        fs::rename(root.join("media/old.mp4"), undo_path(&dir, 0)).unwrap();
        fs::write(root.join("media/old.mp4"), b"new").unwrap();
        recover(&root).unwrap();
        assert_eq!(fs::read(root.join("media/old.mp4")).unwrap(), b"old");
        assert!(!dir.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn adopt_keeps_file_on_success_and_removes_on_sql_failure() {
        let root = root();
        fs::create_dir_all(root.join("media")).unwrap();
        fs::write(root.join("media/adopted.mp4"), b"data").unwrap();
        let adopt = || {
            vec![FileChange {
                kind: Kind::Adopt,
                target: PathBuf::from("media/adopted.mp4"),
                staged: None,
                had_target: false,
            }]
        };
        commit(&root, adopt(), |_| Ok(())).unwrap();
        assert!(root.join("media/adopted.mp4").is_file());
        assert!(commit(&root, adopt(), |_| anyhow::bail!("sql failed")).is_err());
        assert!(!root.join("media/adopted.mp4").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_create_preserves_existing_target() {
        let root = root();
        fs::create_dir_all(root.join("media")).unwrap();
        fs::write(root.join("media/existing.mp4"), b"existing").unwrap();
        staged(&root, "staged.tmp", b"staged");
        let result = commit(
            &root,
            vec![FileChange {
                kind: Kind::Create,
                target: PathBuf::from("media/existing.mp4"),
                staged: Some(PathBuf::from("staged.tmp")),
                had_target: false,
            }],
            |_| Ok(()),
        );
        assert!(result.is_err());
        assert_eq!(
            fs::read(root.join("media/existing.mp4")).unwrap(),
            b"existing"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn committed_marker_finishes_cleanup_instead_of_rolling_back() {
        let root = root();
        fs::create_dir_all(root.join("media")).unwrap();
        fs::write(root.join("media/target.mp4"), b"committed").unwrap();
        let id = "committed-test";
        let dir = operation_dir(&root, id);
        fs::create_dir_all(dir.join(UNDO)).unwrap();
        let journal = Journal {
            id: id.into(),
            changes: vec![FileChange {
                kind: Kind::Replace,
                target: PathBuf::from("media/target.mp4"),
                staged: None,
                had_target: true,
            }],
        };
        write_journal(&dir, &journal).unwrap();
        let db = rusqlite::Connection::open(root.join("clarora.db")).unwrap();
        db.execute(
            "CREATE TABLE IF NOT EXISTS local_commit_markers (operation_id TEXT PRIMARY KEY, created_ms INTEGER NOT NULL)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO local_commit_markers(operation_id, created_ms) VALUES(?,0)",
            [id],
        )
        .unwrap();
        recover(&root).unwrap();
        assert_eq!(
            fs::read(root.join("media/target.mp4")).unwrap(),
            b"committed"
        );
        assert!(!dir.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn path_escape_and_duplicate_targets_are_rejected() {
        let root = root();
        assert!(
            commit(
                &root,
                vec![FileChange {
                    kind: Kind::Create,
                    target: PathBuf::from("../escape"),
                    staged: None,
                    had_target: false,
                }],
                |_| Ok(()),
            )
            .is_err()
        );
        assert!(
            commit(
                &root,
                vec![
                    FileChange {
                        kind: Kind::Create,
                        target: PathBuf::from("media/a"),
                        staged: None,
                        had_target: false,
                    },
                    FileChange {
                        kind: Kind::Create,
                        target: PathBuf::from("media/a"),
                        staged: None,
                        had_target: false,
                    },
                ],
                |_| Ok(()),
            )
            .is_err()
        );
        let _ = fs::remove_dir_all(root);
    }
}
