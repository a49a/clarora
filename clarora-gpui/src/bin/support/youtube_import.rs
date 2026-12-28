use anyhow::{Context, Result, ensure};
use clarora_gpui::{data::Library, process, video_source};
use serde_json::{Value, json};
#[cfg(unix)]
use std::fs;

const CANONICAL: &str = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
const DOUYIN: &str = "https://www.douyin.com/video/7607104129969849061";

pub fn run(lib: &Library, results: &mut Vec<Value>) -> Result<()> {
    social_links()?;
    facebook_links(results)?;
    instagram_links(results)?;
    let text = "分享 https://youtu.be/jNQXAC9IVRw?t=42";
    ensure!(
        process::normalize_youtube(text)? == CANONICAL,
        "短链接规范化失败"
    );
    for input in [
        "https://www.youtube.com/watch?v=jNQXAC9IVRw",
        "https://m.youtube.com/watch?list=RD123&v=jNQXAC9IVRw",
        "https://music.youtube.com/watch?v=jNQXAC9IVRw&list=RD123",
        "https://www.youtube.com/shorts/jNQXAC9IVRw/",
        "https://www.youtube.com/live/jNQXAC9IVRw?si=abc",
        "https://www.youtube.com/embed/jNQXAC9IVRw",
        "https://www.youtube-nocookie.com/embed/jNQXAC9IVRw",
        "https://www.youtube.com/watch/?v=jNQXAC9IVRw#t=10",
        "https://youtu.be/jNQXAC9IVRw，",
    ] {
        ensure!(
            process::normalize_youtube(input)? == CANONICAL,
            "YouTube 链接规范化失败：{input}"
        );
    }
    for input in [
        "https://www.youtube.com/playlist?list=PL123",
        "https://www.youtube.com/watch?v=short",
        "https://www.youtube.com/watch?list=PL123",
        "https://www.youtube.com/channel/UC123",
        "https://www.youtube.com.evil.test/watch?v=jNQXAC9IVRw",
        "http://www.youtube.com/watch?v=jNQXAC9IVRw",
        "https://youtu.be/",
        "https://www.bilibili.com/video/BV1xx411c7mD",
    ] {
        ensure!(
            process::normalize_youtube(input).is_err(),
            "无效 YouTube 输入未拒绝：{input}"
        );
    }
    ensure!(
        process::normalize_bilibili("https://youtu.be/jNQXAC9IVRw").is_err(),
        "bilibili 校验接受了 YouTube 链接"
    );
    ensure!(
        process::normalize_douyin(
            "7.43 复制打开抖音，看看【示例】 https://v.douyin.com/f-QpBB_oD9Y/ 复制此链接"
        )? == "https://v.douyin.com/f-QpBB_oD9Y/",
        "抖音分享文案规范化失败"
    );
    ensure!(
        matches!(process::normalize_video_link(DOUYIN)?, process::VideoLink::External(process::VideoSource::Douyin, link) if link == DOUYIN)
            && matches!(process::normalize_video_link(CANONICAL)?, process::VideoLink::External(process::VideoSource::YouTube, link) if link == CANONICAL)
            && matches!(process::normalize_video_link("BV1xx411c7mD")?, process::VideoLink::Bilibili(link) if link.ends_with("BV1xx411c7mD"))
            && process::normalize_video_link("https://www.douyin.com/note/7607104129969849061")
                .is_err_and(|e| e.to_string().contains("图文")),
        "导入弹窗没有分派到正确的视频平台"
    );
    for input in [
        "https://www.douyin.com/video/7607104129969849061",
        "https://douyin.com/video/7607104129969849061/?previous_page=app_code_link",
        "https://m.douyin.com/share/video/7607104129969849061/?region=CN",
        "https://www.iesdouyin.com/share/video/7607104129969849061/",
        "https://www.douyin.com/discover?modal_id=7607104129969849061",
        "7607104129969849061",
    ] {
        ensure!(
            process::normalize_douyin(input)? == DOUYIN,
            "抖音链接规范化失败：{input}"
        );
    }
    ensure!(
        process::normalize_tiktok("https://vm.tiktok.com/ZMfixture/")?
            == "https://vm.tiktok.com/ZMfixture/"
            && process::normalize_tiktok("https://vt.tiktok.com/ZMfixture/")?
                == "https://vt.tiktok.com/ZMfixture/"
            && process::normalize_tiktok("7607104129969849062")?
                == "https://www.tiktok.com/@_/video/7607104129969849062",
        "TikTok 短链接/编号规范化失败"
    );
    for input in [
        "https://www.tiktok.com/@fixture/video/7607104129969849062",
        "https://m.tiktok.com/@fixture/video/7607104129969849062/?is_from_webapp=1",
        "https://www.tiktok.com/video/7607104129969849062",
        "https://www.tiktok.com/t/7607104129969849062/",
    ] {
        let normalized = process::normalize_tiktok(input)?;
        ensure!(
            normalized.ends_with("/video/7607104129969849062"),
            "TikTok 链接规范化失败：{input}"
        );
    }
    ensure!(
        matches!(
            process::normalize_video_link(
                "https://www.tiktok.com/@fixture/video/7607104129969849062"
            )?,
            process::VideoLink::External(process::VideoSource::TikTok, _)
        ),
        "TikTok 链接没有分派到 TikTok"
    );
    // Bare numeric IDs are ambiguous between Douyin and TikTok. The generic
    // import keeps the historical Douyin behavior and must not silently pick
    // TikTok for the same digits.
    ensure!(
        matches!(
            process::normalize_video_link("7607104129969849062")?,
            process::VideoLink::External(process::VideoSource::Douyin, _)
        ),
        "裸数字 ID 未保持抖音兼容分派"
    );
    for input in [
        "https://www.tiktok.com/@fixture",
        "https://www.tiktok.com/@fixture/video/short",
        "https://vm.tiktok.com/",
        "https://www.tiktok.com.evil.test/@fixture/video/7607104129969849062",
        "http://www.tiktok.com/@fixture/video/7607104129969849062",
        "https://www.youtube.com/watch?v=jNQXAC9IVRw",
    ] {
        ensure!(
            process::normalize_tiktok(input).is_err(),
            "无效 TikTok 输入未拒绝：{input}"
        );
    }
    for input in [
        "https://www.douyin.com/note/7607104129969849061",
        "https://www.iesdouyin.com/share/note/7607104129969849061/",
        "https://www.douyin.com/user/MS4wLjABAAAA",
        "https://v.douyin.com/",
        "https://v.douyin.com/share/extra/",
        "https://www.douyin.com.evil.test/video/7607104129969849061",
        "http://www.douyin.com/video/7607104129969849061",
        "https://www.douyin.com/video/short",
        "https://www.youtube.com/watch?v=jNQXAC9IVRw",
    ] {
        ensure!(
            process::normalize_douyin(input).is_err(),
            "无效抖音输入未拒绝：{input}"
        );
    }
    let auth = anyhow::anyhow!(
        "ERROR: [youtube] fixture: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies"
    );
    ensure!(
        process::should_prompt_video_auth(None, &auth)
            && !process::should_prompt_video_auth(Some(process::YoutubeBrowser::Firefox), &auth),
        "登录来源只能在尚未尝试浏览器时询问"
    );
    results.push(json!({
        "workflow": "YouTube 登录验证在首次失败时提示，Firefox 重试失败时不循环",
        "passed": true
    }));
    ensure!(
        !process::should_prompt_video_auth(
            None,
            &anyhow::anyhow!("ERROR: [youtube] fixture: Private video"),
        ),
        "普通下载失败被误判为登录验证"
    );
    use process::YoutubeBrowser;
    ensure!(
        YoutubeBrowser::from_id("firefox") == Some(YoutubeBrowser::Firefox)
            && YoutubeBrowser::from_id("bogus").is_none(),
        "浏览器标识解析错误"
    );
    #[cfg(windows)]
    {
        ensure!(
            process::YOUTUBE_BROWSERS
                == [
                    YoutubeBrowser::Firefox,
                    YoutubeBrowser::Chrome,
                    YoutubeBrowser::Edge,
                    YoutubeBrowser::Brave,
                    YoutubeBrowser::Vivaldi,
                ]
                && ["chrome", "edge", "brave", "vivaldi"]
                    .into_iter()
                    .all(|id| YoutubeBrowser::from_id(id).is_some())
                && YoutubeBrowser::from_id("safari").is_none(),
            "Windows 应推荐 Firefox、保留其他可选浏览器并排除 Safari"
        );
        let error = process::download_youtube_with(
            &lib.root,
            CANONICAL,
            Some(YoutubeBrowser::Safari),
            &process::cancel_token(),
        )
        .expect_err("Windows 接受了 Safari 登录会话");
        ensure!(
            error.to_string().contains("Safari") && error.to_string().contains("Firefox"),
            "Windows 不支持的浏览器缺少替代方案"
        );
        results.push(json!({
            "workflow": "Windows 优先显示 Firefox，并保留 Chrome、Edge、Brave、Vivaldi",
            "passed": true,
        }));
    }
    #[cfg(not(windows))]
    ensure!(
        YoutubeBrowser::from_id("chrome") == Some(YoutubeBrowser::Chrome),
        "Chrome 浏览器标识解析错误"
    );

    subtitle_track(lib, results)?;
    #[cfg(unix)]
    fixture_download(lib, results)?;

    if let Ok(link) = std::env::var("CLARORA_DOUYIN_LIVE_VIDEO") {
        live_douyin(lib, &link, results)?;
    }
    for (source, env) in [
        (process::VideoSource::Weibo, "CLARORA_WEIBO_LIVE_VIDEO"),
        (process::VideoSource::X, "CLARORA_X_LIVE_VIDEO"),
        (
            process::VideoSource::Facebook,
            "CLARORA_FACEBOOK_LIVE_VIDEO",
        ),
        (
            process::VideoSource::Instagram,
            "CLARORA_INSTAGRAM_LIVE_REEL",
        ),
        (
            process::VideoSource::Instagram,
            "CLARORA_INSTAGRAM_LIVE_POST",
        ),
    ] {
        if let Ok(link) = std::env::var(env) {
            live_social_video(lib, source, &link, results)?;
        }
    }

    results.push(json!({
        "workflow":"视频链接分派与规范化、图文和播放列表拒绝、YouTube Cookie 重试及失败清理",
        "passed":true
    }));
    Ok(())
}

