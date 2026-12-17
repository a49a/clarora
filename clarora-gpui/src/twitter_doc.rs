//! Import a public X/Twitter post into the local reflow reader as a text book.
use crate::{data::Library, process::Cancel};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    sync::atomic::Ordering,
    time::Duration,
};

const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_TOTAL_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// Extract a status id from x.com/twitter.com status URLs.
pub fn status_id(input: &str) -> Option<String> {
    let url = url::Url::parse(input.trim()).ok()?;
    let host = url
        .host_str()?
        .trim_start_matches("www.")
        .to_ascii_lowercase();
    if !matches!(
        host.as_str(),
        "x.com" | "twitter.com" | "mobile.twitter.com" | "mobile.x.com"
    ) {
        return None;
    }
    let pieces = url.path_segments()?.collect::<Vec<_>>();
    let index = pieces.iter().position(|piece| *piece == "status")?;
    let id = pieces.get(index + 1)?;
    (id.len() >= 8 && id.bytes().all(|byte| byte.is_ascii_digit())).then(|| (*id).to_owned())
}

fn safe_name(value: &str) -> String {
    let mut name = value
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || ch == ' ' || ch == '-' || ch == '_' {
                ch
            } else {
                ' '
            }
        })
        .collect::<String>();
    name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    name.chars().take(80).collect()
}

