//! The keyless QQ and Kugou endpoints return QRC and LRC, respectively.
//! https://docs.betterlyrics.org/reference/get-lyrics
//! https://docs.betterlyrics.org/docs/qrc-format
use super::{Lyrics, Query, stamp};

fn timing(tag: &str) -> Option<(u64, u64)> {
    let (start, duration) = tag.split_once(',')?;
    Some((start.parse().ok()?, duration.parse().ok()?))
}

// Extract only the fixed lyric attribute. No XML entity expansion or network access.
fn qrc_body(xml: &str) -> Option<String> {
    let body = xml.split_once("LyricContent=\"")?.1.split_once('"')?.0;
    Some(
        body.replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

fn qrc_line(line: &str, out: &mut String) -> Option<()> {
    let (tag, mut remaining) = line.strip_prefix('[')?.split_once(']')?;
    let (start, duration) = timing(tag)?;
    let end = start.checked_add(duration)?;
    out.push_str(&format!("[{}]", stamp(start)));
    let mut previous = start;
    let mut timed = false;
    // Each token is FOLLOWED by its absolute start and duration. Retain
    // ordinary parentheses in the lyrics when looking for a timestamp.
    let mut offset = 0;
    while let Some((head, tail)) = remaining[offset..].split_once('(') {
        let index = offset + head.len();
        let Some((numbers, rest)) = tail.split_once(')') else {
            break;
        };
        let Some((time, _)) = timing(numbers) else {
            offset = index + 1;
            continue;
        };
        if time < previous || time > end {
            return None;
        }
        previous = time;
        timed = true;
        let token = &remaining[..index];
        out.push_str(&format!("<{}>{token}", stamp(time)));
        remaining = rest;
        offset = 0;
    }
    out.push_str(remaining);
    if timed && end > previous {
        out.push_str(&format!("<{}>", stamp(end)));
    }
    out.push('\n');
    Some(())
}

pub(super) fn decode(query: &Query, provider: &str, raw: &str) -> Option<String> {
    let qrc = provider == "qq";
    let body = if qrc { qrc_body(raw)? } else { raw.to_owned() };
    let mut output = String::new();
    for line in body.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some((tag, value)) = line
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .and_then(|s| s.split_once(':'))
        {
            match tag {
                "ar" if !value.trim().is_empty() && !query.same_artist(value) => return None,
                "ti" if !value.trim().is_empty() && !query.same_title(value) => return None,
                "offset" => {
                    output.push_str(line);
                    output.push('\n');
                }
                _ => {}
            }
        } else if qrc && line.starts_with('[') {
            qrc_line(line, &mut output)?;
        } else if !qrc {
            output.push_str(line);
            output.push('\n');
        }
    }
    let lyrics = Lyrics::parse(&output);
    if !lyrics.synced || lyrics.lines.iter().filter(|(_, s)| !s.is_empty()).count() < 2 {
        return None;
    }
    let last = lyrics.lines.last()?.0;
    (query.seconds == 0 || last <= f64::from(query.seconds) + 4.).then_some(output)
}