fn subtitle_track(lib: &Library, results: &mut Vec<Value>) -> Result<()> {
    let directory = lib.root.join("downloads/subtitle-track");
    std::fs::create_dir_all(&directory)?;
    let video = directory.join("Lesson [fixture].mp4");
    std::fs::write(&video, b"video")?;
    std::fs::write(
        directory.join("Lesson [fixture].zh-Hans.srt"),
        "1\n00:00:01,000 --> 00:00:02,500\n中文字幕\n",
    )?;
    std::fs::write(
        directory.join("Lesson [fixture].en.srt"),
        "1\n00:00:01,000 --> 00:00:02,500\nPlatform subtitle.\n",
    )?;
    std::fs::write(
        directory.join("Lesson [fixture].extra.en.srt"),
        "1\n00:00:01,000 --> 00:00:02,500\nAnother video subtitle.\n",
    )?;
    let track = process::downloaded_subtitle(&video).context("未找到视频自带字幕")?;
    ensure!(
        track.file_name().and_then(|name| name.to_str()) == Some("Lesson [fixture].en.srt"),
        "没有优先选择当前视频的英文字幕：{}",
        track.display()
    );
    let plain = directory.join("Lesson.mp4");
    std::fs::write(&plain, b"video")?;
    std::fs::write(
        directory.join("Lesson.extra.en.srt"),
        "1\n00:00:01,000 --> 00:00:02,500\nWrong video.\n",
    )?;
    std::fs::write(directory.join("Lesson.en.mkv"), b"other video")?;
    std::fs::write(
        directory.join("Lesson.en.srt"),
        "1\n00:00:01,000 --> 00:00:02,500\nSibling video.\n",
    )?;
    ensure!(
        process::downloaded_subtitle(&plain).is_none(),
        "同前缀 MKV 的字幕被误选：{:?}",
        process::downloaded_subtitle(&plain)
    );
    std::fs::remove_file(directory.join("Lesson.en.mkv"))?;
    std::fs::write(directory.join("Lesson.en.mp4"), b"other video")?;
    ensure!(
        process::downloaded_subtitle(&plain).is_none(),
        "同前缀 MP4 的字幕被误选：{:?}",
        process::downloaded_subtitle(&plain)
    );
    let course = directory.join("Course.mp4");
    std::fs::write(&course, b"video")?;
    std::fs::write(
        directory.join("Course.zh-Hans.srt"),
        "1\n00:00:01,000 --> 00:00:02,500\n中文字幕\n",
    )?;
    std::fs::write(
        directory.join("Course.en-US.srt"),
        "1\n00:00:01,000 --> 00:00:02,500\nEnglish subtitle.\n",
    )?;
    ensure!(
        process::downloaded_subtitle(&course)
            .is_some_and(|track| track.file_name().and_then(|name| name.to_str())
                == Some("Course.en-US.srt")),
        "en-US 字幕没有按主语言优先于中文"
    );
    let cues = clarora_gpui::subtitles::parse(&std::fs::read_to_string(&track)?);
    ensure!(
        cues.len() == 1 && cues[0].text == "Platform subtitle.",
        "下载字幕解析错误"
    );
    clarora_gpui::video_subtitles::save(lib, &video, &cues, &process::cancel_token())?;
    let loaded = clarora_gpui::video_subtitles::load(lib, &video)?;
    ensure!(
        loaded.len() == cues.len()
            && loaded[0].start == cues[0].start
            && loaded[0].end == cues[0].end
            && loaded[0].text == cues[0].text,
        "下载字幕没有进入视频字幕缓存"
    );
    results.push(json!({
        "workflow":"平台自带字幕：优先英文轨道、解析并写入视频字幕缓存",
        "passed":true,
        "track":track,
        "cues":cues.len()
    }));
    Ok(())
}

