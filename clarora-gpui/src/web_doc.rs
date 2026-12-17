//! Import a public web article into the local reflow reader as an EPUB 3 book.
use crate::{data::Library, process::Cancel};
use anyhow::{Context, Result, ensure};
use html5ever::{parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_IMAGES: usize = 24;
const MAX_TOTAL_IMAGE_BYTES: usize = 64 * 1024 * 1024;
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36 Clarora/0.4 (+https://clarora.app)";

const SKIP_TAGS: &[&str] = &[
    "script", "style", "noscript", "template", "svg", "iframe", "nav", "header", "footer", "aside",
    "form", "button", "input", "select", "textarea", "head",
];

const BOILERPLATE_TOKENS: &[&str] = &[
    "comment",
    "sidebar",
    "widget",
    "share",
    "social",
    "related",
    "newsletter",
    "subscribe",
    "cookie",
    "popup",
    "modal",
    "breadcrumb",
    "pagination",
    "menu",
    "nav-",
    "footer",
    "author-bio",
    "advert",
];

const CONTENT_CLASS_TOKENS: &[&str] = &[
    "entry-content",
    "post-content",
    "article-content",
    "article-body",
    "post-body",
    "prose",
];

const BLOCK_BREAK_TAGS: &[&str] = &[
    "p",
    "div",
    "section",
    "li",
    "blockquote",
    "pre",
    "tr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedArticle {
    pub title: String,
    pub author: String,
    pub canonical_url: String,
    pub blocks: Vec<ArticleBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArticleBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    ListItem(String),
    Quote(String),
    Code(String),
    Image { url: String, alt: String },
}

fn is_disallowed_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || octets[0] == 0
        || (octets[0] == 100 && (octets[1] & 0xc0) == 64)
        || (octets[0] == 198 && matches!(octets[1], 18 | 19))
        || octets[0] >= 240
}

fn is_disallowed_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return true;
    }
    if let Some(mapped) = ip.to_ipv4_mapped()
        && is_disallowed_ipv4(mapped)
    {
        return true;
    }
    let segments = ip.segments();
    if segments[..6] == [0, 0, 0, 0, 0, 0] {
        let compatible = Ipv4Addr::new(
            (segments[6] >> 8) as u8,
            segments[6] as u8,
            (segments[7] >> 8) as u8,
            segments[7] as u8,
        );
        if is_disallowed_ipv4(compatible) {
            return true;
        }
    }
    let unique_local = (segments[0] & 0xfe00) == 0xfc00;
    let link_local = (segments[0] & 0xffc0) == 0xfe80;
    let documentation = segments[0] == 0x2001 && segments[1] == 0x0db8;
    unique_local || link_local || documentation
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !is_disallowed_ipv4(ip),
        IpAddr::V6(ip) => !is_disallowed_ipv6(ip),
    }
}

/// Validate that a user supplied URL is a public http(s) article address.
pub fn validate_web_url(input: &str) -> Result<url::Url> {
    let trimmed = input.trim();
    ensure!(!trimmed.is_empty(), "请输入网页链接");
    let url = url::Url::parse(trimmed).context("链接格式无效")?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "仅支持 http 或 https 网页链接"
    );
    match url.host().context("链接缺少主机名")? {
        url::Host::Domain(domain) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            ensure!(!domain.is_empty(), "链接缺少主机名");
            ensure!(
                domain != "localhost"
                    && !domain.ends_with(".localhost")
                    && !domain.ends_with(".local"),
                "不支持本机或内网地址"
            );
        }
        url::Host::Ipv4(ip) => ensure!(!is_disallowed_ipv4(ip), "不支持本机或内网地址"),
        url::Host::Ipv6(ip) => ensure!(!is_disallowed_ipv6(ip), "不支持本机或内网地址"),
    }
    Ok(url)
}

fn tag_name(node: &Handle) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(name.local.as_ref()),
        _ => None,
    }
}

