//! Local MDict (.mdx/.mdd) dictionary import, lookup and readable entry rendering.
//!
//! The dictionary stays in the user's folder. Only its metadata is stored in
//! the local library settings; keys and entries are read lazily from the MDX
//! file. The optional MDD companion supplies illustrations. Nothing is copied,
//! uploaded, or included in portable backups or cloud sync.
use crate::data::Library;
use anyhow::{Context, Result, bail, ensure};
use base64::Engine as _;
use flate2::read::ZlibDecoder;
use html5ever::{parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{Cursor, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Settings key. Deliberately not listed in portable-backup preferences:
/// a local absolute dictionary path is device-local and is not exported.
pub const SETTING_KEY: &str = "dictionary_local_v1";
const MAX_HEADER_BYTES: u64 = 16 * 1024 * 1024;
const MAX_KEY_BLOCKS_BYTES: u64 = 64 * 1024 * 1024;
const MAX_HTML_BYTES: usize = 120_000;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const IMAGE_MAX_WIDTH: u32 = 360;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
    pub name: String,
    pub directory: PathBuf,
    pub mdx_path: PathBuf,
    #[serde(default)]
    pub mdd_path: Option<PathBuf>,
    pub entry_count: usize,
}

impl Info {
    pub fn available(&self) -> bool {
        self.mdx_path.is_file()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookupResult {
    pub query: String,
    pub matched_key: String,
    pub lemma: Option<String>,
    pub found: bool,
    pub html: String,
    pub suggestions: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16Le | Self::Utf16Be => "UTF-16",
        }
    }
    fn unit(self) -> usize {
        match self {
            Self::Utf8 => 1,
            Self::Utf16Le | Self::Utf16Be => 2,
        }
    }
    fn decode(self, bytes: &[u8]) -> String {
        match self {
            Self::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
            Self::Utf16Le => decode_utf16(bytes, true),
            Self::Utf16Be => decode_utf16(bytes, false),
        }
    }
}

fn decode_utf16(bytes: &[u8], little: bool) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if little {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

fn unescape_attr(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn parse_header_attrs(header: &str) -> BTreeMap<String, String> {
    let re = Regex::new(r#"(?s)([A-Za-z_][A-Za-z0-9_.-]*)\s*=\s*"([^"]*)""#)
        .expect("dictionary header attribute regex");
    re.captures_iter(header)
        .map(|capture| (capture[1].to_string(), unescape_attr(&capture[2])))
        .collect()
}

fn read_be_u16(bytes: &mut &[u8]) -> Result<u16> {
    ensure!(bytes.len() >= 2, "词典数据被截断");
    let value = u16::from_be_bytes([bytes[0], bytes[1]]);
    *bytes = &bytes[2..];
    Ok(value)
}

fn read_be_u64(bytes: &mut &[u8]) -> Result<u64> {
    ensure!(bytes.len() >= 8, "词典数据被截断");
    let value = u64::from_be_bytes(bytes[..8].try_into().expect("8 bytes"));
    *bytes = &bytes[8..];
    Ok(value)
}

fn read_exact(file: &mut File, length: usize, what: &str) -> Result<Vec<u8>> {
    let mut bytes = vec![0u8; length];
    file.read_exact(&mut bytes)
        .with_context(|| format!("读取词典{what}失败"))?;
    Ok(bytes)
}

#[derive(Clone, Debug)]
struct KeyEntry {
    key: String,
    offset: u64,
}

#[derive(Clone, Copy, Debug)]
struct RecordBlock {
    compressed_size: u64,
    decompressed_size: u64,
    decompressed_start: u64,
    file_offset: u64,
}

struct MdictFile {
    file: File,
    header: BTreeMap<String, String>,
    encoding: Encoding,
    entries: Vec<KeyEntry>,
    index: HashMap<String, Vec<usize>>,
    record_blocks: Vec<RecordBlock>,
    record_offsets: Vec<u64>,
    total_decompressed: u64,
}

fn normalize_key(value: &str) -> String {
    value
        .trim()
        .replace(['\u{2019}', '\u{2018}'], "'")
        .to_lowercase()
}

fn parse_key_block_info(
    raw: &[u8],
    encoding: Encoding,
    expected_blocks: usize,
) -> Result<Vec<(u64, u64)>> {
    ensure!(
        raw.len() >= 8 && raw[..4] == [2, 0, 0, 0],
        "不支持的词典键区格式（需要 MDict 2.0）"
    );
    let mut decoder = ZlibDecoder::new(&raw[8..]);
    let mut decoded = Vec::new();
    decoder
        .read_to_end(&mut decoded)
        .context("解压词典键区信息失败")?;
    let mut bytes = decoded.as_slice();
    let unit = encoding.unit();
    let mut blocks = Vec::with_capacity(expected_blocks);
    while !bytes.is_empty() {
        let _count = read_be_u64(&mut bytes)?;
        let head = read_be_u16(&mut bytes)? as usize;
        let head_bytes = (head + 1) * unit;
        ensure!(bytes.len() >= head_bytes, "词典键区头信息损坏");
        bytes = &bytes[head_bytes..];
        let tail = read_be_u16(&mut bytes)? as usize;
        let tail_bytes = (tail + 1) * unit;
        ensure!(bytes.len() >= tail_bytes, "词典键区尾信息损坏");
        bytes = &bytes[tail_bytes..];
        let compressed = read_be_u64(&mut bytes)?;
        let decompressed = read_be_u64(&mut bytes)?;
        blocks.push((compressed, decompressed));
    }
    ensure!(
        blocks.len() == expected_blocks,
        "词典键区数量不匹配：{} != {expected_blocks}",
        blocks.len()
    );
    Ok(blocks)
}

fn split_key_block(bytes: &[u8], encoding: Encoding, entries: &mut Vec<KeyEntry>) -> Result<()> {
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        ensure!(bytes.len() - cursor >= 8, "词典键条目被截断");
        let offset = u64::from_be_bytes(bytes[cursor..cursor + 8].try_into().expect("8 bytes"));
        cursor += 8;
        let start = cursor;
        match encoding {
            Encoding::Utf8 => {
                let Some(end) = bytes[cursor..].iter().position(|byte| *byte == 0) else {
                    bail!("词典键缺少终止符");
                };
                cursor += end;
                let key = String::from_utf8_lossy(&bytes[start..cursor])
                    .trim()
                    .to_string();
                cursor += 1;
                if !key.is_empty() {
                    entries.push(KeyEntry { key, offset });
                }
            }
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let mut end = None;
                let mut at = cursor;
                while at + 1 < bytes.len() {
                    if bytes[at] == 0 && bytes[at + 1] == 0 {
                        end = Some(at);
                        break;
                    }
                    at += 2;
                }
                let Some(end) = end else {
                    bail!("词典 UTF-16 键缺少终止符");
                };
                let key = encoding.decode(&bytes[start..end]).trim().to_string();
                cursor = end + 2;
                if !key.is_empty() {
                    entries.push(KeyEntry { key, offset });
                }
            }
        }
    }
    Ok(())
}

impl MdictFile {
    fn open(path: &Path, mdd: bool) -> Result<Self> {
        let path = path.to_path_buf();
        let mut file =
            File::open(&path).with_context(|| format!("无法打开词典文件：{}", path.display()))?;
        let length = file.metadata()?.len();
        let header_len = u32::from_be_bytes(
            read_exact(&mut file, 4, "头长度")?
                .as_slice()
                .try_into()
                .expect("4 bytes"),
        ) as u64;
        ensure!(
            header_len > 2 && header_len <= MAX_HEADER_BYTES && header_len + 8 <= length,
            "词典文件头长度非法"
        );
        let header_bytes = read_exact(&mut file, header_len as usize, "头信息")?;
        let header_text = decode_utf16(&header_bytes, true)
            .trim_matches('\0')
            .trim()
            .to_string();
        let _header_checksum = read_exact(&mut file, 4, "头校验")?;
        let header = parse_header_attrs(&header_text);
        let version: f64 = header
            .get("GeneratedByEngineVersion")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0.0);
        ensure!(
            (2.0..3.0).contains(&version),
            "暂只支持 MDict 2.x 词典（当前版本 {}）",
            header
                .get("GeneratedByEngineVersion")
                .map(String::as_str)
                .unwrap_or("未知")
        );
        let encrypted = match header.get("Encrypted").map(String::as_str).unwrap_or("No") {
            "No" | "no" | "0" | "" => 0u8,
            "Yes" | "yes" => 1,
            other => other.parse::<u8>().unwrap_or(1),
        };
        ensure!(
            encrypted == 0,
            "暂不支持加密的词典文件。请使用未加密导出的 MDX/MDD。"
        );
        let encoding = if mdd || header.get("Encoding").is_none_or(String::is_empty) {
            Encoding::Utf16Le
        } else {
            match header
                .get("Encoding")
                .map(|value| value.to_ascii_uppercase())
                .as_deref()
            {
                Some("UTF-8") | Some("UTF8") => Encoding::Utf8,
                Some("UTF-16") | Some("UTF16") => Encoding::Utf16Le,
                Some("UTF-16BE") => Encoding::Utf16Be,
                Some(other) => bail!("暂不支持词典编码 {other}"),
                None => Encoding::Utf8,
            }
        };

        let mut numbers = [0u64; 5];
        let number_bytes = read_exact(&mut file, 40, "元数据")?;
        for (index, slot) in numbers.iter_mut().enumerate() {
            *slot = u64::from_be_bytes(
                number_bytes[index * 8..(index + 1) * 8]
                    .try_into()
                    .expect("8 bytes"),
            );
        }
        let [
            num_key_blocks,
            num_entries,
            _key_info_decomp,
            key_info_size,
            key_blocks_size,
        ] = numbers;
        let _numbers_checksum = read_exact(&mut file, 4, "元数据校验")?;
        ensure!(
            num_key_blocks > 0
                && num_key_blocks <= 100_000
                && num_entries > 0
                && num_entries <= 10_000_000
                && key_info_size > 8
                && key_info_size <= 64 * 1024 * 1024
                && key_blocks_size <= MAX_KEY_BLOCKS_BYTES,
            "词典文件头元数据非法"
        );
        let key_info = read_exact(&mut file, key_info_size as usize, "键区索引")?;
        let block_info = parse_key_block_info(&key_info, encoding, num_key_blocks as usize)?;
        let key_blocks = read_exact(&mut file, key_blocks_size as usize, "键区数据")?;

        let mut entries = Vec::with_capacity(num_entries as usize);
        let mut block_cursor = 0usize;
        for (compressed_size, decompressed_size) in block_info {
            let compressed_size_usize =
                usize::try_from(compressed_size).context("词典键区压缩大小溢出")?;
            ensure!(
                block_cursor + compressed_size_usize <= key_blocks.len(),
                "词典键区越界"
            );
            let block = &key_blocks[block_cursor..block_cursor + compressed_size_usize];
            block_cursor += compressed_size_usize;
            let decoded =
                decode_mdict_block(block, decompressed_size).context("解压词典键区数据失败")?;
            split_key_block(&decoded, encoding, &mut entries)?;
        }
        ensure!(
            entries.len() == num_entries as usize,
            "词典词条数量不一致：{} != {num_entries}",
            entries.len()
        );
        let mut index: HashMap<String, Vec<usize>> = HashMap::with_capacity(entries.len());
        for (idx, entry) in entries.iter().enumerate() {
            index
                .entry(normalize_key(&entry.key))
                .or_default()
                .push(idx);
        }

        let record_header = read_exact(&mut file, 32, "记录区头")?;
        let record_numbers: Vec<u64> = (0..4)
            .map(|index| {
                u64::from_be_bytes(
                    record_header[index * 8..(index + 1) * 8]
                        .try_into()
                        .expect("8 bytes"),
                )
            })
            .collect();
        let record_block_count = record_numbers[0] as usize;
        let record_entries = record_numbers[1];
        let record_info_size = record_numbers[2];
        let record_data_size = record_numbers[3];
        ensure!(
            record_block_count > 0
                && record_block_count <= 1_000_000
                && record_entries == num_entries
                && record_info_size == (record_block_count as u64) * 16,
            "词典记录区索引非法"
        );
        let record_info = read_exact(&mut file, record_info_size as usize, "记录区索引")?;
        let record_data_start = file.stream_position()?;
        let mut record_blocks = Vec::with_capacity(record_block_count);
        let mut decompressed_start = 0u64;
        let mut file_offset = record_data_start;
        let mut total_compressed = 0u64;
        let mut info_bytes = record_info.as_slice();
        for _ in 0..record_block_count {
            let compressed = read_be_u64(&mut info_bytes)?;
            let decompressed = read_be_u64(&mut info_bytes)?;
            ensure!(compressed >= 8 && decompressed > 0, "词典记录块大小非法");
            record_blocks.push(RecordBlock {
                compressed_size: compressed,
                decompressed_size: decompressed,
                decompressed_start,
                file_offset,
            });
            decompressed_start = decompressed_start
                .checked_add(decompressed)
                .context("词典记录区过大")?;
            file_offset = file_offset
                .checked_add(compressed)
                .context("词典记录区偏移溢出")?;
            total_compressed = total_compressed
                .checked_add(compressed)
                .context("词典记录区大小溢出")?;
        }
        ensure!(
            total_compressed == record_data_size && file_offset <= length,
            "词典记录区长度不匹配"
        );
        let mut record_offsets: Vec<u64> = entries.iter().map(|entry| entry.offset).collect();
        record_offsets.sort_unstable();
        record_offsets.dedup();
        ensure!(
            record_offsets
                .last()
                .is_some_and(|offset| *offset < decompressed_start),
            "词典记录偏移越界"
        );
        Ok(Self {
            file,
            header,
            encoding,
            entries,
            index,
            record_blocks,
            record_offsets,
            total_decompressed: decompressed_start,
        })
    }

    fn encoding_label(&self) -> &'static str {
        self.encoding.label()
    }

    fn title(&self) -> Option<&str> {
        self.header
            .get("Title")
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
    }

    fn read_decompressed_block(&mut self, block_index: usize) -> Result<Vec<u8>> {
        let block = *self
            .record_blocks
            .get(block_index)
            .context("词典记录块不存在")?;
        self.file.seek(SeekFrom::Start(block.file_offset))?;
        let raw = read_exact(&mut self.file, block.compressed_size as usize, "记录块")?;
        decode_mdict_block(&raw, block.decompressed_size)
    }

    fn record_end(&self, offset: u64) -> u64 {
        let next = self
            .record_offsets
            .partition_point(|value| *value <= offset);
        self.record_offsets
            .get(next)
            .copied()
            .unwrap_or(self.total_decompressed)
    }

    fn record_bytes(&mut self, entry_index: usize) -> Result<Vec<u8>> {
        let entry = self
            .entries
            .get(entry_index)
            .context("词典词条索引不存在")?;
        let start = entry.offset;
        let end = self.record_end(start);
        ensure!(end > start, "词典词条记录为空");
        let mut output = Vec::with_capacity((end - start) as usize);
        let mut cursor = start;
        while cursor < end {
            let block_index = self
                .record_blocks
                .partition_point(|block| block.decompressed_start <= cursor)
                .checked_sub(1)
                .context("词典词条不在任何记录块中")?;
            let block = self.record_blocks[block_index];
            let block_end = block.decompressed_start + block.decompressed_size;
            ensure!(
                cursor >= block.decompressed_start && cursor < block_end,
                "词典记录块范围非法"
            );
            let decoded = self.read_decompressed_block(block_index)?;
            let local_start = (cursor - block.decompressed_start) as usize;
            let local_end = ((end.min(block_end)) - block.decompressed_start) as usize;
            ensure!(
                local_end <= decoded.len(),
                "词典记录块解压长度不足：{} < {local_end}",
                decoded.len()
            );
            output.extend_from_slice(&decoded[local_start..local_end]);
            cursor = block.decompressed_start + local_end as u64;
        }
        Ok(output)
    }

    fn decode_text_record(&mut self, entry_index: usize) -> Result<String> {
        let bytes = self.record_bytes(entry_index)?;
        let text = self.encoding.decode(&bytes);
        Ok(text.trim_matches(char::from(0)).trim().to_string())
    }

    fn indices_for(&self, key: &str) -> Option<&[usize]> {
        self.index.get(&normalize_key(key)).map(Vec::as_slice)
    }

    fn resource_bytes(&mut self, resource: &str) -> Result<Vec<u8>> {
        let Some(indices) = self.indices_for(resource) else {
            bail!("MDD 资源不存在：{resource}");
        };
        let index = *indices.first().context("MDD 资源索引为空")?;
        self.record_bytes(index)
    }
}