fn social_links() -> Result<()> {
    use process::VideoSource::{Weibo, X};
    for (input, source, expected) in [
        (
            "微博 https://m.weibo.cn/status/FBqgOmDxO?source=share，转发",
            Weibo,
            "https://weibo.com/0/FBqgOmDxO",
        ),
        (
            "https://weibo.com/5926682210/FBqgOmDxO",
            Weibo,
            "https://weibo.com/0/FBqgOmDxO",
        ),
        (
            "https://www.weibo.com/2/detail/5037296838246572",
            Weibo,
            "https://weibo.com/0/5037296838246572",
        ),
        (
            "https://video.weibo.com/show?from=share&fid=1034%3A5037296697933885",
            Weibo,
            "https://weibo.com/tv/show/1034:5037296697933885",
        ),
        (
            "https://weibo.com/tv/show/1034%3A5037296697933885/",
            Weibo,
            "https://weibo.com/tv/show/1034:5037296697933885",
        ),
        (
            "分享 http://t.cn/A6aerGsM。",
            Weibo,
            "https://t.cn/A6aerGsM",
        ),
        (
            "https://x.com/jcarlos2001/status/2103382268051964103?s=20",
            X,
            "https://x.com/i/web/status/2103382268051964103",
        ),
        (
            "https://mobile.twitter.com/jcarlos2001/status/2103382268051964103",
            X,
            "https://x.com/i/web/status/2103382268051964103",
        ),
        (
            "https://x.com/i/status/2103382268051964103/video/2?s=20",
            X,
            "https://x.com/i/web/status/2103382268051964103/video/2",
        ),
        ("https://t.co/vZ4mR6x7Iv", X, "https://t.co/vZ4mR6x7Iv"),
    ] {
        ensure!(
            matches!(process::normalize_video_link(input)?, process::VideoLink::External(actual_source, link)
                if actual_source == source && link == expected),
            "微博或 X 的分享链接未正确分派与规范化：{input}"
        );
    }
    for input in [
        "https://x.com/jcarlos2001",
        "https://x.com/i/spaces/123",
        "https://x.com/user/status/20/photo/1",
        "https://x.com/user/status/20/video/0",
        "https://x.com@other.invalid/user/status/20",
        "https://member@x.com/user/status/20",
        "https://weibo.com.evil.test/tv/show/1034:5037296697933885",
        "https://weibo.com/u/5926682210",
        "https://video.weibo.com/show?fid=not-a-video",
        "https://t.cn/A6aerGsM/extra",
    ] {
        ensure!(
            process::normalize_video_link(input).is_err(),
            "输入不是受支持的单条作品链接：{input}"
        );
    }
    Ok(())
}

fn facebook_links(results: &mut Vec<Value>) -> Result<()> {
    use clarora_gpui::video_source::{Origin, Platform};
    use process::{VideoLink, VideoSource};

    let canonical = "https://www.facebook.com/watch/?v=1000001";
    let origin = Origin::parse_url(canonical)?;
    ensure!(origin.platform == Platform::Facebook && origin.id == "1000001");
    for input in [
        canonical,
        "Facebook 分享 https://m.facebook.com/watch/?ref=sharing&v=1000001。",
        "https://www.facebook.com/reel/1000001/?mibextid=fixture",
        "https://www.facebook.com/fixture/videos/1000001/",
        "https://www.facebook.com/fixture/videos/title/1000001",
        "https://www.facebook.com/video.php?video_id=1000001",
    ] {
        ensure!(
            matches!(process::normalize_video_link(input)?, VideoLink::External(VideoSource::Facebook, link) if link == canonical)
                && Origin::parse_url(input)?.source_key() == origin.source_key(),
            "Facebook 视频未正确解析或未使用统一来源：{input}"
        );
    }
    for (input, expected) in [
        (
            "https://fb.watch/short_1/?mibextid=fixture",
            "https://fb.watch/short_1/",
        ),
        (
            "https://m.facebook.com/share/v/Vid1/?mibextid=fixture",
            "https://www.facebook.com/share/v/Vid1/",
        ),
        (
            "https://www.facebook.com/share/r/Reel1/",
            "https://www.facebook.com/share/r/Reel1/",
        ),
        (
            "https://www.facebook.com/share/p/Post1/",
            "https://www.facebook.com/share/p/Post1/",
        ),
    ] {
        ensure!(
            matches!(process::normalize_video_link(input)?, VideoLink::External(VideoSource::Facebook, link) if link == expected)
                && Origin::parse_url(input).is_err(),
            "Facebook 分享链接未正确解析，或未经展开就创建了来源：{input}"
        );
    }
    for input in [
        "https://www.facebook.com/fixture",
        "https://www.facebook.com/reels/",
        "https://www.facebook.com/share/v/",
        "https://www.facebook.com/share/v/Id/extra",
        "https://fb.watch/",
        "https://www.facebook.com/watch/?v=1000001&video_id=1000002",
        "https://www.facebook.com/watch/?v=nonvideo",
        "https://www.facebook.com/reel/0",
        "https://facebook.com.evil.test/reel/1000001",
        "https://login@www.facebook.com/reel/1000001",
        "https://www.facebook.com:8443/reel/1000001",
        "https://www.facebook.com/l.php?u=https://example.com/",
    ] {
        ensure!(
            process::normalize_video_link(input).is_err(),
            "无效 Facebook 链接：{input}"
        );
    }
    let cancel = process::cancel_token();
    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    ensure!(process::resolve_video_link("https://fb.watch/short_1/", &cancel).is_err());
    results.push(json!({"workflow":"Facebook 链接路由、稳定来源、短链预检和取消","passed":true}));
    Ok(())
}

