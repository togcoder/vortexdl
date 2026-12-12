//! Pure helpers shared by the scheduler, completion hooks and desktop clipboard monitor.
use chrono::{DateTime, Utc};
use reqwest::Url;
use std::collections::HashSet;
use vortex_core::DownloadState;

pub fn is_schedule_due(scheduled_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    scheduled_at.is_some_and(|at| at <= now)
}

pub fn normalize_expected_sha256(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let lower = raw.to_ascii_lowercase();
    let hash = lower.strip_prefix("sha256:").unwrap_or(&lower).trim();
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("SHA-256 phải gồm đúng 64 ký tự hex (0-9, a-f).".into());
    }
    Ok(Some(hash.to_owned()))
}

pub fn sha256_matches(expected: &str, actual: &str) -> bool {
    matches!((normalize_expected_sha256(Some(expected)), normalize_expected_sha256(Some(actual))),
        (Ok(Some(a)), Ok(Some(b))) if a == b)
}

pub fn sha256_mismatch(expected: Option<&str>, actual: Option<&str>) -> Option<String> {
    let expected = expected?;
    let actual = actual.unwrap_or("không có mã kiểm tra");
    (!sha256_matches(expected, actual))
        .then(|| format!("SHA-256 không khớp (mong đợi {expected}, nhận {actual})"))
}

pub fn queue_idle_should_fire<'a>(
    states: impl IntoIterator<Item = &'a DownloadState>,
    completed_in_session: bool,
    already_fired: bool,
) -> bool {
    completed_in_session
        && !already_fired
        && !states.into_iter().any(|state| {
            matches!(
                state,
                DownloadState::Queued
                    | DownloadState::Probing
                    | DownloadState::Downloading
                    | DownloadState::WaitingForNetwork { .. }
                    | DownloadState::Verifying
                    | DownloadState::NeedsRefresh { .. }
            )
        })
}

/// Find the first standalone HTTP(S) link in prose, retaining URL query strings.
pub fn extract_first_http_url(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
        .filter_map(|word| {
            let start = word.to_ascii_lowercase().find("http")?;
            let candidate = word[start..].trim_end_matches(['.', ',', ';', '!', ')', ']', '}']);
            let parsed = Url::parse(candidate).ok()?;
            (matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some())
                .then(|| parsed.to_string())
        })
        .next()
}

pub fn clipboard_url_is_new<'a>(
    url: &str,
    previous: Option<&str>,
    existing: impl IntoIterator<Item = &'a str>,
) -> bool {
    previous != Some(url)
        && !existing.into_iter().any(|raw| {
            Url::parse(raw)
                .map(|parsed| parsed.as_str() == url)
                .unwrap_or(raw == url)
        })
}