fn attr(node: &Handle, key: &str) -> Option<String> {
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

fn is_skip_tag(tag: &str) -> bool {
    SKIP_TAGS.contains(&tag)
}

fn is_boilerplate_element(node: &Handle) -> bool {
    let class = attr(node, "class").unwrap_or_default().to_ascii_lowercase();
    let id = attr(node, "id").unwrap_or_default().to_ascii_lowercase();
    let haystack = format!("{class} {id}");
    BOILERPLATE_TOKENS
        .iter()
        .any(|token| haystack.contains(token))
}

fn normalize_text(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_metadata(node: &Handle, meta: &mut Metadata) {
    if let Some(tag) = tag_name(node) {
        match tag {
            "title" if meta.title.is_empty() => {
                let mut text = String::new();
                collect_descendants_text(node, &mut text, false);
                meta.title = normalize_text(&text);
            }
            "meta" => {
                let name = attr(node, "name")
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                let property = attr(node, "property")
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                let content = normalize_text(&attr(node, "content").unwrap_or_default());
                if content.is_empty() {
                    // Ignore empty meta tags; continue traversing children below.
                } else if property == "og:title" || name == "og:title" {
                    if meta.og_title.is_empty() {
                        meta.og_title = content;
                    }
                } else if property == "og:site_name" || name == "og:site_name" {
                    if meta.site_name.is_empty() {
                        meta.site_name = content;
                    }
                } else if (name == "author" || property == "article:author")
                    && meta.author.is_empty()
                {
                    meta.author = content;
                }
            }
            "link" if meta.canonical.is_empty() => {
                let rel = attr(node, "rel").unwrap_or_default();
                if rel
                    .split_whitespace()
                    .any(|part| part.eq_ignore_ascii_case("canonical"))
                {
                    let href = attr(node, "href").unwrap_or_default();
                    if !href.trim().is_empty() {
                        meta.canonical = href.trim().to_owned();
                    }
                }
            }
            _ => {}
        }
    }
    for child in node.children.borrow().iter() {
        collect_metadata(child, meta);
    }
}

#[derive(Default)]
struct Metadata {
    title: String,
    og_title: String,
    site_name: String,
    author: String,
    canonical: String,
}

fn collect_node_text(node: &Handle, out: &mut String, block_breaks: bool) {
    match &node.data {
        NodeData::Text { contents } => out.push_str(&contents.borrow()),
        NodeData::Element { .. } => {
            let Some(tag) = tag_name(node) else {
                return;
            };
            if is_skip_tag(tag) || is_boilerplate_element(node) {
                return;
            }
            if tag == "br" {
                out.push('\n');
                return;
            }
            let adds_break = block_breaks && BLOCK_BREAK_TAGS.contains(&tag);
            if adds_break {
                out.push('\n');
            }
            for child in node.children.borrow().iter() {
                collect_node_text(child, out, block_breaks);
            }
            if adds_break {
                out.push('\n');
            }
        }
        _ => {}
    }
}

fn collect_descendants_text(node: &Handle, out: &mut String, block_breaks: bool) {
    for child in node.children.borrow().iter() {
        collect_node_text(child, out, block_breaks);
    }
}

fn collect_inline(
    node: &Handle,
    out: &mut String,
    images: &mut Vec<(String, String)>,
    base: Option<&url::Url>,
    skip_lists: bool,
) {
    for child in node.children.borrow().iter() {
        match &child.data {
            NodeData::Text { contents } => out.push_str(&contents.borrow()),
            NodeData::Element { .. } => {
                let Some(tag) = tag_name(child) else {
                    continue;
                };
                if tag == "img" {
                    if let Some(image) = extract_image(child, base) {
                        images.push(image);
                    }
                    continue;
                }
                if is_skip_tag(tag) || is_boilerplate_element(child) {
                    continue;
                }
                if tag == "br" {
                    out.push('\n');
                    continue;
                }
                if skip_lists && matches!(tag, "ul" | "ol") {
                    continue;
                }
                collect_inline(child, out, images, base, skip_lists);
            }
            _ => {}
        }
    }
}

fn collect_raw(node: &Handle, out: &mut String) {
    for child in node.children.borrow().iter() {
        match &child.data {
            NodeData::Text { contents } => out.push_str(&contents.borrow()),
            NodeData::Element { .. } => {
                let Some(tag) = tag_name(child) else {
                    continue;
                };
                if is_skip_tag(tag) || is_boilerplate_element(child) {
                    continue;
                }
                if tag == "br" {
                    out.push('\n');
                    continue;
                }
                collect_raw(child, out);
            }
            _ => {}
        }
    }
}

fn collect_images(node: &Handle, base: Option<&url::Url>, images: &mut Vec<(String, String)>) {
    for child in node.children.borrow().iter() {
        let Some(tag) = tag_name(child) else {
            continue;
        };
        if tag == "img" {
            if let Some(image) = extract_image(child, base) {
                images.push(image);
            }
            continue;
        }
        if is_skip_tag(tag) || is_boilerplate_element(child) {
            continue;
        }
        collect_images(child, base, images);
    }
}

fn find_first_tag(node: &Handle, wanted: &str) -> Option<Handle> {
    if tag_name(node) == Some(wanted) {
        return Some(node.clone());
    }
    for child in node.children.borrow().iter() {
        if let Some(found) = find_first_tag(child, wanted) {
            return Some(found);
        }
    }
    None
}

fn resolve_url(base_url: &str, raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.to_ascii_lowercase().starts_with("data:") {
        return None;
    }
    if let Ok(url) = url::Url::parse(raw) {
        return matches!(url.scheme(), "http" | "https").then(|| url.to_string());
    }
    let base = url::Url::parse(base_url).ok()?;
    let url = base.join(raw).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

fn srcset_first(value: &str) -> Option<&str> {
    value
        .split(',')
        .next()?
        .split_whitespace()
        .next()
        .filter(|part| !part.is_empty())
}

fn has_url_token(haystack: &str, needle: &str) -> bool {
    haystack.match_indices(needle).any(|(index, _)| {
        let before = haystack[..index].chars().next_back();
        let after = haystack[index + needle.len()..].chars().next();
        let boundary = |ch: Option<char>| ch.is_none_or(|c| !c.is_ascii_alphanumeric());
        boundary(before) && boundary(after)
    })
}

fn is_icon_like_url(url: &url::Url) -> bool {
    let path = url.path().to_ascii_lowercase();
    if path.ends_with(".svg") {
        return true;
    }
    let full = url.as_str().to_ascii_lowercase();
    full.contains("gravatar")
        || full.contains("avatar")
        || full.contains("emoji")
        || full.contains("favicon")
        || full.contains("spinner")
        || has_url_token(&full, "icon")
        || has_url_token(&full, "icons")
        || has_url_token(&full, "sprite")
}

fn extract_image(node: &Handle, base: Option<&url::Url>) -> Option<(String, String)> {
    let srcset = attr(node, "srcset");
    let candidates = [
        attr(node, "src"),
        attr(node, "data-src"),
        attr(node, "data-lazy-src"),
        srcset.as_deref().and_then(srcset_first).map(str::to_owned),
    ];
    let base_str = base.map(url::Url::as_str)?;
    let mut resolved = None;
    for candidate in candidates.into_iter().flatten() {
        let trimmed = candidate.trim();
        if trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("data:") {
            continue;
        }
        let Some(url_string) = resolve_url(base_str, trimmed) else {
            continue;
        };
        let Ok(parsed) = url::Url::parse(&url_string) else {
            continue;
        };
        if is_icon_like_url(&parsed) {
            continue;
        }
        resolved = Some(url_string);
        break;
    }
    let url = resolved?;
    let alt = normalize_text(&attr(node, "alt").unwrap_or_default());
    Some((url, alt))
}

fn paragraph_score(node: &Handle, is_root: bool) -> usize {
    if let Some(tag) = tag_name(node) {
        if is_skip_tag(tag) || (!is_root && is_boilerplate_element(node)) {
            return 0;
        }
        if tag == "p" {
            let mut text = String::new();
            collect_descendants_text(node, &mut text, false);
            return normalize_text(&text).chars().count();
        }
    }
    let mut total = 0;
    for child in node.children.borrow().iter() {
        total += paragraph_score(child, false);
    }
    total
}

fn is_candidate(node: &Handle) -> bool {
    let Some(tag) = tag_name(node) else {
        return false;
    };
    if matches!(tag, "article" | "main") {
        return true;
    }
    if attr(node, "role").is_some_and(|role| role.trim().eq_ignore_ascii_case("main")) {
        return true;
    }
    let class = attr(node, "class").unwrap_or_default().to_ascii_lowercase();
    let id = attr(node, "id").unwrap_or_default().to_ascii_lowercase();
    let haystack = format!("{class} {id}");
    CONTENT_CLASS_TOKENS
        .iter()
        .any(|token| haystack.contains(token))
}

fn collect_candidates(node: &Handle, depth: usize, out: &mut Vec<(Handle, usize, usize)>) {
    if let Some(tag) = tag_name(node) {
        if is_skip_tag(tag) {
            return;
        }
        if is_candidate(node) && !is_boilerplate_element(node) {
            let score = paragraph_score(node, true);
            if score > 0 {
                out.push((node.clone(), score, depth));
            }
        }
    }
    for child in node.children.borrow().iter() {
        collect_candidates(child, depth + 1, out);
    }
}

fn find_first_tag_in_tree(node: &Handle, wanted: &str) -> Option<Handle> {
    find_first_tag(node, wanted)
}

fn find_first_h1(node: &Handle, is_root: bool) -> Option<String> {
    if let Some(tag) = tag_name(node) {
        if is_skip_tag(tag) || (!is_root && is_boilerplate_element(node)) {
            return None;
        }
        if tag == "h1" {
            let mut text = String::new();
            collect_descendants_text(node, &mut text, false);
            let text = normalize_text(&text);
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    for child in node.children.borrow().iter() {
        if let Some(found) = find_first_h1(child, false) {
            return Some(found);
        }
    }
    None
}

fn strip_site_suffix(title: &str, site_name: &str) -> String {
    let title = normalize_text(title);
    let site = normalize_text(site_name);
    if title.is_empty() || site.is_empty() {
        return title;
    }
    let lower_title = title.to_lowercase();
    let lower_site = site.to_lowercase();
    for separator in [" - ", " | "] {
        let suffix = format!("{separator}{lower_site}");
        if !lower_title.ends_with(&suffix) {
            continue;
        }
        let suffix_chars = suffix.chars().count();
        let total_chars = title.chars().count();
        if total_chars <= suffix_chars {
            continue;
        }
        let cut = title
            .char_indices()
            .nth(total_chars - suffix_chars)
            .map(|(index, _)| index)
            .unwrap_or(title.len());
        let trimmed = title[..cut].trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    title
}

fn base_host(base_url: &str) -> String {
    url::Url::parse(base_url)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_start_matches("www.").to_owned())
        })
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| "网页文章".into())
}

struct Extractor<'a> {
    base: Option<&'a url::Url>,
    title_key: String,
    blocks: Vec<ArticleBlock>,
}

impl Extractor<'_> {
    fn walk(&mut self, node: &Handle, is_root: bool) {
        match &node.data {
            NodeData::Document
            | NodeData::Doctype { .. }
            | NodeData::Comment { .. }
            | NodeData::ProcessingInstruction { .. } => {
                for child in node.children.borrow().iter() {
                    self.walk(child, false);
                }
            }
            NodeData::Text { .. } => {}
            NodeData::Element { .. } => {
                let Some(tag) = tag_name(node) else {
                    return;
                };
                if is_skip_tag(tag) || (!is_root && is_boilerplate_element(node)) {
                    return;
                }
                match tag {
                    "h1" | "h2" | "h3" | "h4" => {
                        let level = tag.as_bytes()[1] - b'0';
                        let mut text = String::new();
                        collect_descendants_text(node, &mut text, false);
                        let text = normalize_text(&text);
                        if text.is_empty() {
                            return;
                        }
                        if level == 1
                            && self.blocks.is_empty()
                            && text.to_lowercase() == self.title_key
                        {
                            return;
                        }
                        self.blocks.push(ArticleBlock::Heading { level, text });
                    }
                    "p" => {
                        let mut text = String::new();
                        let mut images = vec![];
                        collect_inline(node, &mut text, &mut images, self.base, false);
                        let text = normalize_text(&text);
                        if !text.is_empty() {
                            self.blocks.push(ArticleBlock::Paragraph(text));
                        }
                        for (url, alt) in images {
                            self.blocks.push(ArticleBlock::Image { url, alt });
                        }
                    }
                    "li" => {
                        let mut text = String::new();
                        let mut images = vec![];
                        collect_inline(node, &mut text, &mut images, self.base, true);
                        let text = normalize_text(&text);
                        if !text.is_empty() {
                            self.blocks.push(ArticleBlock::ListItem(text));
                        }
                        for (url, alt) in images {
                            self.blocks.push(ArticleBlock::Image { url, alt });
                        }
                        for child in node.children.borrow().iter() {
                            if let Some(child_tag) = tag_name(child)
                                && matches!(child_tag, "ul" | "ol")
                            {
                                self.walk(child, false);
                            }
                        }
                    }
                    "blockquote" => {
                        let mut text = String::new();
                        collect_descendants_text(node, &mut text, true);
                        let text = normalize_text(&text);
                        if !text.is_empty() {
                            self.blocks.push(ArticleBlock::Quote(text));
                        }
                    }
                    "pre" => {
                        let mut text = String::new();
                        collect_raw(node, &mut text);
                        let text = text
                            .replace("\r\n", "\n")
                            .replace('\r', "\n")
                            .trim_matches(|ch: char| {
                                ch == '\n' || ch == '\r' || ch == ' ' || ch == '\t'
                            })
                            .to_owned();
                        if !text.is_empty() {
                            self.blocks.push(ArticleBlock::Code(text));
                        }
                    }
                    "img" => {
                        if let Some((url, alt)) = extract_image(node, self.base) {
                            self.blocks.push(ArticleBlock::Image { url, alt });
                        }
                    }
                    "figure" => {
                        let mut images = vec![];
                        collect_images(node, self.base, &mut images);
                        for (url, alt) in images {
                            self.blocks.push(ArticleBlock::Image { url, alt });
                        }
                        if let Some(caption) = find_first_tag_in_tree(node, "figcaption") {
                            let mut text = String::new();
                            collect_descendants_text(&caption, &mut text, false);
                            let text = normalize_text(&text);
                            if !text.is_empty() {
                                self.blocks.push(ArticleBlock::Paragraph(text));
                            }
                        }
                    }
                    "h5" | "h6" => {
                        let mut text = String::new();
                        collect_descendants_text(node, &mut text, false);
                        let text = normalize_text(&text);
                        if !text.is_empty() {
                            self.blocks.push(ArticleBlock::Paragraph(text));
                        }
                    }
                    _ => {
                        for child in node.children.borrow().iter() {
                            self.walk(child, false);
                        }
                    }
                }
            }
        }
    }
}