fn decode_mdict_block(block: &[u8], expected_decompressed: u64) -> Result<Vec<u8>> {
    ensure!(block.len() >= 8, "词典压缩块过短");
    let info = u32::from_le_bytes(block[..4].try_into().expect("4 bytes"));
    let compression = info & 0xf;
    let encryption = (info >> 4) & 0xf;
    ensure!(encryption == 0, "暂不支持加密的词典数据块");
    let payload = &block[8..];
    let decoded = match compression {
        0 => payload.to_vec(),
        2 => {
            let mut decoder = ZlibDecoder::new(payload);
            let mut output = Vec::new();
            decoder.read_to_end(&mut output).context("zlib 解压失败")?;
            output
        }
        1 => bail!("暂不支持 LZO 压缩的旧版词典"),
        other => bail!("未知词典压缩方式：{other}"),
    };
    ensure!(
        decoded.len() as u64 == expected_decompressed,
        "词典解压长度不匹配：{} != {expected_decompressed}",
        decoded.len()
    );
    Ok(decoded)
}

pub fn load_info(lib: &Library) -> Option<Info> {
    let raw = lib.setting(SETTING_KEY).ok()?;
    if raw.trim().is_empty() {
        return None;
    }
    serde_json::from_str(&raw).ok()
}

pub fn save_info(lib: &Library, info: &Info) -> Result<()> {
    lib.set_setting(SETTING_KEY, &serde_json::to_string(info)?)
}

