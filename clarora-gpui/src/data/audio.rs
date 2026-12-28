use super::{Library, Row, column_text, id, now};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{collections::BTreeSet, fs, path::Path, sync::atomic::Ordering};

pub(crate) struct Practice {
    pub id: String,
    pub name: String,
    pub note: String,
    created_at: String,
}

pub(crate) struct AudioRecord {
    pub id: String,
    pub practice_id: String,
    pub name: String,
    pub audio_uri: String,
    pub subtitle_uri: String,
    pub note: String,
    created_at: String,
}

/// Result of importing one folder as one practice group.
pub struct AudioDirectoryImport {
    pub group: String,
    pub name: String,
    pub imported: usize,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

impl Practice {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: column_text(row, 0)?,
            name: column_text(row, 1)?,
            note: column_text(row, 2)?,
            created_at: column_text(row, 3)?,
        })
    }

    pub fn into_row(self) -> Row {
        Row::from_iter([
            ("id".into(), self.id.into()),
            ("name".into(), self.name.into()),
            ("note".into(), self.note.into()),
            ("created_at".into(), self.created_at.into()),
        ])
    }
}

impl AudioRecord {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: column_text(row, 0)?,
            practice_id: column_text(row, 1)?,
            name: column_text(row, 2)?,
            audio_uri: column_text(row, 3)?,
            subtitle_uri: column_text(row, 4)?,
            note: column_text(row, 5)?,
            created_at: column_text(row, 6)?,
        })
    }

    pub fn into_row(self) -> Row {
        Row::from_iter([
            ("id".into(), self.id.into()),
            ("practice_id".into(), self.practice_id.into()),
            ("name".into(), self.name.into()),
            ("audio_uri".into(), self.audio_uri.into()),
            ("subtitle_uri".into(), self.subtitle_uri.into()),
            ("note".into(), self.note.into()),
            ("created_at".into(), self.created_at.into()),
        ])
    }
}

fn ensure_available(db: &Connection, group: &str, name: &str) -> Result<()> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM listening_audios WHERE practice_id=? AND name=?)",
        [group, name],
        |row| row.get(0),
    )?;
    ensure!(!exists, "同组已存在同名音频");
    Ok(())
}

const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "wav", "flac", "ogg", "opus", "wma", "amr", "aif", "aiff", "caf",
    "mp4", "m4v", "mov", "mkv", "webm",
];

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            AUDIO_EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