/// Extract a readable article model from an HTML document.
pub fn extract_article(html: &str, base_url: &str) -> Result<ExtractedArticle> {
    let dom = parse_document(RcDom::default(), Default::default()).one(html);
    let mut meta = Metadata::default();
    collect_metadata(&dom.document, &mut meta);

    let mut candidates = vec![];
    collect_candidates(&dom.document, 0, &mut candidates);
    let mut best: Option<(Handle, usize, usize)> = None;
    for candidate in candidates {
        let replace = match &best {
            None => true,
            Some((_, best_score, best_depth)) => {
                candidate.1 > *best_score
                    || (candidate.1 == *best_score && candidate.2 > *best_depth)
            }
        };
        if replace {
            best = Some(candidate);
        }
    }
    let container = match best {
        Some((node, score, _)) if score >= 80 => node,
        _ => find_first_tag_in_tree(&dom.document, "body").unwrap_or_else(|| dom.document.clone()),
    };

    let site_name = normalize_text(&meta.site_name);
    let h1 = find_first_h1(&container, true).unwrap_or_default();
    let title = [
        strip_site_suffix(&h1, &site_name),
        strip_site_suffix(&meta.og_title, &site_name),
        strip_site_suffix(&meta.title, &site_name),
    ]
    .into_iter()
    .find(|candidate| !candidate.trim().is_empty())
    .unwrap_or_else(|| base_host(base_url));
    let author = normalize_text(&meta.author);
    let canonical_url = resolve_url(base_url, &meta.canonical)
        .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
        .unwrap_or_else(|| base_url.trim().to_owned());
    let base = url::Url::parse(base_url).ok();
    let mut extractor = Extractor {
        base: base.as_ref(),
        title_key: title.to_lowercase(),
        blocks: vec![],
    };
    extractor.walk(&container, true);
    let blocks = extractor.blocks;
    ensure!(!blocks.is_empty(), "网页没有可提取的正文");

    let mut char_count = 0usize;
    let mut byte_count = 0usize;
    for block in &blocks {
        let text = match block {
            ArticleBlock::Heading { text, .. }
            | ArticleBlock::Paragraph(text)
            | ArticleBlock::ListItem(text)
            | ArticleBlock::Quote(text)
            | ArticleBlock::Code(text) => text,
            ArticleBlock::Image { .. } => continue,
        };
        char_count += text.chars().count();
        byte_count += text.len();
    }
    ensure!(char_count >= 40, "网页正文过短，无法导入");
    ensure!(byte_count <= MAX_TEXT_BYTES, "网页正文过长，无法导入");

    Ok(ExtractedArticle {
        title,
        author,
        canonical_url,
        blocks,
    })
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn safe_title(value: &str) -> String {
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
    let name: String = name.chars().take(80).collect();
    let name = name.trim();
    if name.is_empty() {
        "web-article".into()
    } else {
        name.to_owned()
    }
}

fn check_cancel(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    Ok(())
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

fn media_type(name: &str) -> &'static str {
    if name.ends_with(".png") {
        "png"
    } else if name.ends_with(".gif") {
        "gif"
    } else if name.ends_with(".webp") {
        "webp"
    } else {
        "jpeg"
    }
}

struct PublicResolver;

impl reqwest::dns::Resolve for PublicResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs = tokio::task::spawn_blocking(move || {
                use std::net::ToSocketAddrs;
                (host.as_str(), 0)
                    .to_socket_addrs()
                    .map(|iter| iter.collect::<Vec<_>>())
            })
            .await
            .map_err(|error| -> Box<dyn std::error::Error + Send + Sync> { Box::new(error) })?
            .map_err(|error| -> Box<dyn std::error::Error + Send + Sync> { Box::new(error) })?;
            if addrs.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "无法解析主机地址",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            if addrs.iter().any(|addr| !is_public_ip(addr.ip())) {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "拒绝连接本机或内网地址",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

pub(crate) fn safe_http_client_with(
    user_agent: &str,
    redirects: usize,
) -> Result<reqwest::blocking::Client> {
    let redirects = redirects.max(1);
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= redirects {
            attempt.error("重定向次数过多")
        } else if let Err(error) = validate_web_url(attempt.url().as_str()) {
            attempt.error(error)
        } else {
            attempt.follow()
        }
    });
    Ok(reqwest::blocking::Client::builder()
        .user_agent(user_agent)
        .timeout(Duration::from_secs(20))
        .redirect(policy)
        .dns_resolver(Arc::new(PublicResolver))
        .build()?)
}