pub fn remove_info(lib: &Library) -> Result<()> {
    lib.set_setting(SETTING_KEY, "")
}

/// Import a folder containing one MDict `.mdx` (plus optional same-name `.mdd`).
/// Only the local path metadata is saved; the dictionary files are never copied.
pub fn import_directory(directory: &Path) -> Result<Info> {
    let directory = directory
        .canonicalize()
        .with_context(|| format!("词典目录不存在：{}", directory.display()))?;
    ensure!(directory.is_dir(), "请选择包含 MDX 文件的词典文件夹");
    let mut mdx_files = Vec::new();
    let mut mdd_files = Vec::new();
    for entry in fs::read_dir(&directory).context("无法读取词典目录")? {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase);
        match extension.as_deref() {
            Some("mdx") => mdx_files.push(path),
            Some("mdd") => mdd_files.push(path),
            _ => {}
        }
    }
    mdx_files.sort();
    mdd_files.sort();
    ensure!(!mdx_files.is_empty(), "所选文件夹中没有 .mdx 词典文件");
    ensure!(
        mdx_files.len() == 1,
        "所选文件夹中有多个 .mdx 文件，请只放置一个主词典"
    );
    let mdx_path = mdx_files.remove(0);
    let mdx = MdictFile::open(&mdx_path, false)
        .with_context(|| format!("无法解析词典：{}", mdx_path.display()))?;
    let stem = mdx_path.file_stem().and_then(|value| value.to_str());
    let mdd_path = mdd_files
        .iter()
        .find(|path| path.file_stem().and_then(|value| value.to_str()) == stem)
        .or_else(|| (mdd_files.len() == 1).then(|| &mdd_files[0]))
        .cloned();
    if let Some(path) = &mdd_path {
        // Validate the optional resource archive now so a corrupt MDD does not
        // surprise the user on the first illustrated lookup.
        if let Err(error) = MdictFile::open(path, true) {
            eprintln!("词典附件 MDD 无法读取，将继续仅使用文字词条：{error:#}");
        }
    }
    let name = mdx
        .title()
        .map(str::to_string)
        .or_else(|| stem.map(str::to_string))
        .unwrap_or_else(|| "本地词典".into());
    let info = Info {
        name,
        directory,
        mdx_path,
        mdd_path,
        entry_count: mdx.entries.len(),
    };
    Ok(info)
}