fn article_markdown(article: &Value) -> String {
    let Some(blocks) = article.pointer("/content/blocks").and_then(Value::as_array) else {
        return String::new();
    };
    let mut out = Vec::new();
    for block in blocks {
        let Some(text) = block.get("text").and_then(Value::as_str) else {
            continue;
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let kind = block
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("unstyled");
        let rendered = match kind {
            "header-one" => format!("# {text}"),
            "header-two" => format!("## {text}"),
            "header-three" => format!("### {text}"),
            "unordered-list-item" => format!("- {text}"),
            "ordered-list-item" => format!("1. {text}"),
            "blockquote" => format!("> {text}"),
            "code-block" => format!("```\n{text}\n```"),
            _ => text.to_owned(),
        };
        out.push(rendered);
    }
    out.join("\n\n")
}

fn api_text(value: &Value) -> Option<(String, String, String)> {
    let tweet = value.get("tweet").unwrap_or(value);
    let author = tweet
        .pointer("/author/name")
        .or_else(|| tweet.get("user_name"))
        .and_then(Value::as_str)
        .unwrap_or("X / Twitter")
        .to_owned();
    let handle = tweet
        .pointer("/author/screen_name")
        .or_else(|| tweet.get("user_screen_name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let mut text = tweet
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let mut title = String::new();
    if let Some(article) = tweet.get("article") {
        title = article
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let body = article_markdown(article);
        if !body.is_empty() {
            text = body;
        } else if text.is_empty() {
            text = article
                .get("preview_text")
                .or_else(|| article.get("description"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
        }
    }
    if text.is_empty() {
        text = tweet
            .get("full_text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
    }
    if title.is_empty() {
        title = text
            .lines()
            .next()
            .unwrap_or("X / Twitter post")
            .trim()
            .chars()
            .take(80)
            .collect();
    }
    let author = if handle.is_empty() {
        author
    } else {
        format!("{author} (@{handle})")
    };
    Some((title, author, text))
}

fn fetch_json(client: &reqwest::blocking::Client, url: &str, cancel: &Cancel) -> Result<Value> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    let response = client
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .with_context(|| format!("无法获取 {url}"))?;
    ensure!(
        response.status().is_success(),
        "推文接口返回 {}",
        response.status()
    );
    response.json().context("推文接口返回格式无效")
}

struct ArticleImage {
    url: String,
    alt: String,
}

struct ArticleBlock {
    heading: Option<u8>,
    text: String,
    images: Vec<ArticleImage>,
}

fn media_index(article: &Value) -> std::collections::BTreeMap<String, ArticleImage> {
    let mut media = std::collections::BTreeMap::new();
    let entries = article
        .get("media_entities")
        .and_then(|value| {
            value.as_array().cloned().or_else(|| {
                value
                    .as_object()
                    .map(|object| object.values().cloned().collect())
            })
        })
        .unwrap_or_default();
    for entry in entries {
        let Some(id) = entry.get("media_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(url) = entry
            .pointer("/media_info/original_img_url")
            .and_then(Value::as_str)
        else {
            continue;
        };
        let alt = entry
            .pointer("/media_info/ext_alt_text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        media.insert(
            id.to_owned(),
            ArticleImage {
                url: url.to_owned(),
                alt,
            },
        );
    }
    media
}

fn entity_media(article: &Value) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut entities = std::collections::BTreeMap::new();
    let Some(map) = article.pointer("/content/entityMap") else {
        return entities;
    };
    let entries = map
        .as_array()
        .cloned()
        .or_else(|| {
            map.as_object()
                .map(|object| object.values().cloned().collect())
        })
        .unwrap_or_default();
    for entry in entries {
        let Some(key) = entry.get("key").and_then(Value::as_str) else {
            continue;
        };
        let value = entry.get("value").unwrap_or(&Value::Null);
        if value.get("type").and_then(Value::as_str) != Some("MEDIA") {
            continue;
        }
        let ids = value
            .pointer("/data/mediaItems")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| item.get("mediaId").and_then(Value::as_str))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        entities.insert(key.to_owned(), ids);
    }
    entities
}

fn article_blocks(article: &Value) -> Vec<ArticleBlock> {
    let media = media_index(article);
    let entities = entity_media(article);
    let mut blocks = vec![];
    if let Some(cover) = article
        .pointer("/cover_media/media_info/original_img_url")
        .and_then(Value::as_str)
    {
        blocks.push(ArticleBlock {
            heading: None,
            text: String::new(),
            images: vec![ArticleImage {
                url: cover.to_owned(),
                alt: "封面".into(),
            }],
        });
    }
    let Some(blocks_json) = article.pointer("/content/blocks").and_then(Value::as_array) else {
        return blocks;
    };
    for block in blocks_json {
        let kind = block
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("unstyled");
        if kind == "atomic" {
            let mut images = vec![];
            for range in block
                .get("entityRanges")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(key) = range.get("key").and_then(Value::as_u64) else {
                    continue;
                };
                if let Some(ids) = entities.get(&key.to_string()) {
                    for id in ids {
                        if let Some(image) = media.get(id) {
                            images.push(ArticleImage {
                                url: image.url.clone(),
                                alt: image.alt.clone(),
                            });
                        }
                    }
                }
            }
            if !images.is_empty() {
                blocks.push(ArticleBlock {
                    heading: None,
                    text: String::new(),
                    images,
                });
            }
            continue;
        }
        let text = block
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        if text.is_empty() {
            continue;
        }
        let heading = match kind {
            "header-one" => Some(1),
            "header-two" => Some(2),
            "header-three" => Some(3),
            _ => None,
        };
        blocks.push(ArticleBlock {
            heading,
            text,
            images: vec![],
        });
    }
    blocks
}

fn tweet_photo_urls(value: &Value) -> Vec<ArticleImage> {
    let tweet = value.get("tweet").unwrap_or(&Value::Null);
    let arrays = [
        tweet.pointer("/media/photos"),
        value.pointer("/media/photos"),
        tweet.get("media_extended"),
        tweet.get("mediaURLs"),
        value.get("mediaURLs"),
        value.get("media_extended"),
    ];
    let mut images = vec![];
    for array in arrays.into_iter().flatten() {
        let Some(items) = array.as_array() else {
            continue;
        };
        for item in items {
            let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
            if matches!(kind, "video" | "gif") {
                continue;
            }
            let url = item.as_str().or_else(|| {
                item.get("url")
                    .or_else(|| item.get("media_url_https"))
                    .or_else(|| item.get("mediaURL"))
                    .and_then(Value::as_str)
            });
            let Some(url) = url else {
                continue;
            };
            if url.contains(".mp4") || images.iter().any(|image: &ArticleImage| image.url == url) {
                continue;
            }
            let alt = item
                .get("altText")
                .or_else(|| item.get("ext_alt_text"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            images.push(ArticleImage {
                url: url.to_owned(),
                alt,
            });
        }
    }
    images
}

fn tweet_blocks(value: &Value) -> Vec<ArticleBlock> {
    let tweet = value.get("tweet").unwrap_or(&Value::Null);
    let text = tweet
        .get("text")
        .or_else(|| tweet.get("full_text"))
        .or_else(|| value.get("text"))
        .or_else(|| value.get("full_text"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let mut blocks = vec![];
    for paragraph in text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        blocks.push(ArticleBlock {
            heading: None,
            text: paragraph.to_owned(),
            images: vec![],
        });
    }
    let photos = tweet_photo_urls(value);
    if !photos.is_empty() {
        blocks.push(ArticleBlock {
            heading: None,
            text: String::new(),
            images: photos,
        });
    }
    blocks
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn image_extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8") {
        "jpg"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
        "webp"
    } else {
        "jpg"
    }
}

fn download_images(
    client: &reqwest::blocking::Client,
    blocks: &mut [ArticleBlock],
    dir: &std::path::Path,
    cancel: &Cancel,
) -> Result<Vec<(String, std::path::PathBuf)>> {
    let mut files = vec![];
    let mut index = 0usize;
    let mut total_bytes = 0usize;
    for block in blocks.iter_mut() {
        let mut kept = vec![];
        for image in block.images.drain(..) {
            fn_check_cancel(cancel)?;
            if total_bytes >= MAX_TOTAL_IMAGE_BYTES {
                block.text.push_str("\n[图片总量超过限制，未继续下载]");
                continue;
            }
            if crate::web_doc::validate_web_url(&image.url).is_err() {
                block.text.push_str("\n[图片地址不安全，未导入]");
                continue;
            }
            let mut response = match client
                .get(&image.url)
                .timeout(Duration::from_secs(25))
                .send()
            {
                Ok(response) if response.status().is_success() => response,
                _ => {
                    block.text.push_str(&format!(
                        "\n[图片未能下载：{}]",
                        if image.alt.is_empty() {
                            &image.url
                        } else {
                            &image.alt
                        }
                    ));
                    continue;
                }
            };
            let mut bytes = Vec::new();
            let mut limited = std::io::Read::take(&mut response, 12 * 1024 * 1024 + 1);
            if limited.read_to_end(&mut bytes).is_err()
                || bytes.len() > 12 * 1024 * 1024
                || total_bytes + bytes.len() > MAX_TOTAL_IMAGE_BYTES
            {
                block.text.push_str("\n[图片过大，未导入]");
                continue;
            }
            let ext = image_extension(&bytes);
            let name = format!("img-{index:03}.{ext}");
            index += 1;
            fs::write(dir.join(&name), &bytes)?;
            total_bytes += bytes.len();
            kept.push(ArticleImage {
                url: name.clone(),
                alt: image.alt,
            });
            files.push((name.clone(), dir.join(name)));
        }
        block.images = kept;
    }
    Ok(files)
}

fn fn_check_cancel(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    Ok(())
}

fn write_epub(lib: &Library, value: &Value, input: &str, cancel: &Cancel) -> Result<PathBuf> {
    let article = value.pointer("/tweet/article").unwrap_or(&Value::Null);
    let mut title = article
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let author = value
        .pointer("/tweet/author/name")
        .or_else(|| value.get("user_name"))
        .or_else(|| value.get("user_screen_name"))
        .and_then(Value::as_str)
        .unwrap_or("X / Twitter")
        .to_owned();
    let mut blocks = article_blocks(article);
    if blocks.is_empty() {
        blocks = tweet_blocks(value);
    }
    ensure!(!blocks.is_empty(), "推文没有可阅读正文");
    if title.is_empty() {
        title = blocks
            .iter()
            .find(|block| !block.text.is_empty())
            .map(|block| block.text.chars().take(80).collect())
            .unwrap_or_else(|| "X / Twitter post".into());
    }
    let id = crate::data::id();
    let tmp_dir = lib.root.join("pdf").join(format!(".x-import-{id}"));
    fs::create_dir_all(&tmp_dir)?;
    let result = (|| {
        let client =
            crate::web_doc::safe_http_client_with("Clarora/0.3 (+https://clarora.app)", 3)?;
        let files = download_images(&client, &mut blocks, &tmp_dir, cancel)?;
        let mut body = String::new();
        for block in &blocks {
            if let Some(level) = block.heading {
                body.push_str(&format!(
                    "<h{level}>{}</h{level}>\n",
                    xml_escape(&block.text)
                ));
            } else if !block.text.is_empty() {
                body.push_str(&format!("<p>{}</p>\n", xml_escape(&block.text)));
            }
            for image in &block.images {
                body.push_str(&format!(
                    "<figure><img src=\"../images/{}\" alt=\"{}\"/></figure>\n",
                    xml_escape(&image.url),
                    xml_escape(&image.alt)
                ));
            }
        }
        let xhtml = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>{}</title><meta charset=\"utf-8\"/></head><body><h1>{}</h1><p class=\"author\">{}</p>{}</body></html>",
            xml_escape(&title),
            xml_escape(&title),
            xml_escape(&author),
            body
        );
        let opf = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator><dc:source>{}</dc:source><dc:identifier id=\"id\">x-{}</dc:identifier><dc:language>en</dc:language></metadata><manifest><item id=\"text\" href=\"text/article.xhtml\" media-type=\"application/xhtml+xml\"/>{}</manifest><spine><itemref idref=\"text\"/></spine></package>",
            xml_escape(&title),
            xml_escape(&author),
            xml_escape(input.trim()),
            id,
            files
                .iter()
                .enumerate()
                .map(|(i, (name, _))| format!(
                    "<item id=\"img{i}\" href=\"images/{name}\" media-type=\"image/{}\"/>",
                    if name.ends_with(".png") {
                        "png"
                    } else if name.ends_with(".gif") {
                        "gif"
                    } else if name.ends_with(".webp") {
                        "webp"
                    } else {
                        "jpeg"
                    }
                ))
                .collect::<String>()
        );
        let nav = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>目录</title></head><body><nav epub:type=\"toc\"><ol><li><a href=\"text/article.xhtml\">{}</a></li></ol></nav></body></html>",
            xml_escape(&title)
        );
        let target = lib.root.join("pdf").join(format!(
            "X {}-{}.epub",
            safe_name(&title),
            hex::encode({
                use sha2::{Digest, Sha256};
                Sha256::digest(format!("{title}\n{author}\n{body}").as_bytes())[..8].to_vec()
            })
        ));
        let target = if target.exists() {
            lib.root.join("pdf").join(format!(
                "X {}-{}.epub",
                safe_name(&title),
                crate::data::id()
            ))
        } else {
            target
        };
        let temp = tmp_dir.join("book.epub");
        {
            let file = fs::File::create(&temp)?;
            let mut zip = zip::ZipWriter::new(file);
            let stored = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            let deflated = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zip.start_file("mimetype", stored)?;
            zip.write_all(b"application/epub+zip")?;
            zip.start_file("META-INF/container.xml", deflated)?;
            zip.write_all(br#"<?xml version="1.0" encoding="utf-8"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#)?;
            zip.start_file("OEBPS/content.opf", deflated)?;
            zip.write_all(opf.as_bytes())?;
            zip.start_file("OEBPS/nav.xhtml", deflated)?;
            zip.write_all(nav.as_bytes())?;
            zip.start_file("OEBPS/text/article.xhtml", deflated)?;
            zip.write_all(xhtml.as_bytes())?;
            for (name, path) in &files {
                zip.start_file(format!("OEBPS/images/{name}"), deflated)?;
                zip.write_all(&fs::read(path)?)?;
            }
            zip.finish()?.sync_all()?;
        }
        fs::rename(&temp, &target)?;
        Ok(target)
    })();
    let _ = fs::remove_dir_all(&tmp_dir);
    result
}

/// Fetch a public post and write it to the library as a TXT book.
pub fn import(lib: &Library, input: &str, cancel: &Cancel) -> Result<PathBuf> {
    let id = status_id(input)
        .context("请粘贴 X / Twitter 状态链接，例如 https://x.com/user/status/123…")?;
    let client = crate::web_doc::safe_http_client_with("Clarora/0.3 (+https://clarora.app)", 3)?;
    let value = fetch_json(
        &client,
        &format!("https://api.fxtwitter.com/status/{id}"),
        cancel,
    )
    .or_else(|_| {
        fetch_json(
            &client,
            &format!("https://api.vxtwitter.com/status/{id}"),
            cancel,
        )
    })?;
    let has_photos = !tweet_photo_urls(&value).is_empty();
    if value.pointer("/tweet/article").is_some() || has_photos {
        return write_epub(lib, &value, input, cancel);
    }
    let (title, author, text) = api_text(&value).context("推文没有可阅读正文")?;
    ensure!(!text.trim().is_empty(), "推文没有可阅读正文");
    ensure!(text.len() <= MAX_BODY, "推文正文过长");
    let created = value
        .pointer("/tweet/created_at")
        .or_else(|| value.get("date"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let title = safe_name(&title);
    let label = if title.is_empty() {
        format!("status-{id}")
    } else {
        title.clone()
    };
    let body = format!(
        "{label}\n\n{author}\n{created}\n\n{}\n\n来源：{}",
        text.trim(),
        input.trim()
    );
    let hash = {
        use sha2::{Digest, Sha256};
        hex::encode(&Sha256::digest(body.as_bytes())[..8])
    };
    let path = lib.root.join("pdf").join(format!("X {label}-{hash}.txt"));
    let path = if path.exists() {
        // Same post intentionally re-imported: keep both reader entries.
        lib.root
            .join("pdf")
            .join(format!("X {label}-{hash}-{}.txt", crate::data::id()))
    } else {
        path
    };
    fs::create_dir_all(path.parent().context("阅读目录无效")?)?;
    fs::write(&path, body)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extracts_only_status_links() {
        assert_eq!(
            status_id("https://x.com/user/status/1234567890123456789?s=20").as_deref(),
            Some("1234567890123456789")
        );
        assert_eq!(
            status_id("https://twitter.com/user/status/12345678"),
            Some("12345678".into())
        );
        assert!(status_id("https://x.com/user").is_none());
        assert!(status_id("https://example.com/status/12345678").is_none());
    }
    #[test]
    fn article_blocks_become_readable_text() {
        let value = serde_json::json!({
            "tweet": {
                "text": "https://x.com/i/article/123",
                "article": {
                    "title": "Long article",
                    "content": {"blocks": [
                        {"type": "header-one", "text": "Heading"},
                        {"type": "unstyled", "text": "First paragraph."},
                        {"type": "unordered-list-item", "text": "First point"},
                        {"type": "unstyled", "text": "Second paragraph."}
                    ]}
                }
            }
        });
        let (title, _, text) = api_text(&value).expect("article");
        assert_eq!(title, "Long article");
        assert!(text.contains("# Heading"));
        assert!(text.contains("First paragraph."));
        assert!(text.contains("- First point"));
        assert!(!text.contains("i/article/123"));
    }

    #[test]
    fn article_media_entities_keep_block_order() {
        let value = serde_json::json!({
            "tweet": {"article": {
                "title": "With image",
                "media_entities": [
                    {"media_id": "m1", "media_info": {"original_img_url": "https://pbs.twimg.com/a.jpg"}}
                ],
                "content": {
                    "blocks": [
                        {"type": "unstyled", "text": "before"},
                        {"type": "atomic", "text": " ", "entityRanges": [{"key": 0, "length": 1, "offset": 0}]},
                        {"type": "unstyled", "text": "after"}
                    ],
                    "entityMap": [{"key": "0", "value": {"type": "MEDIA", "data": {"mediaItems": [{"mediaId": "m1"}]}}}]
                }
            }}
        });
        let blocks = article_blocks(value.pointer("/tweet/article").unwrap());
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].text, "before");
        assert_eq!(blocks[1].images.len(), 1);
        assert_eq!(blocks[1].images[0].url, "https://pbs.twimg.com/a.jpg");
        assert_eq!(blocks[2].text, "after");
    }

    #[test]
    fn plain_tweet_photos_become_blocks() {
        let value = serde_json::json!({
            "tweet": {
                "text": "First paragraph.\n\nSecond paragraph.",
                "media": {"photos": [
                    {"url": "https://pbs.twimg.com/media/a.jpg"},
                    {"url": "https://pbs.twimg.com/media/b.jpg"}
                ]}
            }
        });
        let blocks = tweet_blocks(&value);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].text, "First paragraph.");
        assert_eq!(blocks[2].images.len(), 2);
    }

    #[test]
    fn plain_vxtwitter_shape_keeps_text_and_photos() {
        let value = serde_json::json!({
            "text": "Top-level vx text.",
            "user_name": "someone",
            "mediaURLs": ["https://pbs.twimg.com/media/c.jpg"]
        });
        let blocks = tweet_blocks(&value);
        assert_eq!(blocks[0].text, "Top-level vx text.");
        assert_eq!(blocks[1].images.len(), 1);
    }

    #[test]
    fn generated_epub_is_readable() {
        let root = std::env::temp_dir().join(format!("clarora-twitter-epub-{}", crate::data::id()));
        let lib = Library::open(root.clone()).unwrap();
        let value = serde_json::json!({
            "tweet": {"article": {
                "title": "Readable article",
                "content": {"blocks": [
                    {"type": "header-one", "text": "Heading"},
                    {"type": "unstyled", "text": "Body text."}
                ]}
            }}
        });
        let path = write_epub(
            &lib,
            &value,
            "https://x.com/i/article/1",
            &crate::process::cancel_token(),
        )
        .unwrap();
        let reading =
            crate::ebook::open(&lib, &path, false, &crate::process::cancel_token()).unwrap();
        assert!(
            reading
                .book
                .pages
                .iter()
                .any(|page| page.text().contains("Body text."))
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "network test"]
    fn imports_live_article_with_images() {
        let root = std::env::temp_dir().join(format!("clarora-twitter-live-{}", crate::data::id()));
        let lib = Library::open(root.clone()).unwrap();
        let path = import(
            &lib,
            "https://x.com/thedankoe/status/2010751592346030461",
            &crate::process::cancel_token(),
        )
        .unwrap();
        assert_eq!(
            path.extension().and_then(|value| value.to_str()),
            Some("epub")
        );
        let reading =
            crate::ebook::open(&lib, &path, false, &crate::process::cancel_token()).unwrap();
        assert!(
            reading
                .book
                .pages
                .iter()
                .any(|page| { page.blocks.iter().any(|block| block.image.is_some()) })
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn names_are_bounded() {
        assert!(safe_name("hello / world: ").len() <= 80);
    }
}