pub(crate) fn safe_http_client() -> Result<reqwest::blocking::Client> {
    safe_http_client_with(BROWSER_USER_AGENT, 5)
}

fn download_article_images(
    blocks: &[ArticleBlock],
    images_dir: &Path,
    cancel: &Cancel,
) -> Result<Vec<(String, String)>> {
    let mut urls: Vec<String> = vec![];
    for block in blocks {
        let ArticleBlock::Image { url, .. } = block else {
            continue;
        };
        if urls.len() >= MAX_IMAGES {
            break;
        }
        if !urls.iter().any(|existing| existing == url) {
            urls.push(url.clone());
        }
    }
    if urls.is_empty() {
        return Ok(vec![]);
    }
    let client = safe_http_client()?;
    let mut downloaded = vec![];
    let mut index = 0usize;
    let mut total_bytes = 0usize;
    for url in urls {
        check_cancel(cancel)?;
        if total_bytes >= MAX_TOTAL_IMAGE_BYTES {
            break;
        }
        if validate_web_url(&url).is_err() {
            continue;
        }
        let mut response = match client.get(&url).send() {
            Ok(response) if response.status().is_success() => response,
            _ => continue,
        };
        let mut bytes = Vec::new();
        let mut buffer = [0u8; 32 * 1024];
        let mut failed = false;
        loop {
            check_cancel(cancel)?;
            match response.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    if bytes.len() + read > MAX_IMAGE_BYTES
                        || total_bytes + bytes.len() + read > MAX_TOTAL_IMAGE_BYTES
                    {
                        failed = true;
                        break;
                    }
                    bytes.extend_from_slice(&buffer[..read]);
                }
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        if failed || bytes.is_empty() {
            continue;
        }
        if bytes
            .iter()
            .copied()
            .find(|byte| !byte.is_ascii_whitespace())
            .is_some_and(|byte| byte == b'<')
        {
            continue;
        }
        let extension = image_extension(&bytes);
        let name = format!("img-{index:03}.{extension}");
        index += 1;
        if fs::write(images_dir.join(&name), &bytes).is_err() {
            continue;
        }
        total_bytes += bytes.len();
        downloaded.push((url, name));
    }
    Ok(downloaded)
}