fn instagram_links(results: &mut Vec<Value>) -> Result<()> {
    use process::VideoSource::Instagram;

    let canonical = "https://www.instagram.com/p/Reel_Qa-1/";
    let origin = video_source::Origin::parse_url(canonical)?;
    ensure!(origin.platform == video_source::Platform::Instagram && origin.id == "Reel_Qa-1");
    for input in [
        canonical,
        "分享 https://instagram.com/reel/Reel_Qa-1/?igsh=example。",
        "https://m.instagram.com/reels/Reel_Qa-1/",
        "https://www.instagram.com/creator.abc/reel/Reel_Qa-1/",
    ] {
        ensure!(
            matches!(process::resolve_video_link(input, &process::cancel_token())?, process::VideoLink::External(Instagram, link) if link == canonical)
                && video_source::Origin::parse_url(input)?.source_key() == origin.source_key(),
            "Instagram 链接未正确规范化：{input}"
        );
    }
    ensure!(
        video_source::Origin::parse_url("https://www.instagram.com/p/reel_qa-1/")?.source_key()
            != origin.source_key(),
        "Instagram 视频短码大小写不可合并"
    );
    for input in [
        "https://www.instagram.com/",
        "https://www.instagram.com/creator/",
        "https://www.instagram.com/stories/creator/123/",
        "https://www.instagram.com/reels/audio/123/",
        "https://www.instagram.com/share/reel/AbCd/",
        "https://www.instagram.com/p/",
        "https://www.instagram.com/p/%2e%2e/",
        "https://www.instagram.com/p/invalid%2Fcode/",
        "https://www.instagram.com/p/Valid1/extra",
        "https://instagram.com.evil.test/p/Valid1/",
        "https://user@www.instagram.com/p/Valid1/",
        "https://www.instagram.com:8443/p/Valid1/",
    ] {
        ensure!(
            process::normalize_video_link(input).is_err(),
            "无效 Instagram 链接：{input}"
        );
    }
    results.push(
        json!({"workflow":"Instagram Reel／视频帖路由、短码大小写、无效链接拒绝","passed":true}),
    );
    Ok(())
}

#[cfg(unix)]
fn download_fixtures(library: &Library) -> Result<std::path::PathBuf> {
    use std::time::Duration;

    let folder = library.root.join("download-fixtures");
    fs::create_dir_all(&folder)?;
    let specs: [(&str, &[&str]); 4] = [
        (
            "video.mp4",
            &[
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=96x64:rate=4:duration=1",
                "-an",
                "-c:v",
                "libx264",
            ],
        ),
        (
            "video-and-audio.mp4",
            &[
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=96x64:rate=4:duration=1",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
                "-shortest",
            ],
        ),
        (
            "audio.mp4",
            &[
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-vn",
                "-c:a",
                "aac",
            ],
        ),
        (
            "cover.mp4",
            &[
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-f",
                "lavfi",
                "-i",
                "color=red:s=64x64:r=1",
                "-map",
                "0:a",
                "-map",
                "1:v",
                "-c:a",
                "aac",
                "-c:v",
                "mjpeg",
                "-frames:v",
                "1",
                "-disposition:v",
                "attached_pic",
            ],
        ),
    ];
    std::thread::scope(|scope| -> Result<()> {
        let handles: Vec<_> = specs
            .into_iter()
            .map(|(file, args)| {
                let dest = folder.join(file);
                scope.spawn(move || {
                    crate::fixtures::ffmpeg_fixture(args, &dest, Duration::from_secs(15))
                })
            })
            .collect();
        for handle in handles {
            handle
                .join()
                .map_err(|_| anyhow::anyhow!("youtube fixture thread panicked"))??;
        }
        Ok(())
    })?;
    Ok(folder)
}

