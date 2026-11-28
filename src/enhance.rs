//! Subtitle payload normalization (`json3` / XML `<transcript>` / WebVTT -> clean
//! UTF-8 WebVTT), SponsorBlock skip-segment parsing & non-overlapping sanitization,
//! and bounded media enhancement metadata cache.

use crate::{playback::CaptionTrackMeta, target::sanitize_text};
use iris_plugin_sdk::api::v2::{
    WireU64,
    enhance::{Chapter, HeatRange, SkipRange},
};
use serde_json::Value;
use std::collections::VecDeque;

const MAX_ENHANCE_CACHE: usize = 128;
const MAX_HORIZON_MS: u64 = 7 * 86_400 * 1000;

#[derive(Clone, Debug, Default)]
pub struct CachedEnhanceMeta {
    pub video_id: String,
    pub subtitles: Vec<CaptionTrackMeta>,
    pub chapters: Vec<Chapter>,
    pub heatmap: Vec<HeatRange>,
}

#[derive(Default)]
pub struct EnhanceCache {
    entries: VecDeque<(String, CachedEnhanceMeta)>,
}

impl EnhanceCache {
    pub fn insert(&mut self, key: String, val: CachedEnhanceMeta) {
        if key.is_empty() {
            return;
        }
        self.entries.retain(|(k, _)| k != &key);
        while self.entries.len() >= MAX_ENHANCE_CACHE {
            self.entries.pop_front();
        }
        self.entries.push_back((key, val));
    }