fn article_hash(article: &ExtractedArticle) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(article.title.as_bytes());
    hasher.update(b"\n");
    hasher.update(article.canonical_url.as_bytes());
    for block in &article.blocks {
        match block {
            ArticleBlock::Heading { level, text } => {
                hasher.update(format!("\nH{level}:{text}").as_bytes());
            }
            ArticleBlock::Paragraph(text) => hasher.update(format!("\nP:{text}").as_bytes()),
            ArticleBlock::ListItem(text) => hasher.update(format!("\nL:{text}").as_bytes()),
            ArticleBlock::Quote(text) => hasher.update(format!("\nQ:{text}").as_bytes()),
            ArticleBlock::Code(text) => hasher.update(format!("\nC:{text}").as_bytes()),
            ArticleBlock::Image { url, alt } => {
                hasher.update(format!("\nI:{url}:{alt}").as_bytes());
            }
        }
    }
    hex::encode(&hasher.finalize()[..8])
}

/// Build and atomically store an EPUB 3 from fetched article HTML.
pub fn build_epub_from_html(
    lib: &Library,
    html: &str,
    url: &str,
    download_images: bool,
    cancel: &Cancel,
) -> Result<PathBuf> {
    check_cancel(cancel)?;
    let article = extract_article(html, url)?;
    let pdf_dir = lib.root.join("pdf");
    fs::create_dir_all(&pdf_dir)?;
    let temp_dir = pdf_dir.join(format!(".web-import-{}", crate::data::id()));
    let result = (|| -> Result<PathBuf> {
        let images_dir = temp_dir.join("images");
        fs::create_dir_all(&images_dir)?;
        let downloaded = if download_images {
            download_article_images(&article.blocks, &images_dir, cancel)?
        } else {
            vec![]
        };
        check_cancel(cancel)?;
        let mut image_map = BTreeMap::new();
        let mut image_files = vec![];
        for (source_url, file_name) in downloaded {
            image_map.insert(source_url, file_name.clone());
            image_files.push(file_name);
        }

        let mut body = String::new();
        body.push_str(&format!(
            "<h1 class=\"title\">{}</h1>\n",
            xml_escape(&article.title)
        ));
        if !article.author.trim().is_empty() {
            body.push_str(&format!(
                "<p class=\"author\">{}</p>\n",
                xml_escape(&article.author)
            ));
        }
        let mut toc: Vec<(String, String)> = vec![];
        let mut in_list = false;
        for block in &article.blocks {
            if let ArticleBlock::ListItem(text) = block {
                if !in_list {
                    body.push_str("<ul>\n");
                    in_list = true;
                }
                body.push_str(&format!("<li>{}</li>\n", xml_escape(text)));
                continue;
            }
            if in_list {
                body.push_str("</ul>\n");
                in_list = false;
            }
            match block {
                ArticleBlock::Heading { level, text } => {
                    let level = (*level).clamp(1, 4);
                    let anchor = format!("h-{}", toc.len() + 1);
                    toc.push((anchor.clone(), text.clone()));
                    body.push_str(&format!(
                        "<h{level} id=\"{anchor}\">{}</h{level}>\n",
                        xml_escape(text)
                    ));
                }
                ArticleBlock::Paragraph(text) => {
                    body.push_str(&format!("<p>{}</p>\n", xml_escape(text)));
                }
                ArticleBlock::ListItem(_) => {}
                ArticleBlock::Quote(text) => {
                    body.push_str(&format!(
                        "<blockquote><p>{}</p></blockquote>\n",
                        xml_escape(text)
                    ));
                }
                ArticleBlock::Code(text) => {
                    body.push_str(&format!("<pre>{}</pre>\n", xml_escape(text)));
                }
                ArticleBlock::Image { url, alt } => {
                    if let Some(local) = image_map.get(url) {
                        body.push_str(&format!(
                            "<figure><img src=\"../images/{}\" alt=\"{}\"/></figure>\n",
                            xml_escape(local),
                            xml_escape(alt)
                        ));
                    }
                }
            }
        }
        if in_list {
            body.push_str("</ul>\n");
        }

        let title = xml_escape(&article.title);
        let author = xml_escape(&article.author);
        let source = xml_escape(&article.canonical_url);
        let xhtml = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>{title}</title><meta charset=\"utf-8\"/></head><body>{body}</body></html>"
        );
        let toc_html = if toc.is_empty() {
            format!(
                "<li><a href=\"text/article.xhtml\">{}</a></li>",
                xml_escape(&article.title)
            )
        } else {
            toc.iter()
                .map(|(anchor, label)| {
                    format!(
                        "<li><a href=\"text/article.xhtml#{anchor}\">{}</a></li>",
                        xml_escape(label)
                    )
                })
                .collect::<String>()
        };
        let nav = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>目录</title></head><body><nav epub:type=\"toc\"><ol>{toc_html}</ol></nav></body></html>"
        );
        let manifest_images = image_files
            .iter()
            .enumerate()
            .map(|(index, name)| {
                format!(
                    "<item id=\"img{index}\" href=\"images/{name}\" media-type=\"image/{}\"/>",
                    media_type(name)
                )
            })
            .collect::<String>();
        let creator = if article.author.trim().is_empty() {
            String::new()
        } else {
            format!("<dc:creator>{author}</dc:creator>")
        };
        let opf = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{title}</dc:title>{creator}<dc:source>{source}</dc:source><dc:identifier id=\"id\">web-{}</dc:identifier><dc:language>und</dc:language></metadata><manifest><item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/><item id=\"text\" href=\"text/article.xhtml\" media-type=\"application/xhtml+xml\"/>{manifest_images}</manifest><spine><itemref idref=\"text\"/></spine></package>",
            crate::data::id()
        );

        let base_name = format!("{}-{}", safe_title(&article.title), article_hash(&article));
        let mut target = pdf_dir.join(format!("{base_name}.epub"));
        if target.exists() {
            target = pdf_dir.join(format!("{base_name}-{}.epub", crate::data::id()));
        }
        let temp_epub = temp_dir.join("book.epub");
        {
            let file = fs::File::create(&temp_epub)?;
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
            for name in &image_files {
                zip.start_file(format!("OEBPS/images/{name}"), deflated)?;
                zip.write_all(&fs::read(images_dir.join(name))?)?;
            }
            zip.finish()?.sync_all()?;
        }
        fs::rename(&temp_epub, &target)?;
        Ok(target)
    })();
    let _ = fs::remove_dir_all(&temp_dir);
    result
}