pub struct Book {
    pub info: Info,
    mdx: MdictFile,
    mdd: Option<MdictFile>,
    image_cache: HashMap<String, Option<String>>,
}

impl Book {
    pub fn open(info: Info) -> Result<Self> {
        let mdx = MdictFile::open(&info.mdx_path, false)
            .with_context(|| format!("无法读取词典：{}", info.mdx_path.display()))?;
        let mdd = info
            .mdd_path
            .as_ref()
            .and_then(|path| MdictFile::open(path, true).ok());
        Ok(Self {
            info,
            mdx,
            mdd,
            image_cache: HashMap::new(),
        })
    }

    pub fn encoding_label(&self) -> &'static str {
        self.mdx.encoding_label()
    }

    pub fn lookup(&mut self, query: &str) -> Result<LookupResult> {
        let cleaned = clean_query(query);
        if cleaned.is_empty() {
            return Ok(LookupResult {
                query: query.trim().to_string(),
                matched_key: String::new(),
                lemma: None,
                found: false,
                html: String::new(),
                suggestions: Vec::new(),
            });
        }
        let candidates = candidate_keys(&cleaned);
        for (index, candidate) in candidates.iter().enumerate() {
            let Some(entries) = self
                .mdx
                .indices_for(candidate)
                .map(|values| values.to_vec())
            else {
                continue;
            };
            let mut visited = HashSet::new();
            let mut parts = Vec::new();
            for entry_index in entries {
                self.render_entry(entry_index, 0, &mut visited, &mut parts)?;
            }
            let html = parts
                .into_iter()
                .filter(|part| !part.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if !html.trim().is_empty() {
                let matched_key = self
                    .mdx
                    .entries
                    .iter()
                    .find(|entry| normalize_key(&entry.key) == *candidate)
                    .map(|entry| entry.key.clone())
                    .unwrap_or_else(|| candidate.clone());
                return Ok(LookupResult {
                    query: query.trim().to_string(),
                    matched_key,
                    lemma: (index > 0 || candidate != &cleaned).then(|| candidate.clone()),
                    found: true,
                    html,
                    suggestions: Vec::new(),
                });
            }
        }
        Ok(LookupResult {
            query: query.trim().to_string(),
            matched_key: String::new(),
            lemma: None,
            found: false,
            html: String::new(),
            suggestions: self.suggestions(&cleaned),
        })
    }

    fn render_entry(
        &mut self,
        entry_index: usize,
        depth: usize,
        visited: &mut HashSet<usize>,
        parts: &mut Vec<String>,
    ) -> Result<()> {
        if depth > 4 || !visited.insert(entry_index) {
            return Ok(());
        }
        let text = self.mdx.decode_text_record(entry_index)?;
        if let Some(link) = text.strip_prefix("@@@LINK=") {
            let target = link.lines().next().unwrap_or(link).trim();
            if !target.is_empty()
                && let Some(indices) = self.mdx.indices_for(target).map(|values| values.to_vec())
            {
                for target_index in indices {
                    self.render_entry(target_index, depth + 1, visited, parts)?;
                }
            }
            return Ok(());
        }
        if text.trim().is_empty() {
            return Ok(());
        }
        let image_mdd = &mut self.mdd;
        let html = convert_entry_html(&text, image_mdd, &mut self.image_cache);
        if !html.trim().is_empty() {
            parts.push(html);
        }
        Ok(())
    }

    fn suggestions(&self, query: &str) -> Vec<String> {
        let normalized = normalize_key(query);
        if normalized.is_empty() {
            return Vec::new();
        }
        let mut starts = Vec::new();
        let mut contains = Vec::new();
        let mut seen = HashSet::new();
        for entry in &self.mdx.entries {
            let key = normalize_key(&entry.key);
            if key == normalized || key.is_empty() || !seen.insert(entry.key.clone()) {
                continue;
            }
            if key.starts_with(&normalized) {
                starts.push(entry.key.clone());
            } else if contains.len() < 12 && key.contains(&normalized) {
                contains.push(entry.key.clone());
            }
            if starts.len() >= 6 {
                break;
            }
        }
        starts.extend(contains);
        starts.truncate(6);
        starts
    }
}

