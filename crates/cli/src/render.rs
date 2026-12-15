use crate::{
    config::{
        Color::{self, *},
        Plan, Style,
    },
    context::{Context, Git},
    os,
    wire::Local,
};
use std::{collections::HashMap, fmt::Write};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

impl Style {
    fn base(self, fg: Color, bold: bool) -> Self {
        Self {
            fg: self.fg.or(Some(fg)),
            bold: self.bold.or(Some(bold)),
            ..self
        }
    }

    fn paint(self, s: &str, plan: &Plan, out: &mut String) {
        let styled = self.fg.is_some() || self.bold == Some(true) || self.dimmed;
        if styled {
            out.push_str("%{");
            if self.bold == Some(true) {
                out.push_str("\x1b[1m")
            }
            if self.dimmed {
                out.push_str("\x1b[2m")
            }
            if let Some(c) = self.fg {
                let code = plan.color_map.get(&c).copied().unwrap_or(c as u8);
                assert!(write!(out, "\x1b[{code}m").is_ok());
            }
            out.push_str("%}");
        }
        for c in s.chars() {
            match c {
                '%' => out.push_str("%%"),
                '$' | '`' | '\\' => {
                    out.push_str("%1<<\\");
                    out.push(c);
                    out.push_str("%<<")
                }
                _ => out.push(c),
            }
        }
        if styled {
            out.push_str("%{\x1b[0m%}")
        }
    }
}

#[derive(Default)]
struct Text {
    plain: String,
    spans: Vec<(usize, Style)>,
}

fn width(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.graphemes(true).map(UnicodeWidthStr::width).sum()
    }
}

impl Text {
    fn span(&mut self, start: usize, mut style: Style) {
        style.bold = style.bold.filter(|b| *b);
        if self.spans.last().is_none_or(|(_, prev)| *prev != style) {
            self.spans.push((start, style))
        }
    }

    fn push(&mut self, s: &str, style: Style) {
        if s.is_empty() {
            return;
        }
        self.span(self.plain.len(), style);
        for c in s.chars() {
            if c.is_control()
                || matches!(c,'\u{61c}'|'\u{200e}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            {
                self.plain.extend(c.escape_default());
            } else {
                self.plain.push(c)
            }
        }
    }

    fn word(&mut self, s: &str, style: Style) {
        if !self.plain.is_empty() && !s.is_empty() {
            self.push(" ", Style::default())
        }
        self.push(s, style)
    }

    fn join(parts: &[Self]) -> Self {
        let mut line = Self::default();
        for p in parts.iter().filter(|p| !p.plain.is_empty()) {
            if !line.plain.is_empty() {
                line.push(" ", Style::default())
            }
            for &(i, style) in &p.spans {
                line.span(line.plain.len() + i, style)
            }
            line.plain.push_str(&p.plain);
        }
        line
    }

    fn truncate(&mut self, cols: usize) {
        if self.plain.len() <= 2048 && width(&self.plain) <= cols {
            return;
        }
        let mut w = 0;
        let mut end = 0;
        for g in self.plain.graphemes(true) {
            w += g.width();
            if w >= cols || end + g.len() > 2048 - "…".len() {
                break;
            }
            end += g.len();
        }
        self.plain.truncate(end);
        self.spans.retain(|(start, _)| *start == 0 || *start < end);
        self.plain.push('…');
    }

    fn serialize(&self, p: &Plan) -> String {
        let mut out = String::new();
        for (i, &(start, style)) in self.spans.iter().enumerate() {
            let end = self.spans.get(i + 1).map_or(self.plain.len(), |s| s.0);
            style.paint(&self.plain[start..end], p, &mut out);
        }
        out
    }
}

fn fit_line(mut segments: Vec<Text>, cols: usize, p: &Plan) -> String {
    if cols == 0 {
        return String::new();
    }
    while !segments.is_empty() {
        let mut line = Text::join(&segments);
        if width(&line.plain) > cols {
            let right = Text::join(&segments[1..]);
            let overhead = width(&right.plain) + usize::from(!right.plain.is_empty());
            if overhead >= cols {
                segments.pop();
                continue;
            }
            segments[0].truncate(cols - overhead);
            line = Text::join(&[segments.remove(0), right]);
        }
        line.truncate(cols);
        return line.serialize(p);
    }
    String::new()
}

fn elapsed(ms: u64) -> String {
    let secs = ms / 1000;
    let mut s = String::new();
    for (n, suffix) in [
        (secs / 86400, 'd'),
        (secs / 3600 % 24, 'h'),
        (secs / 60 % 60, 'm'),
        (secs % 60, 's'),
    ] {
        if n > 0 || (suffix == 's' && s.is_empty()) {
            assert!(write!(s, "{n}{suffix}").is_ok());
        }
    }
    s
}

