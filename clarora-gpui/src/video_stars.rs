//! Per-video / per-Bilibili-part review stars. Stars live in one local setting
//! so they survive video_model projection rebuilds and do not alter backup
//! formats understood by older clients.
use crate::data::Library;
use crate::video_library::Video;
use anyhow::Result;

pub const SETTING: &str = "video_starred_v1";

fn read(lib: &Library) -> Vec<String> {
    lib.setting(SETTING)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default()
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
    let keys = read(lib);
    series
        .parts
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            part_key(series, *index).is_some_and(|key| keys.iter().any(|value| value == &key))
        })
        .count()
}

pub fn video_starred(lib: &Library, video: &Video) -> bool {
    if let Some(series) = &video.series {
        return starred_parts(lib, series) > 0;
    }
    is_starred(lib, &video_key(video))
}