pub(crate) fn powershell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// A small attribute scanner for static HTML. It deliberately does not execute scripts.
/// Quoted/unquoted href/src attributes are supported; filters are file extensions.
pub fn parse_site_links(html: &str, base: &Url, filters: &[String], limit: usize) -> Vec<String> {
    let filters: Vec<String> = filters
        .iter()
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let mut seen = HashSet::new();
    let mut links = Vec::new();
    if limit == 0 {
        return links;
    }
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        let href = lower[pos..].find("href").map(|n| (pos + n, 4));
        let src = lower[pos..].find("src").map(|n| (pos + n, 3));
        let Some((at, len)) = [href, src].into_iter().flatten().min_by_key(|v| v.0) else {
            break;
        };
        pos = at + len;
        if at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || matches!(bytes[at - 1], b'-' | b'_'))
        {
            continue;
        }
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if bytes.get(pos) != Some(&b'=') {
            continue;
        }
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let quote = bytes
            .get(pos)
            .copied()
            .filter(|c| matches!(c, b'\'' | b'"'));
        if quote.is_some() {
            pos += 1;
        }
        let start = pos;
        while pos < bytes.len()
            && match quote {
                Some(q) => bytes[pos] != q,
                None => !bytes[pos].is_ascii_whitespace() && bytes[pos] != b'>',
            }
        {
            pos += 1;
        }
        let raw = html[start..pos].replace("&amp;", "&").replace("&#38;", "&");
        if quote.is_some() && pos < bytes.len() {
            pos += 1;
        }
        let Ok(mut url) = base.join(raw.trim()) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            continue;
        }
        url.set_fragment(None);
        let path = url.path().to_ascii_lowercase();
        if !filters.is_empty() && !filters.iter().any(|ext| path.ends_with(&format!(".{ext}"))) {
            continue;
        }
        let url = url.to_string();
        if seen.insert(url.clone()) {
            links.push(url);
            if links.len() >= limit {
                break;
            }
        }
    }
    links
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_checks_none_future_equal_and_past() {
        let now = Utc::now();
        assert!(!is_schedule_due(None, now));
        assert!(!is_schedule_due(
            Some(now + chrono::Duration::seconds(1)),
            now
        ));
        assert!(is_schedule_due(Some(now), now));
        assert!(is_schedule_due(
            Some(now - chrono::Duration::seconds(1)),
            now
        ));
    }

    #[test]
    fn sha256_normalizes_prefix_case_and_rejects_invalid_input() {
        let hash = "aB".repeat(32);
        assert_eq!(
            normalize_expected_sha256(Some(&format!(" SHA256: {hash} "))).unwrap(),
            Some("ab".repeat(32))
        );
        assert!(sha256_matches(&hash, &"ab".repeat(32)));
        assert!(!sha256_matches(&hash, &"cd".repeat(32)));
        assert!(normalize_expected_sha256(Some(" ")).unwrap().is_none());
        for bad in ["abc", &"g".repeat(64), &"a".repeat(65)] {
            assert!(normalize_expected_sha256(Some(bad)).is_err());
        }
        assert!(sha256_mismatch(Some(&hash), None).is_some());
    }

    #[test]
    fn idle_queue_fires_only_once_after_a_completion_and_blocks_needs_refresh() {
        let idle = [DownloadState::Paused, DownloadState::Completed];
        assert!(queue_idle_should_fire(&idle, true, false));
        assert!(!queue_idle_should_fire(&idle, false, false));
        assert!(!queue_idle_should_fire(&idle, true, true));
        for active in [
            DownloadState::Queued,
            DownloadState::Probing,
            DownloadState::Downloading,
            DownloadState::Verifying,
            DownloadState::WaitingForNetwork {
                reason: "offline".into(),
                retry_in_ms: 1,
                attempt: 1,
            },
            DownloadState::NeedsRefresh {
                status: 403,
                reason: "expired".into(),
            },
        ] {
            assert!(!queue_idle_should_fire(
                [&DownloadState::Completed, &active],
                true,
                false
            ));
        }
    }

    #[test]
    fn clipboard_extracts_http_urls_and_deduplicates_normalized_urls() {
        assert_eq!(
            extract_first_http_url("Tải <https://example.com/a.zip?q=1&b=2> nhé"),
            Some("https://example.com/a.zip?q=1&b=2".into())
        );
        assert_eq!(
            extract_first_http_url("(http://localhost:123/a.zip)."),
            Some("http://localhost:123/a.zip".into())
        );
        assert!(extract_first_http_url("ftp://host/a file:///C:/secret http://").is_none());
        let url = "https://example.com/";
        assert!(!clipboard_url_is_new(url, Some(url), []));
        assert!(!clipboard_url_is_new(url, None, ["https://example.com"]));
        assert!(clipboard_url_is_new(url, Some("https://example.org/"), []));
    }

    #[test]
    fn grabber_resolves_filters_deduplicates_and_limits_static_links() {
        let base = Url::parse("https://example.com/gallery/index.html").unwrap();
        let html = r#"<a href='../a.ZIP?x=1&amp;b=2'>A</a><img SRC="/b.jpg"><a href=/b.jpg#x>B</a><a href='javascript:bad()'>bad</a><a href='https://other.org/c.pdf'>C</a><a data-href='/ignored.zip'>no</a>"#;
        assert_eq!(
            parse_site_links(html, &base, &["zip".into(), ".jpg".into()], 10),
            vec![
                "https://example.com/a.ZIP?x=1&b=2",
                "https://example.com/b.jpg"
            ]
        );
        assert_eq!(parse_site_links(html, &base, &[], 1).len(), 1);
        assert!(parse_site_links(html, &base, &[], 0).is_empty());
    }

    #[test]
    fn powershell_paths_escape_apostrophes() {
        assert_eq!(
            powershell_quote("C:\\O'Brien\\a.zip"),
            "'C:\\O''Brien\\a.zip'"
        );
    }
}
