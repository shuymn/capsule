use crate::{
    LIMIT,
    context::{Stamp, is_regular, read, read_regular, stamp},
    os::Strings,
    wire::Snapshot,
};
use regex_lite::Regex;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    ffi::CString,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Color {
    Red = 31,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    BrightBlack = 90,
}

#[derive(Default, Clone, Copy, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub fg: Option<Color>,
    pub bold: Option<bool>,
    pub dimmed: bool,
}

macro_rules! settings {
    ($name:ident { $($field:ident : $ty:ty = $value:expr),* }) => {
        #[derive(Deserialize)]
        #[serde(default,deny_unknown_fields)]
        pub struct $name { $(pub $field: $ty),* }
        impl Default for $name {
            fn default() -> Self { Self { $($field: $value),* } }
        }
    };
}
settings!(Mode { glyph: String = "❮".into(), style: Option<Style> = None });
settings!(Character {
    disabled: bool = false,
    glyph: String = "❯".into(),
    success_style: Style = Style::default(),
    error_style: Style = Style::default(),
    vicmd: Mode = Mode::default()
});
settings!(Directory {
    disabled: bool = false,
    style: Style = Style::default(),
    read_only_style: Style = Style::default()
});
settings!(Git {
    disabled: bool = false,
    icon: String = "\u{f418}".into(),
    connector: String = "on".into(),
    style: Style = Style::default(),
    indicator_style: Style = Style::default(),
    state_style: Style = Style::default(),
    detached_hash_style: Style = Style::default()
});
settings!(Time {
    disabled: bool = true,
    format: String = "HH:MM:SS".into(),
    connector: String = "at".into(),
    style: Style = Style::default()
});
settings!(Duration {
    disabled: bool = false,
    threshold_ms: u64 = 2000,
    connector: String = "took".into(),
    style: Style = Style::default()
});
settings!(Connectors {
    style: Style = Style::default()
});

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Plan {
    schema_version: u32,
    pub character: Character,
    pub directory: Directory,
    pub git: Git,
    pub time: Time,
    pub cmd_duration: Duration,
    pub connectors: Connectors,
    pub color_map: BTreeMap<Color, u8>,
    pub module: Vec<Module>,
    #[serde(skip)]
    pub ops: Vec<Op>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    name: String,
    #[serde(default)]
    when: When,
    values: BTreeMap<String, Value>,
    format: Option<String>,
    pub icon: Option<String>,
    pub connector: Option<String>,
    #[serde(default)]
    pub style: Style,
    pub arbitration: Option<Arbitration>,
    pub slot: Option<String>,
    #[serde(skip)]
    parts: Vec<Part>,
    #[serde(skip)]
    active: bool,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct When {
    files: Vec<PathBuf>,
    env: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arbitration {
    pub group: String,
    pub priority: u32,
}

#[derive(Deserialize)]
#[serde(transparent)]
struct Value {
    candidates: Vec<Candidate>,
    #[serde(skip)]
    cursor: usize,
    #[serde(skip)]
    ready: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Candidate {
    env: Option<String>,
    file: Option<PathBuf>,
    command: Option<Vec<String>>,
    regex: Option<String>,
    #[serde(skip)]
    capture: Option<Regex>,
    #[serde(skip)]
    op: Option<OpId>,
}

pub type OpId = usize;
pub enum State {
    Idle,
    Queued(PathBuf),
    Running,
    Done(Option<String>),
}
pub struct Op {
    pub argv: Strings,
    pub state: State,
}

impl Op {
    fn queue(&mut self, s: &Snapshot) {
        if matches!(self.state, State::Idle) {
            let name =
                std::str::from_utf8(self.argv.get(0)).expect("argv comes from UTF-8 configuration");
            self.state = s.executable(name).map_or(State::Done(None), State::Queued);
        }
    }
}

enum Part {
    Literal(String),
    Value(usize),
    Optional(Vec<Part>),
}

fn template(src: &mut &str, keys: &[&String], open: bool) -> Result<Vec<Part>, String> {
    let mut parts = vec![];
    let mut literal = String::new();
    while let Some(c) = src.chars().next() {
        *src = &src[c.len_utf8()..];
        if matches!(c, '{' | '[') && src.starts_with(c) {
            *src = &src[1..];
            literal.push(c);
        } else if c == '{' {
            let (key, rest) = src.split_once('}').ok_or("unclosed format variable")?;
            *src = rest;
            if matches!(key, "[" | "]") {
                literal.push_str(key);
                continue;
            }
            let i = keys
                .iter()
                .position(|k| *k == key)
                .ok_or("undefined format variable")?;
            parts.push(Part::Literal(std::mem::take(&mut literal)));
            parts.push(Part::Value(i));
        } else if c == '[' {
            parts.push(Part::Literal(std::mem::take(&mut literal)));
            parts.push(Part::Optional(template(src, keys, true)?));
        } else if c == ']' && open {
            parts.push(Part::Literal(literal));
            return Ok(parts);
        } else {
            literal.push(c);
        }
    }
    if open {
        return Err("unclosed optional format section".into());
    }
    parts.push(Part::Literal(literal));
    Ok(parts)
}

fn expand(parts: &[Part], values: &[&Value]) -> Option<String> {
    let mut text = String::new();
    for part in parts {
        match part {
            Part::Literal(literal) => text.push_str(literal),
            Part::Value(i) => text.push_str(values[*i].ready.as_ref()?),
            Part::Optional(inner) => {
                if let Some(s) = expand(inner, values) {
                    text.push_str(&s)
                }
            }
        }
    }
    Some(text)
}

fn name(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && !s.contains(['{', '}', '[', ']'])
        && !s.chars().any(char::is_control)
}

fn env(s: &str) -> bool {
    !s.is_empty() && !s.contains(['=', '\0'])
}

fn relative(p: &Path) -> bool {
    !p.is_absolute()
        && !p.as_os_str().is_empty()
        && !p.as_os_str().as_encoded_bytes().contains(&0)
        && !p
            .as_os_str()
            .as_encoded_bytes()
            .split(|b| *b == b'/')
            .any(|c| c == b"." || c == b"..")
}

impl Candidate {
    fn compile(&mut self, commands: &mut Vec<Vec<String>>) -> Result<(), String> {
        match (&self.env, &self.file, self.command.take()) {
            (Some(k), None, None) if env(k) => {}
            (None, Some(f), None) if relative(f) => {}
            (None, None, Some(args))
                if args.first().is_some_and(|x| {
                    !matches!(x.as_str(), "" | "." | "..")
                        && (!x.contains('/') || Path::new(x).is_absolute())
                }) && !args.iter().any(|x| x.contains('\0')) =>
            {
                self.op = Some(commands.iter().position(|a| a == &args).unwrap_or_else(|| {
                    commands.push(args);
                    commands.len() - 1
                }));
            }
            _ => return Err("invalid value source".into()),
        }
        if let Some(pattern) = self.regex.take() {
            let re = Regex::new(&pattern).map_err(|_| "invalid regex")?;
            if re.captures_len() < 2 {
                return Err("regex needs a capture group".into());
            }
            self.capture = Some(re);
        }
        Ok(())
    }

    fn extract(&self, text: &str) -> Option<String> {
        if text.len() > LIMIT {
            return None;
        }
        Some(
            match &self.capture {
                Some(re) => re.captures(text)?.get(1)?.as_str(),
                None => text,
            }
            .to_owned(),
        )
    }
}

impl Value {
    fn advance(&mut self, s: &Snapshot, ops: &mut [Op]) {
        while self.ready.is_none()
            && let Some(c) = self.candidates.get(self.cursor)
        {
            self.ready = if let Some(k) = &c.env {
                s.env(k).and_then(|v| c.extract(&v.to_string_lossy()))
            } else if let Some(p) = &c.file {
                read_regular(&s.cwd, p).and_then(|v| c.extract(String::from_utf8_lossy(&v).trim()))
            } else {
                let op = &mut ops[c.op.expect("compiled command has an operation")];
                op.queue(s);
                let State::Done(result) = &op.state else {
                    return;
                };
                result.as_deref().and_then(|v| c.extract(v))
            };
            self.cursor += 1;
        }
    }
}

impl Plan {
    fn parse(src: &str) -> Result<Self, String> {
        let mut p: Self = toml::from_str(src).map_err(|e| e.message().to_owned())?;
        if p.schema_version != 2 {
            return Err("expected schema_version = 2".into());
        }
        if !matches!(p.time.format.as_str(), "HH:MM" | "HH:MM:SS")
            || p.color_map
                .values()
                .any(|code| !matches!(code,30..=37|90..=97))
        {
            return Err("invalid time format or foreground code".into());
        }
        let mut commands = vec![
            "git --no-optional-locks status --porcelain=v2 --branch --show-stash"
                .split_whitespace()
                .map(String::from)
                .collect(),
        ];
        let mut names = HashSet::new();
        for m in &mut p.module {
            if !name(&m.name)
                || !names.insert(&m.name)
                || !matches!(m.slot.as_deref(), None | Some("line1" | "line2"))
                || m.arbitration.as_ref().is_some_and(|a| !name(&a.group))
                || m.when.files.iter().any(|f| !relative(f))
                || m.when.env.iter().any(|s| !env(s))
            {
                return Err("invalid module definition".into());
            }
            for (key, v) in &mut m.values {
                if !name(key) || v.candidates.is_empty() {
                    return Err("invalid value definition".into());
                }
                for c in &mut v.candidates {
                    c.compile(&mut commands)?
                }
            }
            let mut fmt = m.format.as_deref().unwrap_or("{value}");
            m.parts = template(&mut fmt, &m.values.keys().collect::<Vec<_>>(), false)?;
        }
        p.ops = commands
            .into_iter()
            .map(|args| Op {
                argv: Strings::new(
                    args.into_iter()
                        .map(|x| CString::new(x).expect("validated argv contains no NUL"))
                        .collect(),
                ),
                state: State::Idle,
            })
            .collect();
        Ok(p)
    }

    pub fn begin(&mut self, s: &Snapshot, git: bool) {
        for op in &mut self.ops {
            op.state = State::Idle;
        }
        if git {
            self.ops[0].queue(s);
        }
        for m in &mut self.module {
            let w = &m.when;
            m.active = (w.env.is_empty() || w.env.iter().any(|k| s.env(k).is_some()))
                && (w.files.is_empty() || w.files.iter().any(|f| is_regular(&s.cwd, f)));
            for v in m.values.values_mut() {
                v.cursor = 0;
                v.ready = None
            }
        }
        self.advance(s)
    }

    pub fn advance(&mut self, s: &Snapshot) {
        for m in self.module.iter_mut().filter(|m| m.active) {
            for v in m.values.values_mut() {
                v.advance(s, &mut self.ops)
            }
        }
    }

    pub fn observations(&self) -> Vec<Option<String>> {
        self.module
            .iter()
            .map(|m| {
                if !m.active {
                    return None;
                }
                expand(&m.parts, &m.values.values().collect::<Vec<_>>()).filter(|v| !v.is_empty())
            })
            .collect()
    }
}

#[derive(Default)]
pub struct Config {
    pub plan: Plan,
    seen: Option<Stamp>,
    source: Option<String>,
}

impl Config {
    pub fn reload(&mut self, s: &Snapshot) -> bool {
        let path = s
            .env("XDG_CONFIG_HOME")
            .map(Path::new)
            .filter(|p| p.is_absolute())
            .map(|p| p.join("capsule/config.toml"))
            .or_else(|| {
                s.env("HOME")
                    .map(Path::new)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(".config/capsule/config.toml"))
            });
        let found = path.and_then(|p| stamp(&p).map(|key| (key, p)));
        let seen = found.as_ref().map(|f| f.0);
        if self.seen == seen && !self.plan.ops.is_empty() {
            return false;
        }
        self.seen = seen;
        let source = match found {
            Some((_, path)) => read(&path)
                .ok_or_else(|| "cannot read config within 65536 bytes".to_owned())
                .and_then(|bytes| {
                    String::from_utf8(bytes).map_err(|_| "config must be UTF-8".to_owned())
                }),
            None => Ok("schema_version = 2".into()),
        };
        if source
            .as_ref()
            .is_ok_and(|text| Some(text) == self.source.as_ref())
        {
            return false;
        }
        match source.and_then(|text| Ok((Plan::parse(&text)?, text))) {
            Ok((plan, source)) => {
                self.plan = plan;
                self.source = Some(source);
                true
            }
            Err(e) => {
                eprintln!("capsule: {}", e.lines().next().unwrap_or("invalid config"));
                if self.plan.ops.is_empty() {
                    self.plan = Plan::parse("schema_version = 2").expect("valid built-in defaults")
                }
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_the_whole_plan_before_execution() {
        let module = "schema_version=2\n[[module]]\nname='v'\n";
        for value in [
            "[]",
            "[{}]",
            "[{env=''}]",
            "[{env='A=B'}]",
            "[{file='/tmp'}]",
            "[{file='x/../y'}]",
            "[{file='.'}]",
            "[{command=[]}]",
            "[{command=['']}]",
            "[{command=['.']}]",
            "[{command=['..']}]",
            "[{command=['./v']}]",
            "[{command=['bin/v']}]",
            "[{env='X',file='version'}]",
            "[{command=['v'],extra=true}]",
            "[{env='X',regex='('}]",
            "[{env='X',regex='no capture'}]",
        ] {
            assert!(
                Plan::parse(&format!("{module}values.value={value}")).is_err(),
                "{value}"
            );
        }
        for suffix in [
            "slot='line3'",
            "when.env=['']",
            "when.files=['../x']",
            "format='[x'",
            "format='{y}'",
            "format='{'",
            "style.fg='other'",
            "arbitration={group='',priority=0}",
            "[[module]]\nname='v'\nvalues.value=[{env='Y'}]",
        ] {
            assert!(
                Plan::parse(&format!("{module}values.value=[{{env='X'}}]\n{suffix}")).is_err(),
                "{suffix}"
            );
        }
    }
}
