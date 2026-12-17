//! Optional OS credential storage. Ordinary mode reads/writes only the local SQLite database.
use crate::data::Library;
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, params};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};
const MODE: &str = "credential_secure_mode";
type CacheKey = (PathBuf, String);

fn cache() -> &'static Mutex<BTreeMap<CacheKey, String>> {
    static CACHE: OnceLock<Mutex<BTreeMap<CacheKey, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn cache_key(lib: &Library, name: &str) -> CacheKey {
    (lib.root.clone(), name.to_owned())
}

fn clear_cache(cache: &mut BTreeMap<CacheKey, String>, lib: &Library) {
    cache.retain(|(root, _), _| root != &lib.root);
}
pub fn secure_mode(lib: &Library) -> Result<bool> {
    Ok(lib.setting(MODE)? == "true")
}
fn keychain(
    lib: &Library,
    name: &str,
    cache: &mut BTreeMap<CacheKey, String>,
) -> Result<Option<String>> {
    let key = cache_key(lib, name);
    if let Some(v) = cache.get(&key) {
        return Ok(Some(v.clone()));
    }
    match keyring::Entry::new("Clarora-GPUI", name)?.get_password() {
        Ok(v) => {
            cache.insert(key, v.clone());
            Ok(Some(v))
        }
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn local(lib: &Library, name: &str) -> Result<Option<String>> {
    Ok(lib
        .db()?
        .query_row(
            "SELECT value FROM local_credentials WHERE name=?",
            [name],
            |r| r.get(0),
        )
        .optional()?)
}
pub fn get(lib: &Library, name: &str) -> Result<String> {
    let mut cache = cache().lock().unwrap_or_else(|e| e.into_inner());
    if secure_mode(lib)? {
        return Ok(keychain(lib, name, &mut cache)?.unwrap_or_default());
    }
    local(lib, name)?.ok_or_else(|| {
        anyhow::anyhow!("本机尚未保存密钥。请在设置中重新输入并保存，或主动导入旧钥匙串密钥")
    })
}
pub fn get_optional(lib: &Library, name: &str) -> Result<String> {
    let mut cache = cache().lock().unwrap_or_else(|e| e.into_inner());
    if secure_mode(lib)? {
        return Ok(keychain(lib, name, &mut cache)?.unwrap_or_default());
    }
    Ok(local(lib, name)?.unwrap_or_default())
}
/// Best-effort removal of one credential. Deleting a missing keychain entry is
/// not an error: profile cleanup must stay idempotent.
pub fn delete(lib: &Library, name: &str) -> Result<()> {
    let mut cache = cache().lock().unwrap_or_else(|e| e.into_inner());
    if secure_mode(lib)? {
        if let Ok(entry) = keyring::Entry::new("Clarora-GPUI", name) {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(error) => return Err(error.into()),
            }
        }
        cache.remove(&cache_key(lib, name));
        return Ok(());
    }
    lib.db()?
        .execute("DELETE FROM local_credentials WHERE name=?", [name])?;
    cache.remove(&cache_key(lib, name));
    Ok(())
}
/// Prepare secrets in the OS keychain before a settings transaction.
pub fn store_secure_keys(lib: &Library, entries: &[(String, String)]) -> Result<()> {
    let mut cache = cache().lock().unwrap_or_else(|e| e.into_inner());
    for (name, value) in entries {
        keyring::Entry::new("Clarora-GPUI", name)?.set_password(value)?;
        cache.insert(cache_key(lib, name), value.clone());
    }
    Ok(())
}

/// Store keys in an existing ordinary-mode transaction so the config reference
/// and scheme list become visible together.
pub fn store_sqlite_keys(
    tx: &rusqlite::Transaction<'_>,
    entries: &[(String, String)],
) -> Result<()> {
    for (name, value) in entries {
        tx.execute(
            "INSERT INTO local_credentials(name,value)VALUES(?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
            params![name, value],
        )?;
    }
    Ok(())
}

/// Store credential values and several profile/settings rows in one commit.
pub fn store_config_with_settings(
    lib: &Library,
    setting: &str,
    json: &str,
    entries: &[(String, String)],
    extra: &[(&str, String)],
) -> Result<()> {
    let mut cache = cache().lock().unwrap_or_else(|e| e.into_inner());
    if secure_mode(lib)? {
        // Snapshot the previous keychain values first: a reused credential ID
        // (blank secret, or token-only edit) must be restored if the metadata
        // transaction fails.
        let mut previous: Vec<(String, Option<String>)> = Vec::with_capacity(entries.len());
        for (name, _) in entries {
            let entry = keyring::Entry::new("Clarora-GPUI", name)?;
            match entry.get_password() {
                Ok(value) => previous.push((name.clone(), Some(value))),
                Err(keyring::Error::NoEntry) => previous.push((name.clone(), None)),
                // An unreadable snapshot cannot be rolled back safely. Abort
                // before touching a key that the old config may still need.
                Err(error) => return Err(error.into()),
            }
        }
        if previous.iter().any(|(_, value)| value.is_some()) {
            anyhow::bail!("凭证更新必须使用新的凭证 ID，拒绝覆盖已有系统凭证");
        }
        let result = (|| -> Result<()> {
            for (name, value) in entries {
                keyring::Entry::new("Clarora-GPUI", name)?.set_password(value)?;
            }
            let mut values: Vec<(&str, &str)> = Vec::with_capacity(extra.len() + 1);
            values.push((setting, json));
            values.extend(extra.iter().map(|(key, value)| (*key, value.as_str())));
            lib.set_settings(&values)
        })();
        if result.is_err() {
            for (name, old) in previous {
                if let Ok(entry) = keyring::Entry::new("Clarora-GPUI", &name) {
                    match old {
                        Some(value) => {
                            let _ = entry.set_password(&value);
                        }
                        None => {
                            let _ = entry.delete_credential();
                        }
                    }
                }
            }
        } else {
            for (name, value) in entries {
                cache.insert(cache_key(lib, name), value.clone());
            }
        }
        return result;
    }
    let mut db = lib.db()?;
    let tx = db.transaction()?;
    for (name, value) in entries {
        tx.execute(
            "INSERT INTO local_credentials(name,value)VALUES(?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
            params![name, value],
        )?;
    }
    for (key, value) in
        std::iter::once((setting, json)).chain(extra.iter().map(|(k, v)| (*k, v.as_str())))
    {
        tx.execute(
            "INSERT INTO app_settings(key,value)VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
    }
    tx.commit()?;
    for (name, _) in entries {
        cache.remove(&cache_key(lib, name));
    }
    Ok(())
}

/// Store new credential names and their config reference atomically in ordinary mode.
pub fn store_config(
    lib: &Library,
    setting: &str,
    json: &str,
    entries: &[(String, String)],
) -> Result<()> {
    store_config_with_settings(lib, setting, json, entries, &[])
}

pub fn set_secure_mode(lib: &Library, enabled: bool) -> Result<()> {
    // Share the session lock so a rotating ChatGPT refresh cannot change storage
    // mode between resolving its key and durably saving the replacement token.
    let _sessions = crate::chatgpt::storage_mode_guard(lib)?;
    let mut cache = cache().lock().unwrap_or_else(|e| e.into_inner());
    if enabled == secure_mode(lib)? {
        return Ok(());
    }
    clear_cache(&mut cache, lib);
    if !enabled {
        return lib.set_setting(MODE, "false");
    }
    let entries: Vec<(String, String)> = {
        let db = lib.db()?;
        let mut q = db.prepare("SELECT name,value FROM local_credentials")?;
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    // Preserve SQLite and the old mode if any OS write fails. Partial copies are harmless.
    for (name, value) in &entries {
        keyring::Entry::new("Clarora-GPUI", name)?.set_password(value)?;
    }
    let mut db = lib.db()?;
    let tx = db.transaction()?;
    tx.execute("DELETE FROM local_credentials", [])?;
    tx.execute("INSERT INTO app_settings(key,value)VALUES(?,'true') ON CONFLICT(key) DO UPDATE SET value='true'",[MODE])?;
    tx.commit()?;
    Ok(())
}
fn referenced(lib: &Library) -> Result<Vec<String>> {
    let mut names = vec![];
    let chatgpt = lib.setting("chatgpt_vault_ref")?;
    if !chatgpt.is_empty() {
        names.push(chatgpt);
    }
    let raw = lib.setting("ai_config")?;
    if !raw.is_empty() {
        let c: serde_json::Value = serde_json::from_str(&raw)?;
        if let Some(id) = c["credential_id"].as_str().filter(|s| !s.is_empty()) {
            let roles: &[&str] = match c["shared_key_source"].as_str() {
                Some("chat") => &["chat"],
                Some("asr") => &["asr"],
                _ => &["chat", "asr"],
            };
            for role in roles {
                names.push(format!("{role}-{id}"));
            }
        }
        if let Some(id) = c["asr_credential_id"].as_str().filter(|s| !s.is_empty()) {
            names.push(format!("asr-{id}"));
        }
    }
    let raw = lib.setting("storage_config")?;
    if !raw.is_empty() {
        let c: serde_json::Value = serde_json::from_str(&raw)?;
        if let Some(id) = c["credential_id"].as_str().filter(|s| !s.is_empty()) {
            names.push(format!("storage-{id}"));
            names.push(format!("token-{id}"));
        }
    }
    // Inactive storage profiles keep their own credentials so switching does not
    // require retyping keys; migrate and check every referenced profile.
    let raw = lib.setting("storage_profiles")?;
    if !raw.is_empty() {
        let profiles: serde_json::Value = serde_json::from_str(&raw)?;
        for profile in profiles.as_array().into_iter().flatten() {
            if let Some(id) = profile["config"]["credential_id"]
                .as_str()
                .filter(|s| !s.is_empty())
            {
                for name in [format!("storage-{id}"), format!("token-{id}")] {
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
        }
    }
    Ok(names)
}
pub fn needs_legacy_import(lib: &Library) -> Result<bool> {
    if secure_mode(lib)? {
        return Ok(false);
    }
    for name in referenced(lib)? {
        if !name.starts_with("token-") && local(lib, &name)?.is_none() {
            return Ok(true);
        }
    }
    Ok(false)
}
/// Explicit user action only: never called by startup, playback, or ordinary credential reads.
pub fn import_legacy(lib: &Library) -> Result<usize> {
    let mut cache = cache().lock().unwrap_or_else(|e| e.into_inner());
    ensure!(!secure_mode(lib)?, "请先关闭密钥安全模式");
    let mut entries = vec![];
    let mut found = 0;
    for name in referenced(lib)? {
        if local(lib, &name)?.is_some() {
            continue;
        }
        let value = keychain(lib, &name, &mut cache)?;
        if value.is_some() {
            found += 1;
        }
        entries.push((name, value.unwrap_or_default()));
    }
    ensure!(
        found > 0,
        "没有找到需要导入的旧钥匙串密钥，可重新输入密钥保存"
    );
    let mut db = lib.db()?;
    let tx = db.transaction()?;
    for (name, value) in entries {
        tx.execute(
            "INSERT INTO local_credentials(name,value)VALUES(?,?) ON CONFLICT(name) DO NOTHING",
            params![name, value],
        )?;
    }
    tx.commit()?;
    Ok(found)
}