#[cfg(unix)]
fn fixture_download(lib: &Library, results: &mut Vec<Value>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let tools = std::env::current_exe()?
        .parent()
        .context("E2E 可执行文件缺少目录")?
        .join("tools");
    let tools_existed = tools.exists();
    fs::create_dir_all(&tools)?;
    let yt = tools.join("yt-dlp");
    let marker = tools.join(".clarora-yt-dlp-fixture");
    ensure!(
        !yt.exists(),
        "测试工具目录已有 yt-dlp，拒绝覆盖：{}",
        yt.display()
    );
    let fixtures = download_fixtures(lib)?;
    let video_bytes = fs::read(fixtures.join("video.mp4"))?;
    let script = r#"#!/bin/sh
set -eu
marker="$(dirname "$0")/.clarora-yt-dlp-fixture"
[ -f "$marker" ] || exit 3
fixtures="$(cat "$marker")"
dir=""
browser=""
prev=""
for arg in "$@"; do
    if [ "$prev" = "--paths" ]; then
        dir="$arg"
    fi
    if [ "$prev" = "--cookies-from-browser" ]; then
        [ -z "$browser" ] || exit 6
        browser="$arg"
    fi
    prev="$arg"
done
[ -n "$dir" ] || exit 4
name="Example video [jNQXAC9IVRw].mp4"
fixture="video.mp4"
case "$*" in
    *'/0/1000001'|*'/status/1000001'*)
        case "$*" in
            *'--cookies-from-browser '*) echo "unexpected browser cookies" >&2; exit 9 ;;
        esac
        case "$*" in
            *'--playlist-items 1 '*'--use-extractors Weibo,WeiboVideo '*) name="Weibo fixture [1000001].mp4" ;;
            *'--playlist-items 1 '*'--use-extractors twitter,twitter:amplify '*'twitter:api=syndication '*) name="X fixture [1000001].mp4" ;;
            *'--playlist-items 1 '*'--use-extractors twitter,twitter:amplify '*)
                echo "ERROR: [twitter] 1000001: Failed to parse JSON" >&2
                exit 8 ;;
            *) echo "expected a single platform video" >&2; exit 6 ;;
        esac ;;
    *'www.facebook.com/watch/?v=1000001')
        case "$*" in
            *'--cookies-from-browser '*) echo "unexpected browser cookies" >&2; exit 9 ;;
            *'--playlist-items 1 '*'--use-extractors facebook '*) name="Facebook fixture [1000001].mp4" ;;
            *) echo "expected a single Facebook video" >&2; exit 6 ;;
        esac ;;
    *'www.facebook.com/watch/?v=1000002')
        echo "ERROR: [facebook] 1000002: Cannot parse data. This video may require login." >&2
        exit 8 ;;
    *'www.facebook.com/watch/?v=1000003'|*'bilibili.com/video/BV1xx411c7mD') fixture="audio.mp4" ;;
    *'www.facebook.com/watch/?v=1000004') fixture="cover.mp4" ;;
    *'www.instagram.com/p/Reel_Qa-1/')
        case "$*" in
            *'--cookies-from-browser '*) echo "unexpected browser cookies" >&2; exit 9 ;;
            *'--use-extractors Instagram '*'bv[ext=mp4]'*|*'bv[ext=mp4]'*'--use-extractors Instagram '*) name="Instagram fixture [Reel_Qa-1].mp4" ;;
            *) echo "expected Instagram extractor and silent video fallback" >&2; exit 6 ;;
        esac ;;
    *'www.instagram.com/p/Image_Qa-2/')
        echo "ERROR: [Instagram] Image_Qa-2: There is no video in this post" >&2
        exit 8 ;;
    *'www.instagram.com/p/Login_Qa-3/')
        echo "ERROR: [Instagram] Login_Qa-3: The webpage request was redirected to the login page" >&2
        exit 8 ;;
    *'/status/1000002')
        echo "ERROR: [twitter] 1000002: No video could be found in this tweet" >&2
        exit 8 ;;
    *CONCURRENT1*)
        if mkdir "$marker.race" 2>/dev/null; then
            file="$dir/Example video [CONCURRENT1].mp4"
            printf 'unfinished video' > "$file"
            touch "$marker.race/started"
            while [ ! -f "$marker.race/release" ]; do sleep 0.02; done
            exit 8
        fi ;;
    *PROGRESS001)
        case "$*" in
            *'--progress --newline --progress-template '*)
                ;;
            *) echo "expected streaming progress arguments" >&2; exit 6 ;;
        esac
        printf 'clarora-progress|vtt|NA|NA|32|64|NA\n'
        printf 'clarora-progress|mp4|avc1|aac|bad|64|NA\n'
        printf 'clarora-progress|webm|vp9|none|25|100|NA\r\n'
        tries=0
        while [ ! -f "$marker.release" ] && [ "$tries" -lt 400 ]; do
            tries=$((tries + 1))
            sleep 0.02
        done
        [ -f "$marker.release" ] || exit 6
        printf 'clarora-progress|mp4|none|mp4a|2|NA|NA\n'
        sleep 0.3
        printf 'clarora-progress|webm|none|opus|5|NA|10.4\n'
        printf 'clarora-finalizing|Merger|started\n' >&2 ;;
    *AUTHFIXTURE*|*FIREFOXAUTH*)
        case "$*" in
            *FIREFOXAUTH) [ "$browser" = firefox ] || exit 6 ;;
            *) [ -z "$browser" ] || exit 6 ;;
        esac
        echo "ERROR: [youtube] fixture: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication." >&2
        exit 7 ;;
    *SUBTLSGOOD1|*SUBTLSNONE1|*SUBTLSMUTE1|*VIDTLSFAIL1)
        [ "$browser" = firefox ] || exit 6
        echo 'ERROR: [download] Got error: curl: (35) BoringSSL SSL_connect: Connection closed abruptly' >&2
        case "$*" in
            *VIDTLSFAIL1) ;;
            *) echo 'WARNING: Skipping embedding en subtitle because the file is missing' >&2 ;;
        esac
        case "$*" in
            *SUBTLSNONE1) ;;
            *SUBTLSMUTE1)
                file="$dir/Subtitle fixture.mp4"
                cp "$fixtures/video.mp4" "$file"
                printf '"%s"\n' "$file" ;;
            *)
                file="$dir/Subtitle fixture.mp4"
                cp "$fixtures/video-and-audio.mp4" "$file"
                printf '"%s"\n' "$file" ;;
        esac
        exit 1 ;;
    *EJSFAILURE1*)
        [ "$browser" = firefox ] || exit 6
        echo "WARNING: [youtube] EJSFAILURE1: n challenge solving failed" >&2
        echo "ERROR: [youtube] EJSFAILURE1: Requested format is not available" >&2
        exit 7 ;;
    *COOKIEFIXTU*)
        [ "$browser" = edge ] || { echo "expected --cookies-from-browser edge" >&2; exit 6; } ;;
    *EDGECOPY001*|*EDGEDPAPI01*|*EDGENOFILE1*|*EDGEPRIVATE|*CHROMECOPY1*)
        case "$*" in
            *CHROMECOPY1) [ "$browser" = chrome ] || exit 6 ;;
            *) [ "$browser" = edge ] || exit 6 ;;
        esac
        case "$*" in
            *EDGECOPY001|*CHROMECOPY1) echo "ERROR: Could not copy Chrome cookie database." >&2 ;;
            *EDGEDPAPI01) echo "ERROR: Failed to decrypt with DPAPI." >&2 ;;
            *EDGENOFILE1) echo 'FileNotFoundError: could not find edge cookies database in "fixture"' >&2 ;;
            *EDGEPRIVATE) echo "ERROR: [youtube] EDGEPRIVATE: Private video" >&2 ;;
        esac
        exit 7 ;;
    *FAILFIXTURE*) exit 5 ;;