fn clean_query(query: &str) -> String {
    let trimmed = query
        .trim()
        .replace(['\u{2019}', '\u{2018}'], "'")
        .replace(['\u{201c}', '\u{201d}'], "\"");
    let trimmed = trimmed
        .trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '\'' && ch != '-')
        .trim();
    trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn irregular_lemma(word: &str) -> Option<&'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        const PAIRS: &[(&str, &str)] = &[
            ("am", "be"),
            ("is", "be"),
            ("are", "be"),
            ("was", "be"),
            ("were", "be"),
            ("been", "be"),
            ("being", "be"),
            ("has", "have"),
            ("had", "have"),
            ("having", "have"),
            ("does", "do"),
            ("did", "do"),
            ("done", "do"),
            ("doing", "do"),
            ("goes", "go"),
            ("went", "go"),
            ("gone", "go"),
            ("going", "go"),
            ("took", "take"),
            ("taken", "take"),
            ("took", "take"),
            ("made", "make"),
            ("came", "come"),
            ("saw", "see"),
            ("seen", "see"),
            ("knew", "know"),
            ("known", "know"),
            ("gave", "give"),
            ("given", "give"),
            ("found", "find"),
            ("thought", "think"),
            ("told", "tell"),
            ("became", "become"),
            ("left", "leave"),
            ("felt", "feel"),
            ("brought", "bring"),
            ("began", "begin"),
            ("begun", "begin"),
            ("kept", "keep"),
            ("held", "hold"),
            ("wrote", "write"),
            ("written", "write"),
            ("stood", "stand"),
            ("heard", "hear"),
            ("meant", "mean"),
            ("met", "meet"),
            ("ran", "run"),
            ("paid", "pay"),
            ("sat", "sit"),
            ("spoke", "speak"),
            ("spoken", "speak"),
            ("lay", "lie"),
            ("led", "lead"),
            ("grew", "grow"),
            ("grown", "grow"),
            ("lost", "lose"),
            ("fell", "fall"),
            ("fallen", "fall"),
            ("sent", "send"),
            ("built", "build"),
            ("understood", "understand"),
            ("drew", "draw"),
            ("drawn", "draw"),
            ("broke", "break"),
            ("broken", "break"),
            ("spent", "spend"),
            ("cut", "cut"),
            ("rose", "rise"),
            ("risen", "rise"),
            ("drove", "drive"),
            ("driven", "drive"),
            ("bought", "buy"),
            ("wore", "wear"),
            ("worn", "wear"),
            ("chose", "choose"),
            ("chosen", "choose"),
            ("ate", "eat"),
            ("eaten", "eat"),
            ("flew", "fly"),
            ("flown", "fly"),
            ("caught", "catch"),
            ("taught", "teach"),
            ("sold", "sell"),
            ("fought", "fight"),
            ("put", "put"),
            ("read", "read"),
            ("slept", "sleep"),
            ("swam", "swim"),
            ("swum", "swim"),
            ("woke", "wake"),
            ("woken", "wake"),
            ("threw", "throw"),
            ("thrown", "throw"),
            ("rode", "ride"),
            ("ridden", "ride"),
            ("sang", "sing"),
            ("sung", "sing"),
            ("drank", "drink"),
            ("drunk", "drink"),
            ("swore", "swear"),
            ("sworn", "swear"),
            ("tore", "tear"),
            ("torn", "tear"),
            ("bore", "bear"),
            ("born", "bear"),
            ("blew", "blow"),
            ("blown", "blow"),
            ("hid", "hide"),
            ("hidden", "hide"),
            ("children", "child"),
            ("men", "man"),
            ("women", "woman"),
            ("people", "person"),
            ("mice", "mouse"),
            ("teeth", "tooth"),
            ("feet", "foot"),
            ("geese", "goose"),
            ("lives", "life"),
            ("leaves", "leaf"),
            ("knives", "knife"),
            ("wives", "wife"),
            ("wolves", "wolf"),
            ("halves", "half"),
            ("shelves", "shelf"),
            ("thieves", "thief"),
            ("analyses", "analysis"),
            ("crises", "crisis"),
            ("bases", "basis"),
            ("criteria", "criterion"),
            ("phenomena", "phenomenon"),
            ("better", "good"),
            ("best", "good"),
            ("worse", "bad"),
            ("worst", "bad"),
            ("further", "far"),
            ("furthest", "far"),
            ("elder", "old"),
            ("eldest", "old"),
            ("mice", "mouse"),
        ];
        PAIRS.iter().copied().collect()
    })
    .get(word)
    .copied()
}

