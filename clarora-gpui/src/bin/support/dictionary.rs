//! Dictionary import/lookup acceptance: a real synthetic MDict 2.0 fixture,
//! optional real-dictionary smoke check via CLARORA_DICTIONARY_TEST_DIR.
use anyhow::{Result, ensure};
use clarora_gpui::data::Library;
use clarora_gpui::dictionary;
use flate2::{Compression, write::ZlibEncoder};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

fn adler32(bytes: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for byte in bytes {
        a = (a + *byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn compress_block(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    let compressed = encoder.finish()?;
    let mut block = Vec::with_capacity(8 + compressed.len());
    block.extend_from_slice(&2u32.to_le_bytes());
    block.extend_from_slice(&adler32(data).to_be_bytes());
    block.extend_from_slice(&compressed);
    Ok(block)
}

fn zlib(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

fn write_mdict(
    path: &Path,
    entries: &[(String, Vec<u8>)],
    utf16_keys: bool,
    title: &str,
) -> Result<()> {
    let encoding = if utf16_keys { "UTF-16" } else { "UTF-8" };
    let header = format!(
        r#"<Dictionary GeneratedByEngineVersion="2.0" RequiredEngineVersion="2.0" Format="Html" KeyCaseSensitive="No" StripKey="Yes" Encrypted="0" Encoding="{encoding}" Title="{title}"/>"#
    );
    let mut header_bytes = Vec::new();
    for unit in header.encode_utf16() {
        header_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    header_bytes.extend_from_slice(&[0, 0]);
    let mut output = Vec::new();
    output.extend_from_slice(&(header_bytes.len() as u32).to_be_bytes());
    output.extend_from_slice(&header_bytes);
    output.extend_from_slice(&adler32(&header_bytes).to_le_bytes());

    let mut key_block = Vec::new();
    let mut record_block = Vec::new();
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then(a.0.cmp(&b.0))
    });
    for (key, record) in &sorted {
        let offset = record_block.len() as u64;
        key_block.extend_from_slice(&offset.to_be_bytes());
        if utf16_keys {
            for unit in key.encode_utf16() {
                key_block.extend_from_slice(&unit.to_le_bytes());
            }
            key_block.extend_from_slice(&[0, 0]);
        } else {
            key_block.extend_from_slice(key.as_bytes());
            key_block.push(0);
        }
        record_block.extend_from_slice(record);
    }
    let compressed_keys = compress_block(&key_block)?;
    let compressed_records = compress_block(&record_block)?;

    let first_key = sorted.first().map(|(key, _)| key.as_str()).unwrap_or("");
    let last_key = sorted.last().map(|(key, _)| key.as_str()).unwrap_or("");
    let mut info = Vec::new();
    info.extend_from_slice(&(sorted.len() as u64).to_be_bytes());
    if utf16_keys {
        let head: Vec<u16> = first_key.encode_utf16().collect();
        info.extend_from_slice(&(head.len() as u16).to_be_bytes());
        for unit in &head {
            info.extend_from_slice(&unit.to_le_bytes());
        }
        info.extend_from_slice(&[0, 0]);
        let tail: Vec<u16> = last_key.encode_utf16().collect();
        info.extend_from_slice(&(tail.len() as u16).to_be_bytes());
        for unit in &tail {
            info.extend_from_slice(&unit.to_le_bytes());
        }
        info.extend_from_slice(&[0, 0]);
    } else {
        info.extend_from_slice(&(first_key.len() as u16).to_be_bytes());
        info.extend_from_slice(first_key.as_bytes());
        info.push(0);
        info.extend_from_slice(&(last_key.len() as u16).to_be_bytes());
        info.extend_from_slice(last_key.as_bytes());
        info.push(0);
    }
    info.extend_from_slice(&(compressed_keys.len() as u64).to_be_bytes());
    info.extend_from_slice(&(key_block.len() as u64).to_be_bytes());
    let mut key_info_block = Vec::new();
    key_info_block.extend_from_slice(&2u32.to_le_bytes());
    key_info_block.extend_from_slice(&adler32(&info).to_be_bytes());
    key_info_block.extend_from_slice(&zlib(&info)?);

    let mut meta = Vec::new();
    meta.extend_from_slice(&1u64.to_be_bytes());
    meta.extend_from_slice(&(sorted.len() as u64).to_be_bytes());
    meta.extend_from_slice(&(info.len() as u64).to_be_bytes());
    meta.extend_from_slice(&(key_info_block.len() as u64).to_be_bytes());
    meta.extend_from_slice(&(compressed_keys.len() as u64).to_be_bytes());
    output.extend_from_slice(&meta);
    output.extend_from_slice(&adler32(&meta).to_be_bytes());
    output.extend_from_slice(&key_info_block);
    output.extend_from_slice(&compressed_keys);
    output.extend_from_slice(&1u64.to_be_bytes());
    output.extend_from_slice(&(sorted.len() as u64).to_be_bytes());
    output.extend_from_slice(&16u64.to_be_bytes());
    output.extend_from_slice(&(compressed_records.len() as u64).to_be_bytes());
    output.extend_from_slice(&(compressed_records.len() as u64).to_be_bytes());
    output.extend_from_slice(&(record_block.len() as u64).to_be_bytes());
    output.extend_from_slice(&compressed_records);
    fs::write(path, output)?;
    Ok(())
}

pub fn write_fixture_directory(directory: &Path) -> Result<()> {
    fs::create_dir_all(directory)?;
    let make_png = || -> Result<Vec<u8>> {
        let image = image::RgbaImage::from_pixel(16, 12, image::Rgba([40, 120, 200, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png)?;
        Ok(png.into_inner())
    };
    let entries = vec![
        (
            "is the train".to_string(),
            r#"<link href="x.css"><div class="entry entry_v2"><div class="hw_d m_hidden"><span class="hw_txt">is the train</span></div><div class="sense"><span class="def_text">fixture phrase entry</span></div></div>"#.as_bytes().to_vec(),
        ),
        (
            "first".to_string(),
            r#"<div class="entry entry_v2"><div class="hw_d m_hidden"><span class="hw_txt">first</span><span class="fl">adjective</span></div><div class="sblocks"><div class="sblock"><div class="sblock_c"><div class="scnt"><div class="sense"><span class="def_text">coming before all others<span class="mw_zh">第一的；最先的</span></span></div></div></div></div></div></div>"#.as_bytes().to_vec(),
        ),
        (
            "leave".to_string(),
            r#"<link href="x.css"><h1 id="ld_entries_v2_mainh">leave</h1><div id="ld_entries_v2_others_block"><div class="o_count">2 ENTRIES FOUND</div></div><div id="ld_entries_v2_all"><span class="save_faves">star</span><div class="entry entry_v2"><div class="hw_d m_hidden"><span class="hw_txt">leave</span><span class="hpron_word">/liːv/</span><a class="play_pron" href="sound://x.mp3"></a><span class="fl">verb</span></div><div class="hw_m d_hidden">leave mobile duplicate</div><div class="sblocks"><div class="sblock"><div class="sblock_c"><strong class="sn_block_num">1</strong><div class="scnt"><div class="sense"><span class="def_text">to go away from a place<span class="mw_zh">离开；离去</span></span><div class="vis_w"><ul class="vis"><li class="vi"><div class="vi_content">They <em>left</em> early.<span class="mw_zh">他们早早离开了。</span></div></li></ul></div></div></div></div></div></div></div></div>"#.as_bytes().to_vec(),
        ),
        (
            "leaving".to_string(),
            b"@@@LINK=leave\r\n\0".to_vec(),
        ),
        (
            "look up".to_string(),
            r#"<div class="dro"><div class="dro_line"><h2 class="dre">look up</h2><span class="gram">[phrasal verb]</span></div><div class="sblocks"><div class="sblock sblock_dro"><div class="sblock_c"><strong class="sn_block_num">1</strong><div class="scnt"><div class="sense"><span class="def_text">to get better<span class="mw_zh">改善；好转</span></span><div class="vis_w"><ul class="vis"><li class="vi"><div class="vi_content">The economy is <em>looking up</em>.<span class="mw_zh">经济情况正在好转。</span></div></li></ul></div></div></div></div></div></div></div>"#.as_bytes().to_vec(),
        ),
        (
            "picture".to_string(),
            r#"<div class="entry entry_v2"><div class="hw_d m_hidden"><span class="hw_txt">picture</span><span class="fl">noun</span></div><div class="sblocks"><div class="sblock"><div class="sblock_c"><div class="scnt"><div class="sense"><span class="def_text">a drawing or painting<span class="mw_zh">图画</span></span></div></div></div></div></div><div class="arts"><div class="art"><img src="/images/test.png"></div></div></div>"#.as_bytes().to_vec(),
        ),
        (
            "run".to_string(),
            r#"<div class="entry entry_v2"><div class="hw_d m_hidden"><span class="hw_txt">run</span><span class="fl">verb</span></div><div class="sblocks"><div class="sblock"><div class="sblock_c"><div class="scnt"><div class="sense"><span class="def_text">to move quickly<span class="mw_zh">跑；奔跑</span></span></div></div></div></div></div></div>"#.as_bytes().to_vec(),
        ),
        (
            "study".to_string(),
            r#"<div class="entry entry_v2"><div class="hw_d m_hidden"><span class="hw_txt">study</span><span class="fl">verb</span></div><div class="sblocks"><div class="sblock"><div class="sblock_c"><div class="scnt"><div class="sense"><span class="def_text">to learn about a subject<span class="mw_zh">学习；研究</span></span></div></div></div></div></div></div>"#.as_bytes().to_vec(),
        ),
        (
            "train".to_string(),
            r#"<div class="entry entry_v2"><div class="hw_d m_hidden"><span class="hw_txt">train</span><span class="fl">noun</span></div><div class="sblocks"><div class="sblock"><div class="sblock_c"><div class="scnt"><div class="sense"><span class="def_text">a group of connected vehicles<span class="mw_zh">火车；列车</span></span></div></div></div></div></div></div>"#.as_bytes().to_vec(),
        ),
    ];
    let mdx_path = directory.join("Fixture Dictionary.mdx");
    write_mdict(&mdx_path, &entries, false, "Fixture Dictionary")?;
    let mdd_entries = vec![("\\images\\test.png".to_string(), make_png()?)];
    let mdd_path = directory.join("Fixture Dictionary.mdd");
    write_mdict(&mdd_path, &mdd_entries, true, "Fixture Dictionary")?;
    Ok(())
}

fn check_entry(
    result: &dictionary::LookupResult,
    expected: &[&str],
    absent: &[&str],
) -> Result<()> {
    ensure!(result.found, "lookup {:?} was not found", result.query);
    for needle in expected {
        ensure!(
            result.html.contains(needle),
            "lookup {:?} html missing {needle:?}: {}",
            result.query,
            result.html
        );
    }
    for needle in absent {
        ensure!(
            !result.html.contains(needle),
            "lookup {:?} html leaked {needle:?}",
            result.query
        );
    }
    Ok(())
}

fn run_fixture(root: &Path) -> Result<Value> {
    let fixture = root.join("dictionary-fixture");
    write_fixture_directory(&fixture)?;
    let lib = Library::open(root.join("dictionary-library"))?;
    let info = dictionary::import_directory(&fixture)?;
    ensure!(
        info.name == "Fixture Dictionary" && info.entry_count == 9 && info.mdx_path.is_file(),
        "fixture metadata mismatch: {info:?}"
    );
    dictionary::save_info(&lib, &info)?;
    ensure!(
        dictionary::load_info(&lib).as_ref() == Some(&info),
        "dictionary setting did not round-trip"
    );
    let mut book = dictionary::Book::open(info.clone())?;
    let look_up = book.lookup("look up")?;
    check_entry(
        &look_up,
        &[
            "look up",
            "to get better",
            "改善",
            "The economy is",
            "looking up",
        ],
        &[
            "ENTRIES FOUND",
            "save_faves",
            "sound://",
            "mobile duplicate",
            "ld_entries_v2",
        ],
    )?;
    let leaving = book.lookup("Leaving!")?;
    check_entry(
        &leaving,
        &["leave", "to go away", "离开", "They"],
        &["mobile duplicate"],
    )?;
    let studied = book.lookup("studied")?;
    check_entry(
        &studied,
        &["study", "to learn about a subject", "学习"],
        &[],
    )?;
    ensure!(
        studied.matched_key.eq_ignore_ascii_case("study"),
        "morphology did not resolve studied -> study: {studied:?}"
    );
    let pictures = book.lookup("pictures")?;
    check_entry(
        &pictures,
        &["picture", "a drawing or painting", "data:image/png;base64,"],
        &[],
    )?;
    let missing = book.lookup("zzzznonexistent")?;
    ensure!(
        !missing.found && missing.html.is_empty(),
        "missing word unexpectedly found"
    );
    let phrase = book.lookup("is the train")?;
    check_entry(&phrase, &["fixture phrase entry"], &[])?;
    let no_mdx_dir = root.join("dictionary-empty");
    fs::create_dir_all(&no_mdx_dir)?;
    ensure!(
        dictionary::import_directory(&no_mdx_dir).is_err(),
        "empty folder accepted as dictionary"
    );
    dictionary::remove_info(&lib)?;
    ensure!(
        dictionary::load_info(&lib).is_none(),
        "dictionary setting was not removed"
    );
    Ok(json!({
        "fixture_entries": info.entry_count,
        "redirect": leaving.matched_key,
        "lemma": studied.matched_key,
        "image_embedded": pictures.html.contains("data:image/png;base64,"),
    }))
}

fn run_real(root: &Path, directory: &Path) -> Result<Value> {
    ensure!(
        directory.is_dir(),
        "real dictionary test directory does not exist"
    );
    let lib = Library::open(root.join("dictionary-real-library"))?;
    let info = dictionary::import_directory(directory)?;
    dictionary::save_info(&lib, &info)?;
    let mut book = dictionary::Book::open(info.clone())?;
    let train = book.lookup("train")?;
    ensure!(
        train.found && train.html.len() > 200,
        "real dictionary train lookup failed"
    );
    ensure!(
        !train.html.contains("ENTRIES FOUND")
            && !train.html.contains("ld_entries_v2")
            && !train.html.contains("save_faves"),
        "real dictionary navigation noise leaked"
    );
    let phrase = book.lookup("look up")?;
    ensure!(
        phrase.found && phrase.html.len() > 100,
        "real dictionary phrase lookup failed"
    );
    let abacus = book.lookup("abacus")?;
    ensure!(abacus.found, "real dictionary abacus lookup failed");
    let image_embedded = abacus.html.contains("data:image/png;base64,");
    let leaving = book.lookup("leaving")?;
    ensure!(leaving.found, "real dictionary inflected lookup failed");
    dictionary::remove_info(&lib)?;
    Ok(json!({
        "name": info.name,
        "entries": info.entry_count,
        "training_html_len": train.html.len(),
        "look_up_html_len": phrase.html.len(),
        "abacus_html_len": abacus.html.len(),
        "abacus_image_embedded": image_embedded,
        "leaving_matched": leaving.matched_key,
    }))
}

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let fixture = run_fixture(root)?;
    let mut details = json!({"fixture": fixture});
    if let Some(directory) = std::env::var_os("CLARORA_DICTIONARY_TEST_DIR") {
        let real = run_real(root, &PathBuf::from(directory))?;
        details["real"] = real;
    }
    fs::write(
        root.join("dictionary-report.json"),
        serde_json::to_vec_pretty(&details)?,
    )?;
    results.push(json!({
        "workflow": "本地 MDict 词典导入、重定向、词形回退、HTML 清洗与 MDD 插图",
        "passed": true,
        "details": details
    }));
    Ok(())
}