    pub fn get(&self, key: &str) -> Option<&CachedEnhanceMeta> {
        self.entries
            .iter()
            .rev()
            .find_map(|(k, v)| (k == key).then_some(v))
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Prioritizes manual captions over ASR and user's preferred language first,
/// returning at most 4 subtitle tracks per video.
pub fn select_caption_tracks(
    tracks: &[CaptionTrackMeta],
    preferred_lang: &str,
) -> Vec<CaptionTrackMeta> {
    let mut indexed: Vec<(usize, &CaptionTrackMeta)> = tracks.iter().enumerate().collect();
    indexed.sort_by(|(ia, a), (ib, b)| {
        lang_priority(&a.lang, preferred_lang)
            .cmp(&lang_priority(&b.lang, preferred_lang))
            .then_with(|| a.is_asr.cmp(&b.is_asr))
            .then_with(|| ia.cmp(ib))
    });
    if preferred_lang != "all" {
        let filtered: Vec<CaptionTrackMeta> = indexed
            .iter()
            .filter(|(_, t)| lang_priority(&t.lang, preferred_lang) <= 3)
            .take(4)
            .map(|(_, t)| (*t).clone())
            .collect();
        if !filtered.is_empty() {
            return filtered;
        }
    }
    indexed
        .into_iter()
        .take(4)
        .map(|(_, t)| t.clone())
        .collect()
}

fn lang_priority(lang: &str, preferred: &str) -> u8 {
    let l = lang.to_ascii_lowercase();
    let p = preferred.to_ascii_lowercase();
    if p != "all" && l == p {
        return 0;
    }
    if p == "zh-hans" && (l == "zh-cn" || l == "zh-sg" || l == "zh") {
        return 1;
    }
    if p == "zh-hant" && (l == "zh-tw" || l == "zh-hk") {
        return 1;
    }
    if p != "all"
        && let Some(prefix) = p.split('-').next()
        && l.starts_with(prefix)
    {
        return 2;
    }
    if l == "en" || l.starts_with("en-") {
        return 3;
    }
    4
}

/// Converts YouTube `json3`, XML `<transcript>`, or raw WebVTT bytes into
/// clean UTF-8 WebVTT text suitable for `ArtifactFormat::WebVtt`.
pub fn subtitle_payload_to_webvtt(body: &[u8]) -> Option<String> {
    if body.is_empty() || body.len() > 2 * 1024 * 1024 {
        return None;
    }
    let raw = std::str::from_utf8(body).ok()?;
    let trimmed = raw.trim_start_matches('\u{FEFF}').trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("WEBVTT") {
        return normalize_raw_vtt(trimmed);
    }
    if trimmed.starts_with('{')
        && let Ok(json) = serde_json::from_str::<Value>(trimmed)
    {
        return json3_to_webvtt(&json);
    }
    if (trimmed.contains("<p ") || trimmed.contains("<p>"))
        && let Some(vtt) = srv3_xml_to_webvtt(trimmed)
    {
        return Some(vtt);
    }
    if trimmed.contains("<text") {
        return xml_transcript_to_webvtt(trimmed);
    }
    None
}

fn srv3_xml_to_webvtt(xml: &str) -> Option<String> {
    let mut raw_cues: Vec<(u64, u64, String)> = Vec::new();
    let mut rest = xml;
    while let Some(open_idx) = rest.find("<p") {
        let after_p = &rest[open_idx + 2..];
        if !after_p.starts_with([' ', '>', '\t', '\r', '\n']) {
            rest = after_p;
            continue;
        }
        let Some(tag_end) = after_p.find('>') else {
            break;
        };
        let attrs = &after_p[..tag_end];
        let body = &after_p[tag_end + 1..];
        if attrs.trim_end().ends_with('/') {
            rest = body;
            continue;
        }
        let Some(close_idx) = body.find("</p>") else {
            break;
        };
        let inner = &body[..close_idx];
        rest = &body[close_idx + 4..];

        let start_ms = extract_xml_attr(attrs, "t")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let dur_ms = extract_xml_attr(attrs, "d")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(3000)
            .clamp(200, 30_000);
        let stripped_tags = strip_inline_xml_tags(inner);
        let unescaped = decode_xml_entities(&stripped_tags);
        let text = clean_cue_text(&unescaped);
        if !text.is_empty() {
            raw_cues.push((start_ms, start_ms.saturating_add(dur_ms), text));
        }
        if raw_cues.len() >= 8000 {
            break;
        }
    }
    emit_cues_as_vtt(&mut raw_cues)
}

fn strip_inline_xml_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in input.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
        } else if ch == '>' && in_tag {
            in_tag = false;
            let low = tag_buf.trim().to_ascii_lowercase();
            if low == "br" || low == "br/" || low == "br /" {
                out.push('\n');
            }
        } else if in_tag {
            if tag_buf.len() < 16 {
                tag_buf.push(ch);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn normalize_raw_vtt(vtt: &str) -> Option<String> {
    let mut out = String::with_capacity(vtt.len() + 16);
    for line in vtt.lines() {
        let clean: String = line
            .chars()
            .filter(|c| {
                (!c.is_control() || *c == '\t')
                    && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
            })
            .collect();
        out.push_str(clean.trim_end());
        out.push('\n');
        if out.len() > 900 * 1024 {
            break;
        }
    }
    out.contains("-->").then_some(out)
}

fn json3_to_webvtt(root: &Value) -> Option<String> {
    let events = root.get("events")?.as_array()?;
    let mut raw_cues: Vec<(u64, u64, String)> = Vec::new();
    for ev in events.iter().take(8000) {
        let Some(segs) = ev.get("segs").and_then(Value::as_array) else {
            continue;
        };
        let start_ms = ev.get("tStartMs").and_then(Value::as_u64).unwrap_or(0);
        let dur_ms = ev
            .get("dDurationMs")
            .and_then(Value::as_u64)
            .unwrap_or(3000)
            .clamp(200, 30_000);
        let mut buf = String::new();
        for seg in segs {
            if let Some(t) = seg.get("utf8").and_then(Value::as_str) {
                buf.push_str(t);
            }
        }
        let text = clean_cue_text(&buf);
        if text.is_empty() {
            continue;
        }
        raw_cues.push((start_ms, start_ms.saturating_add(dur_ms), text));
    }
    emit_cues_as_vtt(&mut raw_cues)
}

fn xml_transcript_to_webvtt(xml: &str) -> Option<String> {
    let mut raw_cues: Vec<(u64, u64, String)> = Vec::new();
    let mut rest = xml;
    while let Some(open_idx) = rest.find("<text") {
        rest = &rest[open_idx + 5..];
        let Some(tag_end) = rest.find('>') else {
            break;
        };
        let attrs = &rest[..tag_end];
        let after_open = &rest[tag_end + 1..];
        if attrs.trim_end().ends_with('/') {
            rest = after_open;
            continue;
        }
        let Some(close_idx) = after_open.find("</text>") else {
            break;
        };
        let inner = &after_open[..close_idx];
        rest = &after_open[close_idx + 7..];

        let start_secs = extract_xml_attr(attrs, "start")
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        let dur_secs = extract_xml_attr(attrs, "dur")
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(3.0)
            .clamp(0.2, 30.0);
        if !start_secs.is_finite() || start_secs < 0.0 {
            continue;
        }
        let start_ms = (start_secs * 1000.0).round() as u64;
        let end_ms = start_ms.saturating_add((dur_secs * 1000.0).round() as u64);
        let unescaped = decode_xml_entities(inner);
        let text = clean_cue_text(&unescaped);
        if !text.is_empty() {
            raw_cues.push((start_ms, end_ms, text));
        }
        if raw_cues.len() >= 8000 {
            break;
        }
    }
    emit_cues_as_vtt(&mut raw_cues)
}

fn extract_xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    for quote in ['"', '\''] {
        let pat = format!("{name}={quote}");
        if let Some(idx) = attrs.find(&pat) {
            let tail = &attrs[idx + pat.len()..];
            if let Some(end) = tail.find(quote) {
                return Some(&tail[..end]);
            }
        }
    }
    None
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn clean_cue_text(raw: &str) -> String {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let clean = sanitize_text(line, 240);
        if !clean.is_empty() {
            lines.push(clean.replace("-->", "->"));
        }
    }
    lines.join("\n")
}

fn emit_cues_as_vtt(cues: &mut [(u64, u64, String)]) -> Option<String> {
    if cues.is_empty() {
        return None;
    }
    cues.sort_by_key(|c| c.0);
    // Clamp rolling ASR overlaps where next cue starts before previous cue ends.
    for i in 0..cues.len().saturating_sub(1) {
        let next_start = cues[i + 1].0;
        if cues[i].1 > next_start && next_start > cues[i].0 + 80 {
            cues[i].1 = next_start;
        }
    }

    let mut out = String::from("WEBVTT\n\n");
    let mut emitted = 0usize;
    for (start_ms, end_ms, text) in cues.iter() {
        if *end_ms <= *start_ms || *end_ms > MAX_HORIZON_MS {
            continue;
        }
        let chunk = format!(
            "{} --> {}\n{}\n\n",
            format_vtt_ts(*start_ms),
            format_vtt_ts(*end_ms),
            text
        );
        if out.len() + chunk.len() > 900 * 1024 {
            break;
        }
        out.push_str(&chunk);
        emitted += 1;
    }
    (emitted > 0).then_some(out)
}

fn format_vtt_ts(ms: u64) -> String {
    let hours = ms / 3_600_000;
    let mins = (ms / 60_000) % 60;
    let secs = (ms / 1_000) % 60;
    let millis = ms % 1_000;
    format!("{hours:02}:{mins:02}:{secs:02}.{millis:03}")
}

/// Parses `sponsor.ajay.app/api/skipSegments` JSON array and normalizes intervals
/// into sorted, strictly non-overlapping `SkipRange` items (`<= 64`, `<= 7d`).
pub fn parse_sponsorblock_segments(body: &[u8]) -> Vec<SkipRange> {
    let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(body) else {
        return Vec::new();
    };
    let mut raw: Vec<(u64, u64, &'static str)> = Vec::new();
    for item in items.iter().take(256) {
        let Some(seg) = item.get("segment").and_then(Value::as_array) else {
            continue;
        };
        if seg.len() != 2 {
            continue;
        }
        let (Some(s), Some(e)) = (seg[0].as_f64(), seg[1].as_f64()) else {
            continue;
        };
        if !s.is_finite() || !e.is_finite() || s < 0.0 || e <= s {
            continue;
        }
        let start_ms = (s * 1000.0).round() as u64;
        let end_ms = ((e * 1000.0).round() as u64).min(MAX_HORIZON_MS);
        if end_ms.saturating_sub(start_ms) < 500 {
            continue;
        }
        let cat = item
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("sponsor");
        raw.push((start_ms, end_ms, category_label(cat)));
    }

    raw.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut out: Vec<SkipRange> = Vec::new();
    let mut prev_end = 0u64;
    for (mut start_ms, end_ms, label) in raw {
        if start_ms < prev_end {
            start_ms = prev_end;
        }
        if end_ms.saturating_sub(start_ms) < 500 || end_ms > MAX_HORIZON_MS {
            continue;
        }
        prev_end = end_ms;
        out.push(SkipRange {
            start_ms: WireU64(start_ms),
            end_ms: WireU64(end_ms),
            label: label.into(),
        });
        if out.len() >= 64 {
            break;
        }
    }
    out
}

fn category_label(cat: &str) -> &'static str {
    match cat {
        "sponsor" => "跳过赞助商广告",
        "selfpromo" => "跳过自我推广",
        "intro" => "跳过片头动画",
        "outro" => "跳过片尾鸣谢",
        "interaction" => "跳过订阅三连提醒",
        "music_offtopic" => "跳过非音乐片段",
        "preview" => "跳过前情提要",
        _ => "跳过标注片段",
    }
}