fn candidate_keys(cleaned: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    let mut push = |value: String| {
        let value = value.trim().to_string();
        if !value.is_empty() && !candidates.iter().any(|item| item == &value) {
            candidates.push(value);
        }
    };
    push(cleaned.to_string());
    if cleaned.contains(' ') || cleaned.contains('\'') && cleaned.ends_with("n't") {
        return candidates;
    }
    let word = cleaned;
    let mut base = word.to_string();
    if let Some(stripped) = word.strip_suffix("'s").or_else(|| word.strip_suffix("s'")) {
        push(stripped.to_string());
        base = stripped.to_string();
    }
    if let Some(lemma) = irregular_lemma(&base) {
        push(lemma.to_string());
    }
    if !base.chars().all(|ch| ch.is_ascii_alphabetic()) {
        return candidates;
    }
    let mut generated = Vec::new();
    let add = |list: &mut Vec<String>, value: String| {
        if value.len() >= 2 && value != base && !list.iter().any(|item| item == &value) {
            list.push(value);
        }
    };
    if let Some(stem) = base.strip_suffix("ies")
        && stem.len() >= 2
    {
        add(&mut generated, format!("{stem}y"));
    }
    if let Some(stem) = base.strip_suffix("ves")
        && stem.len() >= 2
    {
        add(&mut generated, format!("{stem}f"));
        add(&mut generated, format!("{stem}fe"));
    }
    if let Some(stem) = base.strip_suffix("es")
        && stem.len() >= 2
    {
        add(&mut generated, stem.to_string());
    }
    if let Some(stem) = base.strip_suffix('s')
        && stem.len() >= 2
    {
        add(&mut generated, stem.to_string());
    }
    if let Some(stem) = base.strip_suffix("ied")
        && stem.len() >= 2
    {
        add(&mut generated, format!("{stem}y"));
    }
    if let Some(stem) = base.strip_suffix("ed")
        && stem.len() >= 2
    {
        add(&mut generated, stem.to_string());
        add(&mut generated, format!("{stem}e"));
        if stem.ends_with("pp")
            || stem.ends_with("tt")
            || stem.ends_with("nn")
            || stem.ends_with("rr")
            || stem.ends_with("ll")
            || stem.ends_with("gg")
            || stem.ends_with("mm")
        {
            add(&mut generated, stem[..stem.len() - 1].to_string());
        }
    }
    if let Some(stem) = base.strip_suffix("ing")
        && stem.len() >= 2
    {
        add(&mut generated, stem.to_string());
        add(&mut generated, format!("{stem}e"));
        if stem.ends_with("pp")
            || stem.ends_with("tt")
            || stem.ends_with("nn")
            || stem.ends_with("rr")
            || stem.ends_with("ll")
            || stem.ends_with("gg")
            || stem.ends_with("mm")
        {
            add(&mut generated, stem[..stem.len() - 1].to_string());
        }
        if let Some(ie) = stem.strip_suffix("y") {
            add(&mut generated, format!("{ie}ie"));
        }
    }
    if let Some(stem) = base.strip_suffix("ier")
        && stem.len() >= 2
    {
        add(&mut generated, format!("{stem}y"));
    }
    if let Some(stem) = base.strip_suffix("iest")
        && stem.len() >= 2
    {
        add(&mut generated, format!("{stem}y"));
    }
    if let Some(stem) = base.strip_suffix("er")
        && stem.len() >= 2
    {
        add(&mut generated, stem.to_string());
        add(&mut generated, format!("{stem}e"));
        if stem.ends_with("pp")
            || stem.ends_with("tt")
            || stem.ends_with("nn")
            || stem.ends_with("rr")
            || stem.ends_with("gg")
            || stem.ends_with("mm")
        {
            add(&mut generated, stem[..stem.len() - 1].to_string());
        }
    }
    if let Some(stem) = base.strip_suffix("est")
        && stem.len() >= 2
    {
        add(&mut generated, stem.to_string());
        add(&mut generated, format!("{stem}e"));
        if stem.ends_with("pp")
            || stem.ends_with("tt")
            || stem.ends_with("nn")
            || stem.ends_with("rr")
            || stem.ends_with("gg")
            || stem.ends_with("mm")
        {
            add(&mut generated, stem[..stem.len() - 1].to_string());
        }
    }
    if let Some(stem) = base.strip_suffix("ly")
        && stem.len() >= 2
    {
        add(&mut generated, stem.to_string());
    }
    if let Some(stem) = base.strip_suffix("ily")
        && stem.len() >= 2
    {
        add(&mut generated, format!("{stem}y"));
    }
    for candidate in generated {
        push(candidate);
    }
    candidates.truncate(16);
    candidates
}