impl Library {
    pub(crate) fn audio_catalog(&self) -> Result<(Vec<Practice>, Vec<AudioRecord>)> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let mut practices = tx
            .prepare("SELECT id,name,note,created_at FROM listening_practices")?
            .query_map([], Practice::read)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // The library rail is a navigator, not a recency feed: keep practice
        // groups in case-insensitive alphabetical order on every refresh.
        practices.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.created_at.cmp(&right.created_at))
                .then_with(|| left.id.cmp(&right.id))
        });
        let audios = tx.prepare("SELECT id,practice_id,name,audio_uri,subtitle_uri,note,created_at FROM listening_audios")?
            .query_map([], AudioRecord::read)?
            .collect::<rusqlite::Result<_>>()?;
        tx.commit()?;
        Ok((practices, audios))
    }

    pub fn audio_star_ids(&self) -> Result<BTreeSet<String>> {
        let db = self.db()?;
        Ok(db
            .prepare("SELECT audio_id FROM audio_stars")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Toggle a star on one audio record and return its new state.
    pub fn toggle_audio_star(&self, key: &str) -> Result<bool> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: i64 = tx.query_row(
            "SELECT count(*) FROM listening_audios WHERE id=?",
            [key],
            |row| row.get(0),
        )?;
        ensure!(exists == 1, "音频不存在");
        let starred: i64 = tx.query_row(
            "SELECT count(*) FROM audio_stars WHERE audio_id=?",
            [key],
            |row| row.get(0),
        )?;
        let next = starred == 0;
        if next {
            tx.execute(
                "INSERT INTO audio_stars(audio_id,created_at) VALUES (?,?)",
                params![key, now()],
            )?;
        } else {
            tx.execute("DELETE FROM audio_stars WHERE audio_id=?", [key])?;
        }
        tx.commit()?;
        Ok(next)
    }

    /// Add playback seconds to one existing audio. Missing/deleted audio is
    /// ignored so a late media flush cannot resurrect an old row.
    pub fn stat_audio(&self, audio_id: &str, seconds: f64) -> Result<()> {
        if audio_id.is_empty() || !seconds.is_finite() || seconds <= 0. {
            return Ok(());
        }
        let db = self.db()?;
        let exists: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM listening_audios WHERE id=?)",
            [audio_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(());
        }
        db.execute(
            "INSERT INTO audio_stats(audio_id,listen_seconds,updated_at) VALUES(?,?,?)
             ON CONFLICT(audio_id) DO UPDATE SET
               listen_seconds=listen_seconds+excluded.listen_seconds,
               updated_at=excluded.updated_at",
            params![audio_id, seconds, now()],
        )?;
        Ok(())
    }

    pub fn practice(&self, name: &str) -> Result<String> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let key = Self::practice_in(&tx, name)?;
        tx.commit()?;
        Ok(key)
    }

    pub(crate) fn practice_in(tx: &rusqlite::Transaction<'_>, name: &str) -> Result<String> {
        ensure!(!name.trim().is_empty(), "请输入练习组名称");
        let existing = tx
            .query_row(
                "SELECT id FROM listening_practices WHERE lower(name)=lower(?)",
                [name],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(key) = existing {
            return Ok(key);
        }
        let key = id();
        tx.execute(
            "INSERT INTO listening_practices (id,name,created_at) VALUES (?,?,?)",
            params![key, name.trim(), now()],
        )?;
        Ok(key)
    }

    pub fn import_audio(&self, practice: &str, path: &Path) -> Result<()> {
        self.import_audio_record(practice, path).map(|_| ())
    }

    /// Import the files directly inside one folder into a practice group named
    /// after that folder. Callers that need another name use
    /// [`Self::import_audio_directory_named`]. Subdirectories, hidden files and
    /// non-media files are skipped; a same-stem SRT/VTT/TXT sidecar is copied
    /// with each audio.
    pub fn import_audio_directory(&self, directory: &Path) -> Result<AudioDirectoryImport> {
        let name = directory
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .context("无法读取文件夹名称")?;
        self.import_audio_directory_named(directory, name)
    }

    /// Import one folder into the chosen practice group name, creating or
    /// reusing that group by name.
    pub fn import_audio_directory_named(
        &self,
        directory: &Path,
        name: &str,
    ) -> Result<AudioDirectoryImport> {
        self.import_audio_directory_cancellable(directory, name, &crate::process::cancel_token())
    }

    /// Import one folder without continuing to write after the user cancels.
    /// Files already committed remain; the report tells the caller how many.
    pub fn import_audio_directory_cancellable(
        &self,
        directory: &Path,
        name: &str,
        cancel: &crate::process::Cancel,
    ) -> Result<AudioDirectoryImport> {
        self.import_audio_directory_target_cancellable(directory, None, name, cancel)
    }

    /// Import one folder into an existing practice group by ID. Passing `None`
    /// creates or reuses a group by `name`.
    pub fn import_audio_directory_target_cancellable(
        &self,
        directory: &Path,
        group: Option<&str>,
        name: &str,
        cancel: &crate::process::Cancel,
    ) -> Result<AudioDirectoryImport> {
        ensure!(directory.is_dir(), "请选择一个音频文件夹");
        let name = name.trim();
        ensure!(!name.is_empty(), "练习组名称不能为空");
        ensure!(
            group.is_some() || name.chars().count() <= 120,
            "练习组名称需为 1–120 字"
        );
        let name = name.to_string();
        let mut files = vec![];
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if !file_type.is_file() || entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            if is_audio_file(&path) {
                files.push(path);
            }
        }
        files.sort_by_key(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        });
        ensure!(!files.is_empty(), "文件夹里没有可导入的音频");
        if cancel.load(Ordering::SeqCst) {
            return Ok(AudioDirectoryImport {
                group: String::new(),
                name,
                imported: 0,
                errors: vec![],
                cancelled: true,
            });
        }
        let group = if let Some(group) = group {
            ensure!(
                self.db()?.query_row(
                    "SELECT count(*) FROM listening_practices WHERE id=?",
                    [group],
                    |row| row.get::<_, i64>(0),
                )? == 1,
                "目标练习组已不存在，请重新选择"
            );
            group.to_string()
        } else {
            self.practice(&name)?
        };
        let mut imported = 0;
        let mut errors = vec![];
        let mut cancelled = false;
        for path in files {
            if cancel.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            let label = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            match self.import_audio(&group, &path) {
                Ok(()) => imported += 1,
                Err(error) => errors.push(format!("{label}：{error:#}")),
            }
        }
        if cancel.load(Ordering::SeqCst) {
            cancelled = true;
        }
        Ok(AudioDirectoryImport {
            group,
            name,
            imported,
            errors,
            cancelled,
        })
    }

    pub(crate) fn import_audio_record(&self, practice: &str, path: &Path) -> Result<AudioRecord> {
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        ensure_available(&self.db()?, practice, &name)?;
        self.import_audio_resolving(path, |_| Ok((practice.to_owned(), name)))
    }

    /// Copy attachments before locking SQLite. Resolve the destination and
    /// register the audio in one transaction, rolling files back on failure.
    pub(crate) fn import_audio_resolving(
        &self,
        path: &Path,
        resolve: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<(String, String)>,
    ) -> Result<AudioRecord> {
        let mut db = self.db()?;
        let media = self.copy_media(path, "media")?;
        let mut subtitle = None;
        let result = (|| {
            if let Some(path) = ["srt", "vtt", "txt"]
                .iter()
                .map(|ext| path.with_extension(ext))
                .find(|path| path.is_file())
            {
                subtitle = Some(self.copy_media(&path, "media")?);
            }
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (practice_id, name) = resolve(&tx)?;
            ensure_available(&tx, &practice_id, &name)?;
            let audio = AudioRecord {
                id: id(),
                practice_id,
                name,
                audio_uri: media.to_string_lossy().into_owned(),
                subtitle_uri: subtitle
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                note: String::new(),
                created_at: now(),
            };
            tx.execute(
                "INSERT INTO listening_audios (id,practice_id,name,audio_uri,subtitle_uri,created_at) VALUES (?,?,?,?,?,?)",
                params![audio.id, audio.practice_id, audio.name, audio.audio_uri, audio.subtitle_uri, audio.created_at],
            )?;
            tx.commit()?;
            Ok(audio)
        })();
        if result.is_err() {
            let _ = fs::remove_file(media);
            if let Some(path) = subtitle {
                let _ = fs::remove_file(path);
            }
        }
        result
    }

    pub fn rename_practice(&self, key: &str, name: &str) -> Result<()> {
        self.rename("listening_practices", key, name, None)
    }

    /// Legacy practice-group note. The audio UI now edits one note per audio;
    /// this remains for old libraries and backup compatibility.
    pub fn set_practice_note(&self, key: &str, note: &str) -> Result<()> {
        ensure!(note.chars().count() <= 20_000, "组笔记不能超过 20,000 字");
        ensure!(
            self.db()?.execute(
                "UPDATE listening_practices SET note=? WHERE id=?",
                params![note.trim_end(), key],
            )? == 1,
            "练习组已不存在"
        );
        Ok(())
    }

    /// One freeform note per audio. Empty clears the note.
    pub fn set_audio_note(&self, key: &str, note: &str) -> Result<()> {
        ensure!(note.chars().count() <= 20_000, "音频笔记不能超过 20,000 字");
        ensure!(
            self.db()?.execute(
                "UPDATE listening_audios SET note=? WHERE id=?",
                params![note.trim_end(), key],
            )? == 1,
            "音频已不存在"
        );
        Ok(())
    }

    pub fn rename_audio(&self, key: &str, name: &str, group: Option<&str>) -> Result<()> {
        self.rename("listening_audios", key, name, group)
    }

    fn rename(
        &self,
        table: &str,
        key: &str,
        name: &str,
        expected_group: Option<&str>,
    ) -> Result<()> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && name.chars().count() <= 120,
            "名称需为 1–120 字"
        );
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let group: String = if table == "listening_audios" {
            tx.query_row(
                "SELECT practice_id FROM listening_audios WHERE id=?",
                [key],
                |r| r.get(0),
            )
            .context("音频不存在")?
        } else {
            String::new()
        };
        if let Some(expected) = expected_group {
            ensure!(group == expected, "音频已移动，请重新选择音频");
        }
        let duplicate: i64 = if table == "listening_audios" {
            tx.query_row("SELECT count(*) FROM listening_audios WHERE practice_id=? AND lower(trim(name))=lower(?) AND id<>?",[group.as_str(),name,key],|r|r.get(0))?
        } else {
            tx.query_row(
            "SELECT count(*) FROM listening_practices WHERE lower(trim(name))=lower(?) AND id<>?",
            [name, key],
            |r| r.get(0),
        )?
        };
        ensure!(duplicate == 0, "已存在同名条目，请换一个名称");
        ensure!(
            tx.execute(
                &format!("UPDATE {table} SET name=? WHERE id=?"),
                [name, key]
            )? == 1,
            "条目已不存在"
        );
        tx.commit()?;
        Ok(())
    }
    fn validate_targets(
        tx: &rusqlite::Transaction<'_>,
        source: &str,
        ids: &[String],
    ) -> Result<()> {
        ensure!(!ids.is_empty(), "请先选择音频");
        ensure!(
            ids.iter().collect::<BTreeSet<_>>().len() == ids.len(),
            "音频选择重复"
        );
        for key in ids {
            let count: i64 = tx.query_row(
                "SELECT count(*) FROM listening_audios WHERE id=? AND practice_id=?",
                [key.as_str(), source],
                |r| r.get(0),
            )?;
            ensure!(count == 1, "选择的音频或所属组已改变，请重新选择");
        }
        Ok(())
    }
    pub fn move_audio_records(
        &self,
        source: &str,
        destination: &str,
        ids: &[String],
    ) -> Result<()> {
        ensure!(source != destination, "请选择另一个练习组");
        let mut db = self.db()?;
        let tx = db.transaction()?;
        Self::validate_targets(&tx, source, ids)?;
        let exists: i64 = tx.query_row(
            "SELECT count(*) FROM listening_practices WHERE id=?",
            [destination],
            |r| r.get(0),
        )?;
        ensure!(exists == 1, "目标练习组已不存在");
        for key in ids {
            let name: String =
                tx.query_row("SELECT name FROM listening_audios WHERE id=?", [key], |r| {
                    r.get(0)
                })?;
            let duplicate: i64 = tx.query_row("SELECT count(*) FROM listening_audios WHERE practice_id=? AND lower(trim(name))=lower(trim(?))",[destination,name.as_str()],|r|r.get(0))?;
            ensure!(duplicate == 0, "目标组已存在「{name}」，未移动任何音频");
            tx.execute(
                "UPDATE listening_audios SET practice_id=? WHERE id=?",
                [destination, key],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn delete_audio_records(&self, source: &str, ids: &[String]) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        Self::validate_targets(&tx, source, ids)?;
        for key in ids {
            // Keep notes visible on surviving cards cut from this audio; only
            // annotations no live card references are deleted afterwards.
            crate::annotations::transfer_media_annotations_to_cards_tx(
                &tx,
                crate::annotations::AUDIO,
                key,
            )?;
            crate::annotations::delete_target_tx(&tx, crate::annotations::AUDIO, key)?;
            tx.execute("DELETE FROM listening_audios WHERE id=?", [key])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Delete one practice group and its audio records. Media and subtitle
    /// files stay on disk, matching single-audio record removal.
    pub fn delete_practice(&self, key: &str) -> Result<usize> {
        ensure!(!key.is_empty(), "请选择练习组");
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids = tx
            .prepare("SELECT id FROM listening_audios WHERE practice_id=?")?
            .query_map([key], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in &ids {
            crate::annotations::transfer_media_annotations_to_cards_tx(
                &tx,
                crate::annotations::AUDIO,
                id,
            )?;
            crate::annotations::delete_target_tx(&tx, crate::annotations::AUDIO, id)?;
            tx.execute("DELETE FROM audio_stars WHERE audio_id=?", [id])?;
            tx.execute("DELETE FROM audio_stats WHERE audio_id=?", [id])?;
            tx.execute("DELETE FROM listening_audios WHERE id=?", [id])?;
        }
        ensure!(
            tx.execute("DELETE FROM listening_practices WHERE id=?", [key])? == 1,
            "练习组已不存在"
        );
        tx.commit()?;
        Ok(ids.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_sorts_practice_groups_case_insensitively() {
        let root = std::env::temp_dir().join(format!("clarora-audio-sort-{}", id()));
        let lib = Library::open(root.clone()).expect("library");
        for name in ["zebra", "Alpha", "beta"] {
            lib.practice(name).expect("practice");
        }
        let (practices, _) = lib.audio_catalog().expect("catalog");
        let names = practices
            .iter()
            .map(|practice| practice.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Alpha", "beta", "zebra"]);
        let _ = fs::remove_dir_all(root);
    }
}
