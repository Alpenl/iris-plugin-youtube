//! Pure YouTube URL / Video ID / Playlist / Channel parsing, host string
//! sanitization, BCP-47 language tag normalization, and FIPS 180-4 SHA-1
//! (`SAPISIDHASH` authentication digest).

use percent_encoding::percent_decode_str;
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YoutubeTarget {
    Video {
        video_id: String,
        playlist_id: Option<String>,
        start_secs: Option<u64>,
    },
    Playlist {
        playlist_id: String,
    },
    Channel {
        channel_ref: String,
    },
}

pub fn is_valid_video_id(raw: &str) -> bool {
    raw.len() == 11
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub fn is_valid_playlist_id(raw: &str) -> bool {
    let len = raw.len();
    (2..=128).contains(&len)
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        && (raw.starts_with("PL")
            || raw.starts_with("VL")
            || raw.starts_with("OLAK5uy_")
            || raw.starts_with("UU")
            || raw.starts_with("FL")
            || raw.starts_with("RD")
            || raw.starts_with("LL")
            || raw == "WL")
}

pub fn is_valid_channel_id(raw: &str) -> bool {
    (raw.len() == 24
        && raw.starts_with("UC")
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
        || (raw.starts_with('@')
            && (2..=64).contains(&raw.len())
            && raw[1..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')))
}

/// Parses a YouTube URL, `entry_id` (`video:...`, `playlist:...`, `channel:...`),
/// or bare video/playlist/channel identifier into a typed [`YoutubeTarget`].
pub fn parse_target(raw: &str) -> Option<YoutubeTarget> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 {
        return None;
    }

    if let Some(rest) = trimmed.strip_prefix("video:") {
        let (vid, list) = match rest.split_once(":list:") {
            Some((v, l)) => (v, (!l.is_empty()).then(|| l.to_owned())),
            None => (rest, None),
        };
        if is_valid_video_id(vid) {
            return Some(YoutubeTarget::Video {
                video_id: vid.to_owned(),
                playlist_id: list,
                start_secs: None,
            });
        }
    }
    if let Some(pl) = trimmed.strip_prefix("playlist:")
        && !pl.is_empty()
        && pl.len() <= 128
        && pl
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Some(YoutubeTarget::Playlist {
            playlist_id: pl.to_owned(),
        });
    }
    if let Some(ch) = trimmed.strip_prefix("channel:")
        && is_valid_channel_id(ch)
    {
        return Some(YoutubeTarget::Channel {
            channel_ref: ch.to_owned(),
        });
    }

    if is_valid_video_id(trimmed) {
        return Some(YoutubeTarget::Video {
            video_id: trimmed.to_owned(),
            playlist_id: None,
            start_secs: None,
        });
    }
    if is_valid_playlist_id(trimmed) {
        return Some(YoutubeTarget::Playlist {
            playlist_id: trimmed.to_owned(),
        });
    }
    if is_valid_channel_id(trimmed) {
        return Some(YoutubeTarget::Channel {
            channel_ref: trimmed.to_owned(),
        });
    }

    let candidate = if trimmed.starts_with("youtube.com/")
        || trimmed.starts_with("www.youtube.com/")
        || trimmed.starts_with("m.youtube.com/")
        || trimmed.starts_with("music.youtube.com/")
        || trimmed.starts_with("youtu.be/")
    {
        format!("https://{trimmed}")
    } else {
        trimmed.to_owned()
    };

    let url = Url::parse(&candidate).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();

    let mut query_v = None;
    let mut query_list = None;
    let mut query_t = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "v" if is_valid_video_id(&v) => query_v = Some(v.into_owned()),
            "list"
                if !v.is_empty()
                    && v.len() <= 128
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) =>
            {
                query_list = Some(v.into_owned());
            }
            "t" | "start" => query_t = parse_time_param(&v),
            _ => {}
        }
    }

    if host == "youtu.be" {
        let seg = url.path_segments()?.next()?;
        if is_valid_video_id(seg) {
            return Some(YoutubeTarget::Video {
                video_id: seg.to_owned(),
                playlist_id: query_list,
                start_secs: query_t,
            });
        }
        return None;
    }

    let is_yt = host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com");
    if !is_yt && query_v.is_none() {
        // Also support pasting Piped/Invidious watch URLs (`https://<instance>/watch?v=dQw4w9WgXcQ`).
        if url.path() == "/watch"
            && let Some(video_id) = query_v
        {
            return Some(YoutubeTarget::Video {
                video_id,
                playlist_id: query_list,
                start_secs: query_t,
            });
        }
        return None;
    }

    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();

    match segments.as_slice() {
        ["watch"] => {
            if let Some(video_id) = query_v {
                return Some(YoutubeTarget::Video {
                    video_id,
                    playlist_id: query_list,
                    start_secs: query_t,
                });
            }
            query_list.map(|playlist_id| YoutubeTarget::Playlist { playlist_id })
        }
        ["playlist"] => query_list.map(|playlist_id| YoutubeTarget::Playlist { playlist_id }),
        ["shorts" | "live" | "embed" | "v", vid, ..] if is_valid_video_id(vid) => {
            Some(YoutubeTarget::Video {
                video_id: (*vid).to_owned(),
                playlist_id: query_list,
                start_secs: query_t,
            })
        }
        ["channel", cid, ..] if is_valid_channel_id(cid) => Some(YoutubeTarget::Channel {
            channel_ref: (*cid).to_owned(),
        }),
        [handle, ..] if handle.starts_with('@') && is_valid_channel_id(handle) => {
            Some(YoutubeTarget::Channel {
                channel_ref: (*handle).to_owned(),
            })
        }
        _ => query_v.map(|video_id| YoutubeTarget::Video {
            video_id,
            playlist_id: query_list,
            start_secs: query_t,
        }),
    }
}