pub fn render(
    p: &Plan,
    c: &Context,
    l: &Local,
    git: &Git,
    modules: &[Option<String>],
) -> [String; 2] {
    let mut lines = [Vec::new(), Vec::new()];
    let segment = |connector: &str, icon: &str, style: Style, text: &str| {
        let mut s = Text::default();
        s.word(connector, p.connectors.style);
        s.word(icon, style);
        s.word(text, style);
        s
    };
    let d = &p.directory;
    if !d.disabled {
        let mut s = segment("", "", d.style.base(Cyan, true), &c.directory);
        if c.readonly {
            s.word("\u{f023}", d.read_only_style.base(Red, false))
        }
        lines[0].push(s);
    }
    let g = &p.git;
    let h = &git.head;
    if !g.disabled
        && (h.branch.is_some()
            || h.oid.is_some()
            || h.state.is_some()
            || !git.indicators.is_empty())
    {
        let style = g.style.base(Magenta, true);
        let mut s = segment(
            &g.connector,
            &g.icon,
            style,
            h.branch.as_deref().unwrap_or(""),
        );
        if h.branch.is_none()
            && let Some(id) = &h.oid
        {
            s.word("HEAD ", style);
            s.push(
                &format!("({})", &id[..7]),
                g.detached_hash_style.base(Green, true),
            )
        }
        if let Some(state) = &h.state {
            s.word(state, g.state_style.base(Yellow, true))
        }
        if !git.indicators.is_empty() {
            s.word(
                &format!("[{}]", git.indicators),
                g.indicator_style.base(Red, true),
            )
        }
        lines[0].push(s);
    }
    assert_eq!(p.module.len(), modules.len());
    let mut winners = HashMap::new();
    let eligible = || {
        p.module
            .iter()
            .zip(modules)
            .enumerate()
            .filter_map(|(i, (m, v))| Some((i, m, v.as_ref()?)))
    };
    for (i, m, _) in eligible() {
        if let Some(a) = &m.arbitration {
            let best = winners.entry(&a.group).or_insert((a.priority, i));
            *best = (*best).min((a.priority, i));
        }
    }
    for (i, m, text) in eligible() {
        if m.arbitration
            .as_ref()
            .is_some_and(|a| winners[&a.group].1 != i)
        {
            continue;
        }
        let slot = usize::from(m.slot.as_deref() == Some("line2"));
        lines[slot].push(segment(
            m.connector.as_deref().unwrap_or(""),
            m.icon.as_deref().unwrap_or(""),
            m.style.base(BrightBlack, true),
            text,
        ));
    }
    let d = &p.cmd_duration;
    if !d.disabled
        && let Some(ms) = l.duration.filter(|m| *m >= d.threshold_ms)
    {
        lines[0].push(segment(
            &d.connector,
            "",
            d.style.base(Yellow, true),
            &elapsed(ms),
        ));
    }
    let t = &p.time;
    if !t.disabled
        && let Some(time) = os::clock(t.format == "HH:MM:SS")
    {
        lines[1].push(segment(&t.connector, "", t.style.base(Yellow, true), &time));
    }
    let ch = &p.character;
    if !ch.disabled {
        let style = if l.exit == 0 {
            ch.success_style.base(Green, true)
        } else {
            ch.error_style.base(Red, true)
        };
        let (style, glyph) = if l.vicmd {
            (ch.vicmd.style.unwrap_or(style), &ch.vicmd.glyph)
        } else {
            (style, &ch.glyph)
        };
        lines[1].push(segment("", "", style, glyph));
    }
    lines.map(|line| fit_line(line, l.cols, p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_counts_complete_graphemes_before_escaping() {
        for (s, cells) in [
            ("e\u{301}", 1),
            ("👩🏽‍💻", 2),
            ("🇯🇵", 2),
            ("日本語", 6),
            ("%B", 2),
            ("لا", 2),
        ] {
            assert_eq!(width(s), cells);
        }
    }

    #[test]
    fn truncation_keeps_the_longest_whole_grapheme_prefix() {
        for s in [
            "e\u{301}xy",
            "👩🏽‍💻xy",
            "🇯🇵xy",
            "日本語",
            "abc",
            "x\u{301}👩🏽‍💻語",
        ] {
            for cols in 0..=width(s) {
                let mut line = Text::default();
                line.push(s, Style::default());
                let got = fit_line(vec![line], cols, &Plan::default());
                assert!(width(&got) <= cols);
                if cols == 0 {
                    assert!(got.is_empty());
                } else if cols == width(s) {
                    assert_eq!(got, s);
                } else {
                    let prefix = got.strip_suffix('…').unwrap();
                    assert!(s.grapheme_indices(true).any(|(i, _)| &s[..i] == prefix));
                    let next = s[prefix.len()..].graphemes(true).next().unwrap();
                    assert!(width(&got) + width(next) > cols);
                }
            }
        }
        let mut line = Text::default();
        line.push("👩", Style::default());
        line.push("🏽‍💻xy", Style::default().base(Blue, true));
        line.truncate(3);
        assert_eq!(line.plain, "👩🏽‍💻…");
    }

    #[test]
    fn controls_are_visible_before_width_calculation() {
        let mut t = Text::default();
        for c in ('\0'..='\u{9f}')
            .filter(|c| c.is_control())
            .chain(['\u{61c}', '\u{200e}', '\u{200f}'])
            .chain('\u{2028}'..='\u{202e}')
            .chain('\u{2066}'..='\u{2069}')
        {
            t.push(&c.to_string(), Style::default());
            assert!(t.plain.ends_with(&c.escape_default().to_string()));
        }
        assert!(!t.plain.chars().any(char::is_control));
    }

    #[test]
    fn quoted_backslashes_fit_the_shell_response_on_both_lines() {
        let mut plan = Plan::default();
        plan.character.glyph = "\\".repeat(32000);
        let c = Context {
            directory: plan.character.glyph.clone(),
            ..Context::default()
        };
        let l = Local {
            cols: u16::MAX.into(),
            ..Local::default()
        };
        let lines = render(&plan, &c, &l, &Git::default(), &[]);
        assert!(lines.iter().all(|s| s.contains('…')));
        let mut bytes = Vec::new();
        crate::wire::respond(&mut bytes, u64::MAX, lines, true).unwrap();
        assert!(bytes.len() <= 65_537);
    }
}
