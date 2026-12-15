//! Per-video / per-Bilibili-part review stars. Stars live in one local setting
//! so they survive video_model projection rebuilds and do not alter backup
//! formats understood by older clients.
use crate::data::Library;
use crate::video_library::Video;
use anyhow::Result;
use std::collections::HashSet;

pub const SETTING: &str = "video_starred_v1";

fn read(lib: &Library) -> Vec<String> {
    lib.setting(SETTING)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default()
}

pub fn load(lib: &Library) -> HashSet<String> {
    read(lib).into_iter().collect()
}

fn write(lib: &Library, keys: &[String]) -> Result<()> {
    lib.set_setting(SETTING, &serde_json::to_string(keys)?)
}

pub fn video_key(video: &Video) -> String {
    format!("video:{}", video.path.to_string_lossy())
}

pub fn part_key(series: &crate::bilibili::Series, index: usize) -> Option<String> {
    let part = series.parts.get(index)?;
    Some(format!("bili:{}#P{}", series.base, part.number))
}

pub fn is_starred(lib: &Library, key: &str) -> bool {
    read(lib).iter().any(|existing| existing == key)
}

pub fn is_starred_in(keys: &HashSet<String>, key: &str) -> bool {
    keys.contains(key)
}

pub fn toggle(lib: &Library, key: &str) -> Result<bool> {
    let mut keys = read(lib);
    if let Some(index) = keys.iter().position(|existing| existing == key) {
        keys.remove(index);
        write(lib, &keys)?;
        Ok(false)
    } else {
        keys.push(key.to_owned());
        keys.sort();
        keys.dedup();
        write(lib, &keys)?;
        Ok(true)
    }
}

pub fn starred_parts(lib: &Library, series: &crate::bilibili::Series) -> usize {
    let keys = load(lib);
    starred_parts_in(&keys, series)
}

pub fn starred_parts_in(keys: &HashSet<String>, series: &crate::bilibili::Series) -> usize {
    series
        .parts
        .iter()
        .enumerate()
        .filter(|(index, _)| part_key(series, *index).is_some_and(|key| keys.contains(&key)))
        .count()
}

pub fn video_starred(lib: &Library, video: &Video) -> bool {
    let keys = load(lib);
    video_starred_in(&keys, video)
}

pub fn video_starred_in(keys: &HashSet<String>, video: &Video) -> bool {
    if let Some(series) = &video.series {
        return starred_parts_in(keys, series) > 0;
    }
    is_starred_in(keys, &video_key(video))
}