esac
file="$dir/$name"
cp "$fixtures/$fixture" "$file"
printf '"%s"\n' "$file"
"#;
    let outcome = (|| -> Result<()> {
        fs::write(&yt, script)?;
        fs::set_permissions(&yt, fs::Permissions::from_mode(0o755))?;
        fs::write(&marker, fixtures.to_string_lossy().as_bytes())?;
        let downloads = lib.root.join("downloads");
        let before = fs::read_dir(&downloads)
            .map(|entries| entries.count())
            .unwrap_or(0);
        let path = process::download_youtube(
            &lib.root,
            "https://youtu.be/jNQXAC9IVRw",
            &process::cancel_token(),
        )?;
        ensure!(
            path.starts_with(&downloads)
                && path.file_name().and_then(|name| name.to_str())
                    == Some("Example video [jNQXAC9IVRw].mp4"),
            "下载结果路径错误：{}",
            path.display()
        );
        ensure!(fs::read(&path)? == video_bytes, "下载结果内容错误");
        let mut videos = clarora_gpui::video_library::Collection::load(lib)?;
        let ids = videos.add(std::slice::from_ref(&path), None)?;
        ensure!(
            videos.select(&ids[0])?.title == "Example video",
            "YouTube 收藏标题错误"
        );
        let after = fs::read_dir(&downloads)?.count();
        ensure!(after == before + 1, "下载目录未新增");
        let cache = downloads.join("remote-youtube");
        let cached = fs::read_dir(&cache)?.count();
        ensure!(cached == 2, "YouTube 缓存缺少已完成目录或锁文件");
        // The UI must receive byte progress while yt-dlp is still running.
        // Subtitles and malformed lines should never replace media progress.
        use process::VideoDownloadProgress::{Downloading, Finalizing};
        let release_path = tools.join(".clarora-yt-dlp-fixture.release");
        if release_path.exists() {
            fs::remove_file(&release_path)?;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let root = lib.root.join("live-progress");
        let worker = std::thread::spawn(move || {
            process::download_external_with_progress(
                process::VideoSource::YouTube,
                &root,
                "https://youtu.be/PROGRESS001",
                None,
                &process::cancel_token(),
                move |event| {
                    let _ = tx.send(event);
                },
            )
        });
        let first = rx.recv_timeout(std::time::Duration::from_secs(5));
        let release = fs::write(&release_path, "");
        let remaining = rx.into_iter().collect::<Vec<_>>();
        let (progress_path, _) = worker
            .join()
            .map_err(|_| anyhow::anyhow!("progress worker panicked"))??;
        release?;
        ensure!(progress_path.is_file());
        ensure!(
            first?
                == Downloading {
                    audio: false,
                    downloaded: 25,
                    total: Some(100)
                }
        );
        ensure!(
            remaining
                .iter()
                .filter(|event| **event == Finalizing)
                .count()
                == 1
        );
        ensure!(
            remaining
                .into_iter()
                .filter(|event| *event != Finalizing)
                .collect::<Vec<_>>()
                == [
                    Downloading {
                        audio: true,
                        downloaded: 2,
                        total: None
                    },
                    Downloading {
                        audio: true,
                        downloaded: 5,
                        total: Some(11)
                    },
                ],
            "wrong download progress events"
        );

        results.push(json!({
            "workflow": "YouTube 下载期间实时报告视频、音轨和合并阶段",
            "passed": true,
            "file": progress_path,
        }));
        let auth_error = process::download_youtube(
            &lib.root,
            "https://youtu.be/AUTHFIXTURE",
            &process::cancel_token(),
        )
        .unwrap_err();
        ensure!(
            process::should_prompt_video_auth(None, &auth_error),
            "未识别 YouTube 登录验证错误"
        );
        ensure!(
            fs::read_dir(&cache)?.count() == cached,
            "登录验证失败未清理临时目录"
        );
        let firefox = process::YoutubeBrowser::Firefox;
        let retry_error = process::download_external_reported(
            process::VideoSource::YouTube,
            &lib.root,
            "https://youtu.be/FIREFOXAUTH",
            Some(firefox),
            &process::cancel_token(),
        )
        .expect_err("Firefox 登录被 YouTube 拒绝时不能报告成功");
        let retry_detail = format!("{retry_error:#}");
        ensure!(
            retry_detail.contains("已用 Firefox 重试")
                && retry_detail.contains("Sign in to confirm")
                && !process::should_prompt_video_auth(Some(firefox), &retry_error)
                && fs::read_dir(&cache)?.count() == cached,
            "Firefox 重试失败应保留原因并清理临时目录：{retry_detail}"
        );
        let ejs_error = process::download_external_reported(
            process::VideoSource::YouTube,
            &lib.root,
            "https://youtu.be/EJSFAILURE1",
            Some(process::YoutubeBrowser::Firefox),
            &process::cancel_token(),
        )
        .unwrap_err();
        let ejs_detail = format!("{ejs_error:#}");
        ensure!(
            ejs_detail.contains("JavaScript 挑战")
                && ejs_detail.contains("n challenge solving failed")
                && !process::should_prompt_video_auth(None, &ejs_error)
                && fs::read_dir(&cache)?.count() == cached,
            "挑战失败应提供诊断、保留工具错误并清理临时目录：{ejs_detail}"
        );
        let (cookie_path, used_browser) = process::download_external_reported(
            process::VideoSource::YouTube,
            &lib.root,
            "https://youtu.be/COOKIEFIXTU",
            Some(process::YoutubeBrowser::Edge),
            &process::cancel_token(),
        )?;
        ensure!(
            used_browser
                && cookie_path.is_file()
                && cookie_path.starts_with(downloads.join("remote-youtube")),
            "浏览器 Cookie 重试结果错误"
        );
        ensure!(
            fs::read_dir(&cache)?.count() == cached + 1,
            "Cookie 重试未使用独立缓存"
        );
        let subtitle_root = lib.root.join("subtitle-download-recovery");
        let subtitle_cache = subtitle_root.join("downloads/remote-youtube");
        let recover_subtitles = |id| {
            process::download_external_reported(
                process::VideoSource::YouTube,
                &subtitle_root,
                &format!("https://youtu.be/{id}"),
                Some(firefox),
                &process::cancel_token(),
            )
        };
        let (subtitle_video, credentials) = recover_subtitles("SUBTLSGOOD1")?;
        ensure!(
            credentials
                && fs::read(&subtitle_video)? == fs::read(fixtures.join("video-and-audio.mp4"))?,
            "字幕失败后没有保留已完成的音视频文件"
        );
        video_source::stamp_path(
            &subtitle_video,
            &video_source::Origin::parse_url("https://youtu.be/SUBTLSGOOD1")?,
        );
        ensure!(
            recover_subtitles("SUBTLSGOOD1")? == (subtitle_video, false),
            "字幕降级后的音视频缓存不能复用"
        );
        for id in ["SUBTLSNONE1", "SUBTLSMUTE1", "VIDTLSFAIL1"] {
            let error = recover_subtitles(id).expect_err("未验证的结果不能视为下载成功");
            ensure!(
                format!("{error:#}").contains("SSL_connect")
                    && fs::read_dir(&subtitle_cache)?.count() == 2,
                "应保留下载器错误且清理暂存目录：{id} {error:#}"
            );
        }
        results.push(json!({
            "workflow":"YouTube 字幕连接失败时保留已合并的音视频，真正的失败不能发布",
            "passed":true
        }));
        let cookie_failures = [
            (
                "EDGECOPY001",
                process::YoutubeBrowser::Edge,
                "完全退出 Edge",
            ),
            (
                "EDGEDPAPI01",
                process::YoutubeBrowser::Edge,
                "Edge 的 Cookie 无法解密",
            ),
            (
                "EDGENOFILE1",
                process::YoutubeBrowser::Edge,
                "未找到 Edge 的 Cookie",
            ),
            (
                "EDGEPRIVATE",
                process::YoutubeBrowser::Edge,
                "Private video",
            ),
            (
                "CHROMECOPY1",
                process::YoutubeBrowser::Chrome,
                "完全退出 Chrome",
            ),
        ]
        .into_iter()
        .map(|(id, browser, expected)| -> Result<Value> {
            let error = process::download_youtube_with(
                &lib.root,
                &format!("https://youtu.be/{id}"),
                Some(browser),
                &process::cancel_token(),
            )
            .expect_err("Cookie 失败被当作下载成功");
            let message = format!("{error:#}");
            ensure!(
                message.contains(expected)
                    && (browser != process::YoutubeBrowser::Edge || !message.contains("Chrome"))
                    && !process::should_prompt_video_auth(None, &error),
                "{browser:?} 下载失败提示错误：{message}"
            );
            if ["EDGEDPAPI01", "EDGENOFILE1"].contains(&id) {
                ensure!(message.contains("清除浏览器选择"), "浏览器更换步骤缺失");
            }
            ensure!(
                fs::read_dir(&cache)?.count() == cached + 1,
                "Cookie 失败留下了下载暂存目录"
            );
            Ok(json!({"browser":browser.id(),"video_id":id,"message":message}))
        })
        .collect::<Result<Vec<_>>>()?;
        results.push(json!({
            "workflow":"YouTube Edge 和 Chrome 的 Cookie 读取错误按实际浏览器呈现",
            "passed":true,
            "successful_browser":"edge",
            "failures":cookie_failures
        }));
        ensure!(
            process::YoutubeBrowser::from_id("chrome") == Some(process::YoutubeBrowser::Chrome)
                && process::YoutubeBrowser::from_id("bogus").is_none(),
            "浏览器标识解析错误"
        );
        ensure!(
            path.starts_with(downloads.join("remote-youtube")),
            "YouTube 缓存目录错误"
        );
        video_source::stamp_path(&path, &video_source::Origin::parse_url(CANONICAL)?);
        fs::remove_file(&marker)?;
        ensure!(
            process::download_youtube(
                &lib.root,
                "https://www.youtube.com/watch?v=jNQXAC9IVRw",
                &process::cancel_token(),
            )? == path,
            "重复导入未复用已下载视频"
        );
        fs::write(&marker, fixtures.to_string_lossy().as_bytes())?;
        let failed = process::download_youtube(
            &lib.root,
            "https://youtu.be/FAILFIXTURE",
            &process::cancel_token(),
        )
        .unwrap_err();
        ensure!(
            !process::should_prompt_video_auth(None, &failed),
            "普通下载失败被误判为登录验证"
        );
        ensure!(
            fs::read_dir(&downloads)?.count() == after,
            "失败下载未清理临时目录"
        );
        let race = tools.join(".clarora-yt-dlp-fixture.race");
        let other_root = lib.root.clone();
        let first_cancel = process::cancel_token();
        let worker_cancel = first_cancel.clone();
        let url = "https://youtu.be/CONCURRENT1";
        let first =
            std::thread::spawn(move || process::download_youtube(&other_root, url, &worker_cancel));
        let second = (|| -> Result<_> {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(4);
            while !race.join("started").exists() {
                ensure!(
                    std::time::Instant::now() < until,
                    "并发下载未到达写入测试点"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            process::download_youtube(&lib.root, url, &process::cancel_token())
        })();
        let released = fs::write(race.join("release"), b"");
        if released.is_err() {
            first_cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let failed = first
            .join()
            .map_err(|_| anyhow::anyhow!("并发下载异常结束"))?;
        if race.is_dir() {
            fs::remove_dir_all(&race)?;
        }
        let second = second?;
        video_source::stamp_path(&second, &video_source::Origin::parse_url(url)?);
        ensure!(
            failed.is_err()
                && fs::read(&second)? == video_bytes
                && process::download_youtube(&lib.root, url, &process::cancel_token())? == second
                && fs::read_dir(&cache)?.count() == cached + 2,
            "并发下载读取了未完成文件、失败删除了成功文件，或留下暂存目录"
        );
        fs::remove_file(&path)?;
        ensure!(
            process::download_youtube(&lib.root, CANONICAL, &process::cancel_token())? == path
                && fs::read(&path)? == video_bytes
                && fs::read_dir(&cache)?.count() == cached + 2,
            "媒体被移走后无法修复缓存"
        );
        results.push(json!({"workflow":"YouTube 同链接并发导入及失败清理","passed":true,"cached_file":second}));
        fixture_social_video(lib, results)?;
        fixture_picture_validation(lib, &fixtures, &marker, results)?;
        Ok(())
    })();
    let _ = fs::remove_file(tools.join(".clarora-yt-dlp-fixture.release"));
    let _ = fs::remove_file(&marker);
    let _ = fs::remove_file(&yt);
    if !tools_existed {
        let _ = fs::remove_dir(&tools);
    }
    outcome
}

#[cfg(unix)]
fn fixture_social_video(lib: &Library, results: &mut Vec<Value>) -> Result<()> {
    use process::VideoSource::{Facebook, Instagram, Weibo, X};
    let cancel = process::cancel_token();
    for (source, first, duplicate, expected) in [
        (
            Weibo,
            "https://m.weibo.cn/detail/1000001",
            "https://weibo.com/20/1000001",
            "Weibo fixture [1000001].mp4",
        ),
        (
            X,
            "https://twitter.com/user/status/1000001",
            "https://x.com/user/status/1000001?s=20",
            "X fixture [1000001].mp4",
        ),
        (
            Facebook,
            "https://www.facebook.com/reel/1000001/",
            "https://m.facebook.com/fixture/videos/1000001/?ref=share",
            "Facebook fixture [1000001].mp4",
        ),
        (
            Instagram,
            "https://www.instagram.com/reel/Reel_Qa-1/?igsh=fixture",
            "https://m.instagram.com/p/Reel_Qa-1/",
            "Instagram fixture [Reel_Qa-1].mp4",
        ),
    ] {
        let path = process::download_external_with(
            source,
            &lib.root,
            first,
            Some(process::YoutubeBrowser::Chrome),
            &cancel,
        )?;
        video_source::stamp_path(&path, &video_source::Origin::parse_url(first)?);
        ensure!(
            path.file_name().and_then(|name| name.to_str()) == Some(expected)
                && path
                    == process::download_external_with(
                        source, &lib.root, duplicate, None, &cancel
                    )?,
            "下载未选择指定平台，或等价链接未复用文件"
        );
    }
    let cache = lib.root.join("downloads/remote-x");
    let files = fs::read_dir(&cache)?.count();
    let error = process::download_external_with(
        X,
        &lib.root,
        "https://x.com/i/status/1000002",
        None,
        &cancel,
    );
    ensure!(
        error.is_err_and(|error| error.to_string().contains("没有可下载的视频"))
            && fs::read_dir(&cache)?.count() == files,
        "无视频的帖子应解释原因并清理下载目录"
    );
    let facebook_cache = lib.root.join("downloads/remote-facebook");
    let files = fs::read_dir(&facebook_cache)?.count();
    let restricted = process::download_external_with(
        Facebook,
        &lib.root,
        "https://www.facebook.com/reel/1000002/",
        None,
        &cancel,
    );
    ensure!(
        restricted.is_err_and(|error| error.to_string().contains("公开播放"))
            && fs::read_dir(&facebook_cache)?.count() == files,
        "Facebook 访问受限应有公开播放提示，且清理本次下载目录"
    );
    let instagram_cache = lib.root.join("downloads/remote-instagram");
    let files = fs::read_dir(&instagram_cache)?.count();
    for (id, expected) in [
        ("Image_Qa-2", "没有可下载的视频"),
        ("Login_Qa-3", "公开播放"),
    ] {
        let link = format!("https://www.instagram.com/p/{id}/");
        let failure = process::download_external_with(Instagram, &lib.root, &link, None, &cancel);
        ensure!(
            failure.is_err_and(|error| error.to_string().contains(expected))
                && fs::read_dir(&instagram_cache)?.count() == files,
            "Instagram 失败应提示正确原因并清理暂存目录：{id}"
        );
    }
    results.push(json!({"workflow":"微博 / X / Facebook / Instagram 单视频下载、等价链接缓存、X 公开接口重试、失败清理","passed":true}));
    Ok(())
}

#[cfg(unix)]
fn fixture_picture_validation(
    lib: &Library,
    fixtures: &std::path::Path,
    marker: &std::path::Path,
    results: &mut Vec<Value>,
) -> Result<()> {
    use process::VideoSource::Facebook;

    let cancel = process::cancel_token();
    let cache = lib.root.join("downloads/remote-facebook");
    let count = fs::read_dir(&cache)?.count();
    for (id, symptom) in [(1000003, "仅音轨"), (1000004, "音轨和封面")] {
        let link = format!("https://www.facebook.com/reel/{id}/");
        let result = process::download_external_with(Facebook, &lib.root, &link, None, &cancel);
        ensure!(
            result.is_err_and(|error| error.to_string().contains("没有可播放的视频画面"))
                && fs::read_dir(&cache)?.count() == count,
            "下载器返回{symptom}时仍当成视频导入",
        );
    }
    let count = fs::read_dir(lib.root.join("downloads"))?.count();
    let result = process::download(
        &lib.root,
        "https://www.bilibili.com/video/BV1xx411c7mD",
        &cancel,
    );
    ensure!(
        result.is_err_and(|error| error.to_string().contains("没有可播放的视频画面"))
            && fs::read_dir(lib.root.join("downloads"))?.count() == count,
        "B 站接受了只有声音的 MP4"
    );

    let link = "https://www.facebook.com/reel/1000001/";
    let path = process::download_external_with(Facebook, &lib.root, link, None, &cancel)?;
    fs::copy(fixtures.join("audio.mp4"), &path)?;
    fs::write(
        path.parent().context("下载目录缺失")?.join("completed"),
        path.file_name()
            .context("下载文件名缺失")?
            .to_string_lossy()
            .as_bytes(),
    )?;
    let marker_contents = fs::read(marker)?;
    fs::remove_file(marker)?;
    let failed = process::download_external_with(Facebook, &lib.root, link, None, &cancel);
    fs::write(marker, marker_contents)?;
    ensure!(
        failed.is_err() && fs::read(&path)? == fs::read(fixtures.join("audio.mp4"))?,
        "重新下载失败时应保留原缓存"
    );
    ensure!(
        path == process::download_external_with(Facebook, &lib.root, link, None, &cancel)?
            && fs::read(&path)? == fs::read(fixtures.join("video.mp4"))?,
        "等价链接仍复用了只有声音的旧下载"
    );
    results.push(json!({"workflow":"下载验画面、仅音轨与封面拒绝、无声视频接受、旧缓存重新下载","passed":true}));
    Ok(())
}

fn live_douyin(lib: &Library, link: &str, results: &mut Vec<Value>) -> Result<()> {
    use std::time::Duration;
    let cancel = process::cancel_token();
    let path = process::download_external_with(
        process::VideoSource::Douyin,
        &lib.root,
        link,
        None,
        &cancel,
    )?;
    let id = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.rsplit_once(" ["))
        .and_then(|(_, suffix)| suffix.strip_suffix(']'))
        .ok_or_else(|| anyhow::anyhow!("抖音下载结果缺少作品编号"))?;
    let canonical = format!("https://www.douyin.com/video/{id}");
    ensure!(
        process::download_douyin(&lib.root, &canonical, &cancel)? == path,
        "抖音短链与完整链接未复用文件"
    );
    let mut videos = clarora_gpui::video_library::Collection::load(lib)?;
    let group = videos.create_group("抖音测试")?;
    let ids = videos.add_in_group(std::slice::from_ref(&path), None, &group)?;
    videos.select(&ids[0])?;
    videos.save(lib)?;
    let reopened = clarora_gpui::video_library::Collection::load(lib)?;
    ensure!(
        reopened.active().is_some_and(|video| video.path == path
            && video.group == group
            && video.series.is_none()),
        "抖音视频归组或重开失败"
    );
    let output = process::run(
        &process::tool("ffprobe")?,
        &[
            "-v".into(),
            "error".into(),
            "-show_entries".into(),
            "stream=codec_type:format=duration".into(),
            "-of".into(),
            "json".into(),
            path.to_string_lossy().into_owned(),
        ],
        &cancel,
        Duration::from_secs(20),
    )?;
    let probe: Value = serde_json::from_str(&output)?;
    ensure!(
        probe["streams"]
            .as_array()
            .is_some_and(|streams| streams.iter().any(|stream| stream["codec_type"] == "video")),
        "抖音下载没有可读取的视频轨"
    );
    results.push(json!({"workflow":"抖音公开作品真实下载、短链与长链复用、归组并重开","passed":true,"video":path,"media":probe}));
    Ok(())
}

fn live_social_video(
    lib: &Library,
    source: process::VideoSource,
    input: &str,
    results: &mut Vec<Value>,
) -> Result<()> {
    use clarora_gpui::video_library::Collection;
    use std::time::Duration;

    let cancel = process::cancel_token();
    let link = process::resolve_video_link(input, &cancel)?;
    let process::VideoLink::External(actual_source, url) = &link else {
        anyhow::bail!("未解析到外部视频来源");
    };
    ensure!(*actual_source == source, "公开视频被分派到错误平台");
    let (path, used_credentials) =
        process::download_external_reported(source, &lib.root, url, None, &cancel)?;
    let origin = video_source::Origin::from_link_for_path(&link, &path, used_credentials)?;
    video_source::stamp_path(&path, &origin);
    let duplicate = process::download_external_with(source, &lib.root, url, None, &cancel)?;
    ensure!(duplicate == path, "再次导入没有复用已下载的视频");

    let mut videos = Collection::load(lib)?;
    let group = source.label();
    if !videos.has_group(group) {
        videos.create_group(group)?;
    }
    let ids =
        videos.add_in_group_with_origin(std::slice::from_ref(&path), None, group, Some(&origin))?;
    let saved = videos.select(&ids[0])?;
    ensure!(
        saved.group == group && saved.path == path && saved.series.is_none(),
        "视频未写入原分组"
    );
    ensure!(
        path.file_stem().and_then(|stem| stem.to_str()) != Some(saved.title.as_str()),
        "收藏标题仍含内部视频编号"
    );
    videos.save(lib)?;
    ensure!(
        Collection::load(lib)?
            .active()
            .is_some_and(|video| video.path == path && video.origin.as_ref() == Some(&origin)),
        "重开应用后没有找到视频"
    );

    let report = process::run(
        &process::tool("ffprobe")?,
        &[
            "-v".into(),
            "error".into(),
            "-show_entries".into(),
            "stream=codec_type,codec_name:format=duration".into(),
            "-of".into(),
            "json".into(),
            path.to_string_lossy().into_owned(),
        ],
        &cancel,
        Duration::from_secs(20),
    )?;
    let media: Value = serde_json::from_str(&report)?;
    ensure!(
        media["streams"].as_array().is_some_and(|streams| {
            streams.iter().any(|stream| stream["codec_type"] == "video")
        }),
        "公开视频样本缺少可读取的画面"
    );
    results.push(json!({
        "workflow": format!("{} 真实下载、缓存复用与收藏重开", source.label()),
        "passed": true,
        "video": path,
        "media": media
    }));
    Ok(())
}
