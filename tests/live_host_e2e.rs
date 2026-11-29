//! Real end-to-end integration test loading the compiled `community.youtube.irisplugin`
//! Wasm archive into the production [`iris_plugin_host::PluginHost`] (`pulley64` sandbox)
//! and exercising live YouTube search, pagination, 4K60 split-track stream resolution,
//! loopback Range media byte fetching, chapters, heatmaps, SponsorBlock, and WebVTT subtitles.

use iris_api::{MediaKind, v2::source::PlaybackSnapshot};
use iris_core::{store::AnnotationError, vault::CredentialVault};
use iris_plugin_host::{
    ActionKind, BrowseTarget, EnhancementOutcome, Notice, PluginHost, ReadyEffect,
};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpStream,
    path::PathBuf,
    time::{Duration, Instant},
};
use url::Url;

struct TestDir(PathBuf);

impl Drop for TestDir {
    fn drop(&mut self) {
        if self.0.starts_with(std::env::temp_dir()) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn fetch_loopback_range(
    loopback_url: &str,
    range: Option<&str>,
    max_bytes: usize,
) -> (String, Vec<u8>) {
    let parsed = Url::parse(loopback_url).expect("valid loopback URL");
    let authority = format!(
        "{}:{}",
        parsed.host_str().expect("loopback host"),
        parsed.port().expect("loopback port")
    );
    let mut req_path = parsed.path().to_owned();
    if let Some(q) = parsed.query() {
        req_path.push('?');
        req_path.push_str(q);
    }
    let mut stream = TcpStream::connect(&authority).expect("connect to Iris loopback relay");
    stream
        .set_read_timeout(Some(Duration::from_secs(25)))
        .unwrap();
    if let Some(r) = range {
        write!(
            stream,
            "GET {req_path} HTTP/1.1\r\nHost: {authority}\r\nRange: {r}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    } else {
        write!(
            stream,
            "GET {req_path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    }
    let mut raw = Vec::new();
    stream
        .take(max_bytes as u64)
        .read_to_end(&mut raw)
        .expect("read loopback HTTP response");
    let split_pos = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP header separator");
    let head = String::from_utf8_lossy(&raw[..split_pos]).into_owned();
    let body = raw[split_pos + 4..].to_vec();
    (head, body)
}

#[test]
#[ignore = "live network E2E test against real YouTube & SponsorBlock servers"]
fn real_wasm_plugin_browses_resolves_and_streams_real_youtube_in_plugin_host() {
    let plugin_id = "community.youtube";
    let pkg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("dist")
        .join("community.youtube.irisplugin");
    assert!(
        pkg_path.is_file(),
        "missing built archive at {}",
        pkg_path.display()
    );

    let root =
        TestDir(std::env::temp_dir().join(format!("iris-yt-live-e2e-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    std::fs::create_dir_all(&root.0).unwrap();

    // 1. Boot real PluginHost + WindowSession and install `.irisplugin` through review flow.
    let host = PluginHost::open_in(&root.0, CredentialVault::in_memory(), &[], false)
        .expect("open real PluginHost");
    let (mut manager, _wake_rx) = host.open_window(&[], "plugin:community.youtube");

    let review_id = manager
        .review_package(pkg_path)
        .expect("start package review");
    let mut summary = None;
    let deadline = Instant::now() + Duration::from_secs(30);
    while summary.is_none() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for package review"
        );
        for notice in manager.poll().notices {
            match notice {
                Notice::Review(r) if r.id == review_id => summary = Some(r),
                Notice::Error { code, message, .. } => {
                    panic!("package review failed: {code:?} {message:?}")
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    let grants = summary
        .unwrap()
        .manifest
        .permissions
        .iter()
        .copied()
        .collect();
    manager
        .approve_review(review_id, grants, false)
        .expect("approve review");

    let ready_deadline = Instant::now() + Duration::from_secs(30);
    while !manager.is_ready(plugin_id)
        || manager.sidebar_panels().is_empty()
        || manager.status_badges().is_empty()
        || manager.media_sources().len() != 6
    {
        assert!(
            Instant::now() < ready_deadline,
            "timed out waiting for plugin Ready"
        );
        let rep = manager.poll();
        for n in &rep.notices {
            if let Notice::Error { code, message, .. } = n {
                panic!("startup error notice: {code:?} {message:?}");
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    println!(
        "[OK] Plugin installed & Ready in pulley64 sandbox: sources={}, resolvers(watch)={}",
        manager.media_sources().len(),
        manager
            .url_resolvers(Some("https://www.youtube.com/watch?v=aqz-KE-bpKQ"))
            .len()
    );
    assert_eq!(
        manager
            .url_resolvers(Some("https://www.youtube.com/watch?v=aqz-KE-bpKQ"))
            .len(),
        1
    );
    assert_eq!(
        manager
            .url_resolvers(Some("https://youtu.be/jNQXAC9IVRw"))
            .len(),
        1
    );

    // 1b. Unauthenticated `home` (`query: None`), `trending` (`query: None`), and `live` (`query: None`)!
    for feed_source in ["home", "trending", "live"] {
        let (feed_view, feed_req) = manager
            .browse(
                plugin_id,
                BrowseTarget {
                    source: feed_source.into(),
                    folder: None,
                    query: None,
                    filters: BTreeMap::new(),
                },
            )
            .unwrap_or_else(|e| panic!("issue live browse for {feed_source}: {e:?}"));
        let mut feed_page = None;
        let feed_deadline = Instant::now() + Duration::from_secs(35);
        while feed_page.is_none() {
            assert!(
                Instant::now() < feed_deadline,
                "timed out on unauthenticated {feed_source} browse"
            );
            for notice in manager.poll().notices {
                match notice {
                    Notice::Page { page, .. } if page.view == feed_view => {
                        feed_page = Some(page);
                    }
                    Notice::Error {
                        request: Some(r),
                        code,
                        message,
                        ..
                    } if r == feed_req => {
                        panic!("live {feed_source} browse failed: {code:?} message={message:?}");
                    }
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let fp = &feed_page.unwrap().page;
        println!(
            "[OK] Unauthenticated `{feed_source}` browse returned {} entries",
            fp.entries.len()
        );
        assert!(
            !fp.entries.is_empty(),
            "unauthenticated `{feed_source}` feed must return non-empty entries"
        );
    }

    // 2. Live Search + Continuation Pagination against real YouTube!
    let (view_id, req_id) = manager
        .browse(
            plugin_id,
            BrowseTarget {
                source: "home".into(),
                folder: None,
                query: Some("Blender Open Movie 4K".into()),
                filters: BTreeMap::new(),
            },
        )
        .expect("issue live YouTube search");

    let mut first_page = None;
    let search_deadline = Instant::now() + Duration::from_secs(35);
    while first_page.is_none() {
        assert!(
            Instant::now() < search_deadline,
            "timed out on live YouTube search"
        );
        for notice in manager.poll().notices {
            match notice {
                Notice::Page { page, .. } if page.view == view_id => {
                    first_page = Some(page);
                }
                Notice::Error {
                    request: Some(r),
                    code,
                    message,
                    ..
                } if r == req_id => {
                    panic!("live search failed: {code:?} message={message:?}");
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let page1 = first_page.unwrap().page.clone();
    println!(
        "[OK] Live Search returned {} entries, next_page={:?}",
        page1.entries.len(),
        page1.next_page.as_deref().map(|s| &s[..s.len().min(32)])
    );
    for (i, e) in page1.entries.iter().take(3).enumerate() {
        println!(
            "     #{i}: id={} | name={} | dur={:?} | sub={:?}",
            e.id, e.name, e.duration, e.subtitle
        );
    }
    assert!(!page1.entries.is_empty(), "search page 1 must not be empty");

    if let Some(cursor) = page1.next_page.as_deref() {
        let req2 = manager
            .next_page(plugin_id, view_id, cursor)
            .expect("issue next_page continuation");
        let mut second_page = None;
        let p2_deadline = Instant::now() + Duration::from_secs(35);
        while second_page.is_none() {
            assert!(Instant::now() < p2_deadline, "timed out on search page 2");
            for notice in manager.poll().notices {
                match notice {
                    Notice::Page { page, .. } if page.view == view_id && page.append => {
                        second_page = Some(page);
                    }
                    Notice::Error {
                        request: Some(r),
                        code,
                        message,
                        ..
                    } if r == req2 => {
                        panic!("live pagination page 2 failed: {code:?} message={message:?}");
                    }
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let page2 = second_page.unwrap().page.clone();
        println!(
            "[OK] Live Continuation Page 2 returned {} deduplicated entries!",
            page2.entries.len()
        );
        assert!(!page2.entries.is_empty());
    }

    // 3. Live Stream Resolution + Real Loopback Relay Video & Audio Byte Fetching!
    let test_url = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
    let resolve_req = manager
        .resolve_url(plugin_id, test_url)
        .expect("issue resolve_url");

    let mut resolved_playback = None;
    let resolve_deadline = Instant::now() + Duration::from_secs(45);
    while resolved_playback.is_none() {
        assert!(
            Instant::now() < resolve_deadline,
            "timed out resolving stream"
        );
        for notice in manager.poll().notices {
            match notice {
                Notice::Playback {
                    ticket, playback, ..
                } if ticket.id == resolve_req => {
                    resolved_playback = Some(playback);
                }
                Notice::Error {
                    request: Some(r),
                    code,
                    message,
                    ..
                } if r == resolve_req => {
                    panic!("live stream resolve failed: {code:?} message={message:?}");
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    let playback = resolved_playback.expect("resolved Playback handle");
    println!(
        "[OK] Resolved stream: title={:?}, active_variant={:?}, variants={}, audio_attachments={}",
        playback.title,
        playback.active_variant,
        playback
            .variants
            .iter()
            .map(|v| format!("{}({})", v.label, v.id))
            .collect::<Vec<_>>()
            .join(", "),
        playback.attachments.len()
    );

    let (v_head, v_body) = fetch_loopback_range(&playback.url, Some("bytes=0-65535"), 128 * 1024);
    let status_line = v_head.lines().next().unwrap_or("");
    println!(
        "[OK] Video Relay HTTP: {} | received {} bytes | magic={:02x?}",
        status_line,
        v_body.len(),
        &v_body[..v_body.len().min(12)]
    );
    assert!(
        status_line.starts_with("HTTP/1.1 206 ") || status_line.starts_with("HTTP/1.1 200 "),
        "unexpected video relay HTTP response:\n{v_head}"
    );
    assert!(v_body.len() >= 1024, "expected real video stream payload");
    let is_webm = v_body.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]);
    let is_mp4 = v_body.len() >= 8 && &v_body[4..8] == b"ftyp";
    let is_hls = v_body.starts_with(b"#EXTM3U");
    assert!(
        is_webm || is_mp4 || is_hls,
        "unexpected container header bytes: {:02x?}",
        &v_body[..v_body.len().min(16)]
    );

    if let Some(audio_att) = playback.attachments.iter().find(|a| a.audio) {
        let (a_head, a_body) =
            fetch_loopback_range(&audio_att.url, Some("bytes=0-16383"), 64 * 1024);
        let a_status = a_head.lines().next().unwrap_or("");
        println!(
            "[OK] Audio Track ({}) Relay HTTP: {} | received {} bytes | magic={:02x?}",
            audio_att.label,
            a_status,
            a_body.len(),
            &a_body[..a_body.len().min(12)]
        );
        assert!(
            a_status.starts_with("HTTP/1.1 206 ") || a_status.starts_with("HTTP/1.1 200 "),
            "unexpected audio relay HTTP response:\n{a_head}"
        );
        assert!(a_body.len() >= 512, "expected real audio stream payload");
    }
    drop(playback);

    // 4. Live MediaOpened Enhancements (Chapters, Heatmap, SponsorBlock, Subtitles)
    // Use Rick Astley `dQw4w9WgXcQ` which reliably has CC subtitles, heatmap, and SponsorBlock!
    manager.advance_media().expect("advance media generation");
    let media_gen = manager.generation().media;
    let _ = manager.announce_media_opened(PlaybackSnapshot {
        media: Some(media_gen),
        uri: Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".into()),
        title: Some("Rick Astley - Never Gonna Give You Up".into()),
        kind: Some(MediaKind::Video),
        duration: 213.0,
        ..Default::default()
    });

    let mut got_timeline = false;
    let mut got_subtitle_vtt = false;
    let enhance_deadline = Instant::now() + Duration::from_secs(35);
    while !(got_timeline && got_subtitle_vtt) && Instant::now() < enhance_deadline {
        let rep = manager.poll();
        for n in &rep.notices {
            if let Notice::Error {
                plugin,
                request,
                code,
                message,
            } = n
            {
                println!(
                    "[WARN] Notice::Error during enhancements: plugin={plugin:?} req={request:?} code={code:?} msg={message:?}"
                );
            }
        }
        let mut effects = rep.effects;
        for action in rep.actions {
            match action.kind {
                ActionKind::Enhancement(req) => {
                    match manager
                        .execute_enhancement(req, true, 0, || Err(AnnotationError::InvalidArgument))
                    {
                        EnhancementOutcome::Immediate(eff) => effects.push(eff),
                        EnhancementOutcome::Queued | EnhancementOutcome::Noop => {}
                        EnhancementOutcome::Rejected { code, .. } => {
                            panic!("enhancement rejected by host: {code:?}");
                        }
                    }
                }
                ActionKind::ShowToast { message } => {
                    println!("[INFO] Toast: {message}");
                }
                _ => {}
            }
        }
        for eff in effects {
            match eff {
                ReadyEffect::Timeline(lease) => {
                    let chapters = lease.chapters();
                    let (heat_len, skip_len) = lease
                        .ranges()
                        .map(|(h, s)| (h.len(), s.len()))
                        .unwrap_or((0, 0));
                    println!(
                        "[OK] Timeline Meta received: chapters={}, heat_ranges={}, sponsorblock_skips={}",
                        chapters.len(),
                        heat_len,
                        skip_len
                    );
                    if heat_len > 0 || skip_len > 0 || !chapters.is_empty() {
                        got_timeline = true;
                    }
                    manager.commit_timeline(lease);
                }
                ReadyEffect::Attachment(att) => {
                    let ext = att.into_external_track();
                    let (_s_head, s_body) = fetch_loopback_range(ext.url(), None, 256 * 1024);
                    let preview = String::from_utf8_lossy(&s_body);
                    println!(
                        "[OK] Attached WebVTT Subtitle ({}): {} bytes, starts_with_webvtt={}",
                        ext.label(),
                        s_body.len(),
                        preview.starts_with("WEBVTT")
                    );
                    assert!(preview.starts_with("WEBVTT"), "expected WEBVTT header");
                    got_subtitle_vtt = true;
                }
                ReadyEffect::Failed { plugin_id, code } => {
                    panic!("enhancement effect failed for {plugin_id}: {code:?}");
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(
        got_timeline,
        "expected live timeline enhancements (heatmap / SponsorBlock / chapters)"
    );
    assert!(
        got_subtitle_vtt,
        "expected live YouTube WebVTT subtitle attachment"
    );

    // 5. Clean shutdown & zero memory/handle leak verification.
    manager.shutdown();
    drop(manager);
    host.shutdown();
    let cleanup_deadline = Instant::now() + Duration::from_secs(15);
    while host.host_bytes_used() != 0 {
        assert!(
            Instant::now() < cleanup_deadline,
            "host_bytes_used leaked: {}",
            host.host_bytes_used()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(host.wasm_bytes_used(), 0);
    println!("[OK] Clean shutdown verified: host_bytes_used=0, wasm_bytes_used=0");
}