fn escape_html_text(out: &mut String, text: &str) {
    let mut previous_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !previous_space {
                out.push(' ');
                previous_space = true;
            }
            continue;
        }
        previous_space = false;
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

fn attr_value(node: &Handle, key: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return None;
    };
    attrs.borrow().iter().find_map(|attribute| {
        attribute
            .name
            .local
            .as_ref()
            .eq_ignore_ascii_case(key)
            .then(|| attribute.value.to_string())
    })
}

fn tag_name(node: &Handle) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(name.local.as_ref()),
        _ => None,
    }
}

fn class_tokens(node: &Handle) -> Vec<String> {
    attr_value(node, "class")
        .unwrap_or_default()
        .split_whitespace()
        .map(|value| value.to_ascii_lowercase())
        .collect()
}

fn has_class(tokens: &[String], class: &str) -> bool {
    tokens.iter().any(|token| token == class)
}

fn should_skip(node: &Handle, tag: &str, tokens: &[String]) -> bool {
    if matches!(
        tag,
        "head"
            | "link"
            | "meta"
            | "script"
            | "style"
            | "noscript"
            | "title"
            | "textarea"
            | "input"
            | "button"
    ) {
        return true;
    }
    if attr_value(node, "id").is_some_and(|id| {
        matches!(
            id.as_str(),
            "ld_entries_v2_mainh" | "ld_entries_v2_others_block"
        )
    }) {
        return true;
    }
    if tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "jumpcontent"
                | "save_faves"
                | "play_pron"
                | "d_hidden"
                | "o_count"
                | "o_list"
                | "dline"
        )
    }) {
        return true;
    }
    if tokens
        .iter()
        .any(|token| token == "fa" || token.starts_with("fa-"))
        && matches!(tag, "i" | "span")
    {
        return true;
    }
    if attr_value(node, "style").is_some_and(|style| {
        style.to_ascii_lowercase().contains("display:none")
            || style.to_ascii_lowercase().contains("display: none")
    }) {
        return true;
    }
    false
}

fn emit_children(
    node: &Handle,
    out: &mut String,
    mdd: &mut Option<MdictFile>,
    cache: &mut HashMap<String, Option<String>>,
) {
    for child in node.children.borrow().iter() {
        emit_node(child, out, mdd, cache);
    }
}

