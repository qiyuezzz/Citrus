//! 格式化包大小，将更新说明转换为 Pango 标记。

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else if bytes as f64 >= KB {
        format!("{:.0} KB", bytes as f64 / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_release_notes_markup(markdown: &str) -> String {
    let mut lines = Vec::new();
    let mut prev_blank = true;

    for raw in markdown.lines() {
        let trimmed_end = raw.trim_end();
        let trimmed = trimmed_end.trim_start();
        if trimmed.is_empty() {
            if !prev_blank {
                lines.push(String::new());
                prev_blank = true;
            }
            continue;
        }
        prev_blank = false;

        let indent_spaces = trimmed_end.len() - trimmed.len();
        if let Some(heading) = strip_markdown_heading(trimmed) {
            let formatted = format_inline_markup(heading);
            lines.push(format!("<b>{formatted}</b>"));
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let prefix = if indent_spaces >= 2 { "  • " } else { "• " };
            let formatted = format_inline_markup(item.trim_start());
            lines.push(format!("{prefix}{formatted}"));
        } else {
            lines.push(format_inline_markup(trimmed));
        }
    }

    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    if lines.is_empty() {
        "此版本未附带更新说明。".to_owned()
    } else {
        lines.join("\n")
    }
}

fn strip_markdown_heading(line: &str) -> Option<&str> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &line[hashes..];
        rest.strip_prefix(' ').map(str::trim)
    } else {
        None
    }
}

fn format_inline_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while !rest.is_empty() {
        let next_special = rest
            .char_indices()
            .find(|(_, ch)| matches!(ch, '*' | '`' | '['))
            .map(|(idx, _)| idx);

        let Some(pos) = next_special else {
            push_escaped_xml(&mut out, rest);
            break;
        };

        if pos > 0 {
            push_escaped_xml(&mut out, &rest[..pos]);
            rest = &rest[pos..];
        }

        if let Some(after_bold) = rest.strip_prefix("**")
            && let Some(end) = after_bold.find("**")
            && end > 0
        {
            out.push_str("<b>");
            push_escaped_xml(&mut out, &after_bold[..end]);
            out.push_str("</b>");
            rest = &after_bold[end + 2..];
            continue;
        }

        if let Some(after_code) = rest.strip_prefix('`')
            && let Some(end) = after_code.find('`')
            && end > 0
        {
            out.push_str("<tt>");
            push_escaped_xml(&mut out, &after_code[..end]);
            out.push_str("</tt>");
            rest = &after_code[end + 1..];
            continue;
        }

        if let Some(after_bracket) = rest.strip_prefix('[')
            && let Some(close_bracket) = after_bracket.find("](")
            && let Some(close_paren) = after_bracket[close_bracket + 2..].find(')')
        {
            let label = &after_bracket[..close_bracket];
            let url = &after_bracket[close_bracket + 2..close_bracket + 2 + close_paren];
            if !label.is_empty() && (url.starts_with("https://") || url.starts_with("http://")) {
                push_escaped_xml(&mut out, label);
                rest = &after_bracket[close_bracket + 2 + close_paren + 1..];
                continue;
            }
        }

        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            let mut buf = [0_u8; 4];
            push_escaped_xml(&mut out, ch.encode_utf8(&mut buf));
            rest = chars.as_str();
        }
    }

    out
}

fn push_escaped_xml(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
}
