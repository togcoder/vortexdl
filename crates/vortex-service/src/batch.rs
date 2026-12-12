/// Expands wildcard patterns inside a URL, supporting numeric (`[01..10]`, `[1..10:2]`)
/// and single-character alphabetical (`[a..f]`, `[A..F]`) ranges.
pub fn expand_batch_urls(pattern: &str, max_urls: usize) -> Result<Vec<String>, String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let Some(open_idx) = trimmed.find('[') else {
        return Ok(vec![trimmed.to_string()]);
    };
    let Some(rel_close) = trimmed[open_idx..].find(']') else {
        return Err("Unclosed '[' in batch URL pattern".into());
    };
    let close_idx = open_idx + rel_close;
    let prefix = &trimmed[..open_idx];
    let spec = &trimmed[open_idx + 1..close_idx];
    let suffix = &trimmed[close_idx + 1..];

    let tokens = expand_spec(spec, max_urls)?;
    let mut results = Vec::new();
    for tok in tokens {
        let combined = format!("{prefix}{tok}{suffix}");
        let sub = expand_batch_urls(&combined, max_urls)?;
        for url in sub {
            results.push(url);
            if results.len() > max_urls {
                return Err(format!("Batch expansion exceeds maximum limit of {max_urls} URLs"));
            }
        }
    }
    Ok(results)
}

fn expand_spec(spec: &str, max_urls: usize) -> Result<Vec<String>, String> {
    let (range_part, step) = match spec.split_once(':') {
        Some((r, s)) => {
            let parsed = s
                .trim()
                .parse::<usize>()
                .map_err(|_| format!("Invalid step '{s}' in [{spec}]"))?;
            if parsed == 0 {
                return Err("Step in batch pattern cannot be 0".into());
            }
            (r.trim(), parsed)
        }
        None => (spec.trim(), 1),
    };

    let Some((start_str, end_str)) = range_part.split_once("..") else {
        return Err(format!("Expected '..' range inside [{spec}]"));
    };
    let start_str = start_str.trim();
    let end_str = end_str.trim();

    if let (Ok(start_num), Ok(end_num)) = (start_str.parse::<u64>(), end_str.parse::<u64>()) {
        if start_num > end_num {
            return Err(format!("Start {start_num} > end {end_num} in [{spec}]"));
        }
        let width = if start_str.starts_with('0') && start_str.len() > 1 {
            start_str.len()
        } else if end_str.starts_with('0') && end_str.len() > 1 {
            end_str.len()
        } else {
            0
        };
        let mut out = Vec::new();
        let mut cur = start_num;
        while cur <= end_num {
            if width > 0 {
                out.push(format!("{cur:0width$}"));
            } else {
                out.push(cur.to_string());
            }
            if out.len() > max_urls {
                return Err(format!("Range [{spec}] exceeds maximum of {max_urls} items"));
            }
            cur = match cur.checked_add(step as u64) {
                Some(n) => n,
                None => break,
            };
        }
        return Ok(out);
    }

    if start_str.len() == 1 && end_str.len() == 1 {
        let a = start_str.chars().next().unwrap();
        let b = end_str.chars().next().unwrap();
        if a.is_ascii_alphabetic() && b.is_ascii_alphabetic() && a <= b {
            let mut out = Vec::new();
            let mut c = a as u8;
            let end_b = b as u8;
            while c <= end_b {
                out.push((c as char).to_string());
                c = c.saturating_add(step as u8);
            }
            return Ok(out);
        }
    }

    Err(format!("Unsupported wildcard range [{spec}]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_zero_padded_and_stepped_numeric_ranges() {
        let urls = expand_batch_urls("https://cdn.example.com/ep-[01..05:2].mp4", 100).unwrap();
        assert_eq!(
            urls,
            vec![
                "https://cdn.example.com/ep-01.mp4",
                "https://cdn.example.com/ep-03.mp4",
                "https://cdn.example.com/ep-05.mp4",
            ]
        );
    }

    #[test]
    fn expands_nested_numeric_and_alpha_ranges() {
        let urls = expand_batch_urls("https://example.com/[a..b]-[1..2].png", 100).unwrap();
        assert_eq!(
            urls,
            vec![
                "https://example.com/a-1.png",
                "https://example.com/a-2.png",
                "https://example.com/b-1.png",
                "https://example.com/b-2.png",
            ]
        );
    }
}