fn emit_block(
    node: &Handle,
    tag: &str,
    out: &mut String,
    mdd: &mut Option<MdictFile>,
    cache: &mut HashMap<String, Option<String>>,
) {
    let mut inner = String::new();
    emit_children(node, &mut inner, mdd, cache);
    let inner = inner.trim();
    if inner.is_empty() {
        return;
    }
    out.push('<');
    out.push_str(tag);
    out.push('>');
    out.push_str(inner);
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

fn emit_node(
    node: &Handle,
    out: &mut String,
    mdd: &mut Option<MdictFile>,
    cache: &mut HashMap<String, Option<String>>,
) {
    match &node.data {
        NodeData::Text { contents } => {
            let text = contents.borrow();
            escape_html_text(out, &text);
        }
        NodeData::Element { .. } => {
            let Some(tag) = tag_name(node) else { return };
            let tokens = class_tokens(node);
            if should_skip(node, tag, &tokens) {
                return;
            }
            if tag == "img" {
                let Some(src) = attr_value(node, "src") else {
                    return;
                };
                if let Some(data) = resolve_dictionary_image(&src, mdd, cache) {
                    out.push_str("<br><img src=\"");
                    out.push_str(&data);
                    out.push_str("\"><br>");
                } else {
                    let alt = attr_value(node, "alt").unwrap_or_default();
                    let alt = alt.trim();
                    if !alt.is_empty() {
                        out.push_str("<br><em>[");
                        escape_html_text(out, alt);
                        out.push_str("]</em><br>");
                    }
                }
                return;
            }
            match tag {
                "br" => out.push_str("<br>"),
                "a" => emit_children(node, out, mdd, cache),
                "em" | "i" => {
                    let mut inner = String::new();
                    emit_children(node, &mut inner, mdd, cache);
                    let inner = inner.trim();
                    if !inner.is_empty() {
                        out.push_str("<em>");
                        out.push_str(inner);
                        out.push_str("</em>");
                    }
                }
                "strong" | "b" => {
                    let mut inner = String::new();
                    emit_children(node, &mut inner, mdd, cache);
                    let inner = inner.trim();
                    if !inner.is_empty() {
                        out.push_str("<strong>");
                        out.push_str(inner);
                        out.push_str("</strong>");
                    }
                }
                "sup" | "sub" => {
                    let mut inner = String::new();
                    emit_children(node, &mut inner, mdd, cache);
                    let inner = inner.trim();
                    if !inner.is_empty() {
                        out.push('<');
                        out.push_str(tag);
                        out.push('>');
                        out.push_str(inner);
                        out.push_str("</");
                        out.push_str(tag);
                        out.push('>');
                    }
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    let mut inner = String::new();
                    emit_children(node, &mut inner, mdd, cache);
                    let inner = inner.trim();
                    if !inner.is_empty() {
                        out.push_str("<strong>");
                        out.push_str(inner);
                        out.push_str("</strong>");
                    }
                }
                "ul" | "ol" => emit_block(node, tag, out, mdd, cache),
                "li" => emit_block(node, "li", out, mdd, cache),
                "blockquote" => emit_block(node, "blockquote", out, mdd, cache),
                "p" => emit_block(node, "p", out, mdd, cache),
                "span" => {
                    if has_class(&tokens, "mw_zh") {
                        let mut inner = String::new();
                        emit_children(node, &mut inner, mdd, cache);
                        let inner = inner.trim();
                        if !inner.is_empty() {
                            out.push_str("<br>");
                            out.push_str(inner);
                        }
                    } else if has_class(&tokens, "hw_txt") || has_class(&tokens, "sn_block_num") {
                        let mut inner = String::new();
                        emit_children(node, &mut inner, mdd, cache);
                        let inner = inner.trim();
                        if !inner.is_empty() {
                            out.push_str("<strong>");
                            out.push_str(inner);
                            out.push_str("</strong>");
                        }
                    } else {
                        emit_children(node, out, mdd, cache);
                    }
                }
                "div" => {
                    let inline_wrapper = tokens.iter().any(|token| {
                        matches!(
                            token.as_str(),
                            "sblock_c"
                                | "scnt"
                                | "sblock_labels"
                                | "vi_content"
                                | "hw_line"
                                | "text_prons"
                                | "sblocks"
                                | "vis_w"
                                | "hw_infs_d"
                                | "hw_infs_m"
                                | "uro_line"
                                | "ure"
                                | "uro"
                                | "uro_def"
                        )
                    }) && !tokens.iter().any(|token| {
                        matches!(token.as_str(), "sblock" | "sense" | "entry" | "dro")
                    });
                    let blocky = !inline_wrapper
                        && (tokens.iter().any(|token| {
                            matches!(
                                token.as_str(),
                                "entry"
                                    | "hw_d"
                                    | "hw_m"
                                    | "dro"
                                    | "dro_line"
                                    | "sblock"
                                    | "sense"
                                    | "arts"
                                    | "art"
                                    | "sms"
                                    | "dxs"
                                    | "labels"
                            )
                        }) || tokens.is_empty()
                            && attr_value(node, "id").as_deref() == Some("ld_entries_v2_all"));
                    if inline_wrapper
                        || (attr_value(node, "id").as_deref() == Some("ld_entries_v2_all"))
                    {
                        emit_children(node, out, mdd, cache);
                    } else if blocky {
                        emit_block(node, "div", out, mdd, cache);
                    } else {
                        emit_children(node, out, mdd, cache);
                    }
                }
                "table" | "thead" | "tbody" | "tr" | "td" | "th" => {
                    emit_children(node, out, mdd, cache);
                }
                _ => emit_children(node, out, mdd, cache),
            }
        }
        _ => {}
    }
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&value[index + 1..index + 3], 16) {
                output.push(byte);
                index += 3;
                continue;
            }
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn mdd_resource_key(src: &str) -> String {
    let path = percent_decode(src);
    let path = path.trim_start_matches('/').replace('/', "\\");
    format!("\\{}", path.to_lowercase())
}

fn resolve_dictionary_image(
    src: &str,
    mdd: &mut Option<MdictFile>,
    cache: &mut HashMap<String, Option<String>>,
) -> Option<String> {
    let key = mdd_resource_key(src);
    if let Some(cached) = cache.get(&key) {
        return cached.clone();
    }
    let data = try_image_data_url(&key, mdd);
    cache.insert(key, data.clone());
    data
}

fn try_image_data_url(key: &str, mdd: &mut Option<MdictFile>) -> Option<String> {
    let mdd = mdd.as_mut()?;
    let bytes = mdd.resource_bytes(key).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let image = image::load_from_memory(&bytes).ok()?;
    let (width, height) = (image.width(), image.height());
    let (width, height) = if width > IMAGE_MAX_WIDTH {
        let height = ((height as u64 * IMAGE_MAX_WIDTH as u64) / width as u64).max(1) as u32;
        (IMAGE_MAX_WIDTH, height)
    } else {
        (width, height)
    };
    let image = if image.width() > width || image.height() > height {
        image.resize(width, height, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    Some(format!(
        "data:image/png;base64,{encoded}\" width=\"{width}\" height=\"{height}"
    ))
}

fn normalize_entry_html(html: &str) -> String {
    let mut output = html.to_string();
    while output.contains("&nbsp;") {
        output = output.replace("&nbsp;", " ");
    }
    // Keep block boundaries readable without leaving lots of empty rows.
    let mut cleaned = String::with_capacity(output.len());
    let mut cursor = 0;
    while cursor < output.len() {
        if output[cursor..].starts_with("<br>") {
            while cleaned.ends_with(' ') {
                cleaned.pop();
            }
            if !cleaned.ends_with("<br>") {
                cleaned.push_str("<br>");
            }
            cursor += 4;
            continue;
        }
        let ch = output[cursor..].chars().next().unwrap();
        cleaned.push(ch);
        cursor += ch.len_utf8();
    }
    if cleaned.len() > MAX_HTML_BYTES {
        let mut cut = MAX_HTML_BYTES;
        while !cleaned.is_char_boundary(cut) {
            cut -= 1;
        }
        if let Some(tag_end) = cleaned[..cut].rfind('>') {
            cut = tag_end + 1;
        }
        cleaned.truncate(cut);
        cleaned.push_str("<p>（词条较长，已截断显示）</p></div>");
    }
    cleaned
}

fn convert_entry_html(
    source: &str,
    mdd: &mut Option<MdictFile>,
    cache: &mut HashMap<String, Option<String>>,
) -> String {
    let mut cursor = Cursor::new(source.as_bytes());
    let dom = match parse_document(RcDom::default(), Default::default())
        .from_utf8()
        .read_from(&mut cursor)
    {
        Ok(dom) => dom,
        Err(_) => {
            let mut escaped = String::new();
            escape_html_text(&mut escaped, source);
            return format!("<div>{}</div>", escaped.trim());
        }
    };
    let mut html = String::new();
    emit_children(&dom.document, &mut html, mdd, cache);
    let html = format!("<div>{html}</div>");
    normalize_entry_html(&html)
}