/// Fetch a public web article and store it as an EPUB in the local library.
pub fn import(lib: &Library, input: &str, cancel: &Cancel) -> Result<PathBuf> {
    let url = validate_web_url(input)?;
    check_cancel(cancel)?;
    let client = safe_http_client()?;
    let mut response = client
        .get(url.clone())
        .send()
        .with_context(|| format!("无法获取 {url}"))?;
    ensure!(
        response.status().is_success(),
        "网页返回 HTTP {}",
        response.status()
    );
    if let Some(content_type) = response.headers().get(reqwest::header::CONTENT_TYPE) {
        let value = content_type.to_str().unwrap_or_default();
        let lower = value.to_ascii_lowercase();
        ensure!(
            lower.contains("text/html") || lower.contains("application/xhtml+xml"),
            "链接不是网页文章（Content-Type: {value}）"
        );
    }
    let final_url = response.url().clone();
    validate_web_url(final_url.as_str()).context("重定向后的地址不安全")?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 32 * 1024];
    loop {
        check_cancel(cancel)?;
        let read = response.read(&mut buffer).context("读取网页失败")?;
        if read == 0 {
            break;
        }
        ensure!(bytes.len() + read <= MAX_HTML_BYTES, "网页过大，无法导入");
        bytes.extend_from_slice(&buffer[..read]);
    }
    check_cancel(cancel)?;
    let html = String::from_utf8_lossy(&bytes);
    build_epub_from_html(lib, &html, final_url.as_str(), true, cancel)
}