fn parse_time_param(raw: &str) -> Option<u64> {
    let trimmed = raw.trim().trim_end_matches('s');
    if let Ok(sec) = trimmed.parse::<u64>() {
        return Some(sec);
    }
    let mut total = 0u64;
    let mut num = 0u64;
    let mut any = false;
    for ch in raw.trim().chars() {
        if let Some(d) = ch.to_digit(10) {
            num = num.checked_mul(10)?.checked_add(u64::from(d))?;
            any = true;
        } else {
            let mult = match ch {
                'h' | 'H' => 3600,
                'm' | 'M' => 60,
                's' | 'S' => 1,
                _ => return None,
            };
            total = total.checked_add(num.checked_mul(mult)?)?;
            num = 0;
        }
    }
    any.then_some(total.saturating_add(num))
}

/// Extracts `(source_id, entry_id)` from `plugin://community.youtube/<source>/<entry>`.
pub fn parse_plugin_uri(uri: &str) -> Option<(String, String)> {
    let rest = uri.strip_prefix("plugin://")?;
    let mut parts = rest.splitn(3, '/');
    let _plugin_id = parts.next()?;
    let source_id = percent_decode_str(parts.next()?).decode_utf8().ok()?;
    let entry_id = percent_decode_str(parts.next()?).decode_utf8().ok()?;
    if source_id.is_empty() || entry_id.is_empty() {
        return None;
    }
    Some((source_id.into_owned(), entry_id.into_owned()))
}

/// Extracts a YouTube 11-char `video_id` from a `PlaybackSnapshot.uri`
/// (`plugin://...` or resolved `https://www.youtube.com/watch?v=...`).
pub fn extract_video_id_from_uri(uri: &str) -> Option<String> {
    if let Some((_source, entry_id)) = parse_plugin_uri(uri)
        && let Some(YoutubeTarget::Video { video_id, .. }) = parse_target(&entry_id)
    {
        return Some(video_id);
    }
    if let Some(YoutubeTarget::Video { video_id, .. }) = parse_target(uri) {
        return Some(video_id);
    }
    None
}

/// Strips control and Unicode bidi characters and collapses whitespace so
/// untrusted remote titles/labels always pass `iris-plugin-host` validation.
pub fn sanitize_text(raw: &str, max_bytes: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_bytes));
    let mut last_space = true;
    for ch in raw.chars() {
        if matches!(ch, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') {
            continue;
        }
        let mapped = if ch.is_control() || ch.is_whitespace() {
            ' '
        } else {
            ch
        };
        if mapped == ' ' {
            if last_space {
                continue;
            }
            last_space = true;
        } else {
            last_space = false;
        }
        if out.len() + mapped.len_utf8() > max_bytes {
            break;
        }
        out.push(mapped);
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Normalizes YouTube language codes (e.g. `zh_TW`, `.en`, `pt_BR`) into strict
/// `[A-Za-z0-9-]+` tags accepted by `iris-plugin-host` (`<= 48` bytes).
pub fn sanitize_lang(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut last_dash = true;
    for b in raw.trim().bytes() {
        if b.is_ascii_alphanumeric() {
            out.push(b as char);
            last_dash = false;
        } else if matches!(b, b'-' | b'_') && !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    (!out.is_empty()).then_some(out)
}

/// Produces a guaranteed valid `iris_api::is_valid_id` identifier (`<= 64` bytes).
pub fn sanitize_identifier(prefix: &str, raw: &str) -> String {
    let mut out = String::new();
    for b in prefix.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') {
            out.push(b as char);
        }
    }
    if out.is_empty() || !out.as_bytes()[0].is_ascii_alphanumeric() {
        out.insert(0, 'x');
    }
    out.push('_');
    for b in raw.bytes() {
        if out.len() >= 62 {
            break;
        }
        if b.is_ascii_alphanumeric() {
            out.push(b as char);
        } else if matches!(b, b'-' | b'_' | b'.') && !out.ends_with('_') {
            out.push('_');
        }
    }
    while !out.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric) {
        out.pop();
    }
    if out.is_empty() { "yt0".into() } else { out }
}

/// Pure-Rust FIPS 180-4 SHA-1 digest in lowercase hex (used exclusively for
/// YouTube's `SAPISIDHASH <ts>_<sha1>` HTTP authentication header).
pub fn sha1_hex(data: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in msg.chunks_exact(64) {
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut hex = String::with_capacity(40);
    for word in [h0, h1, h2, h3, h4] {
        for byte in word.to_be_bytes() {
            const LUT: &[u8; 16] = b"0123456789abcdef";
            hex.push(LUT[usize::from(byte >> 4)] as char);
            hex.push(LUT[usize::from(byte & 0x0F)] as char);
        }
    }
    hex
}
