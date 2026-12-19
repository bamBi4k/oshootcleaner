//! Filename presentation helper. Counts Unicode scalar values rather than UTF-8 bytes.

pub fn trim_file_name_for_display(name: &str, max_chars: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars {
        return name.to_owned();
    }
    if max_chars <= 1 {
        return "…".chars().take(max_chars).collect();
    }

    let dot = chars.iter().rposition(|c| *c == '.');
    let (base, extension) = match dot {
        Some(i) if i > 0 && i + 1 < chars.len() => (&chars[..i], &chars[i..]),
        _ => (&chars[..], &[][..]),
    };
    let room = max_chars.saturating_sub(extension.len()).saturating_sub(1);
    if room == 0 {
        return chars.iter().take(max_chars - 1).collect::<String>() + "…";
    }
    let head_len = room * 6 / 10;
    let tail_len = room - head_len;
    let mut out = String::with_capacity(name.len().min(max_chars * 4));
    out.extend(base.iter().take(head_len));
    out.push('…');
    if tail_len > 0 {
        out.extend(base.iter().skip(base.len().saturating_sub(tail_len)));
    }
    out.extend(extension.iter());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_extension_visible() {
        assert_eq!(
            trim_file_name_for_display("42535636_5435_video_final_export_v2.mp4", 30),
            "42535636_5435_v…_export_v2.mp4"
        );
    }

    #[test]
    fn preserves_unicode_and_short_names() {
        assert_eq!(trim_file_name_for_display("Foto.jpg", 20), "Foto.jpg");
        assert!(
            trim_file_name_for_display("長い名前の写真ファイル.jpg", 12)
                .chars()
                .count()
                <= 12
        );
    }

    #[test]
    fn handles_tiny_limits() {
        assert_eq!(trim_file_name_for_display("long-name.txt", 1), "…");
        assert_eq!(trim_file_name_for_display("long-name.txt", 0), "");
    }
}
