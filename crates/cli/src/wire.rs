use crate::os::Strings;
use std::{
    collections::HashMap,
    ffi::{CString, OsStr, OsString},
    io::{self, ErrorKind::InvalidData, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

pub struct Snapshot {
    pub cwd: PathBuf,
    pub dir: CString,
    pub envp: Strings,
    index: HashMap<OsString, usize>,
}

impl Snapshot {
    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut fields = bytes.split(|&b| b == 0);
        let path = fields.next().filter(|p| !p.is_empty()).ok_or(InvalidData)?;
        let cwd = PathBuf::from(OsStr::from_bytes(path));
        let entries = bytes.iter().filter(|&&b| b == 0).count() / 2;
        let mut index = HashMap::with_capacity(entries);
        let mut env = Vec::with_capacity(entries);
        while let Some(name) = fields.next() {
            if name.is_empty() && bytes.len() == path.len() + 1 {
                break;
            }
            let val = fields.next().ok_or(InvalidData)?;
            index.insert(OsStr::from_bytes(name).to_owned(), env.len());
            let mut entry = Vec::with_capacity(name.len() + val.len() + 2);
            entry.extend_from_slice(name);
            entry.push(b'=');
            entry.extend_from_slice(val);
            env.push(CString::new(entry)?);
        }
        Ok(Self {
            cwd,
            dir: CString::new(path)?,
            envp: Strings::new(env),
            index,
        })
    }

    pub fn env(&self, name: &str) -> Option<&OsStr> {
        let i = *self.index.get(OsStr::new(name))?;
        Some(OsStr::from_bytes(&self.envp.get(i)[name.len() + 1..]))
    }

    pub fn executable(&self, name: &str) -> Option<PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        let runnable = |p: &Path| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        };
        if name.contains('/') {
            let path = PathBuf::from(name);
            return (path.is_absolute() && runnable(&path)).then_some(path);
        }
        std::env::split_paths(self.env("PATH").unwrap_or(OsStr::new("/usr/bin:/bin")))
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(name))
            .find(|p| runnable(p))
    }
}

#[derive(Default)]
pub struct Local {
    pub gen_id: u64,
    pub cols: usize,
    pub vicmd: bool,
    pub exit: i32,
    pub duration: Option<u64>,
}

pub enum Request {
    Start(Local, u64, Option<Snapshot>),
    Redraw(u64, usize, bool),
}

pub fn decode(bytes: &[u8]) -> io::Result<Option<(Request, usize)>> {
    let Some(end) = bytes.iter().position(|&b| b == b'\n') else {
        if bytes.len() > 524_288 {
            return Err(InvalidData.into());
        }
        return Ok(None);
    };
    let mut len = end + 1;
    let mut fields = std::str::from_utf8(&bytes[..end])
        .map_err(|_| InvalidData)?
        .split('\t');
    let mut next = || fields.next().ok_or(InvalidData);
    let tag = next()?;
    let gen_id = next()?.parse().map_err(|_| InvalidData)?;
    let request = match tag {
        "L" => Request::Redraw(
            gen_id,
            next()?.parse().map_err(|_| InvalidData)?,
            next()? == "vicmd",
        ),
        "S" | "G" => {
            let id = next()?.parse().map_err(|_| InvalidData)?;
            let exit = next()?.parse().map_err(|_| InvalidData)?;
            let duration = match next()? {
                "" => None,
                ms => Some(ms.parse().map_err(|_| InvalidData)?),
            };
            let cols = next()?.parse().map_err(|_| InvalidData)?;
            let vicmd = next()? == "vicmd";
            let snap = if tag == "S" {
                let size: usize = next()?.parse().map_err(|_| InvalidData)?;
                if size > 262_144 || len + size > 524_288 {
                    return Err(InvalidData.into());
                }
                let Some(payload) = bytes[len..].get(..size) else {
                    return Ok(None);
                };
                len += size;
                Some(Snapshot::decode(payload)?)
            } else {
                None
            };
            Request::Start(
                Local {
                    gen_id,
                    exit,
                    duration,
                    cols,
                    vicmd,
                },
                id,
                snap,
            )
        }
        _ => return Err(InvalidData.into()),
    };
    if fields.next().is_some() {
        return Err(InvalidData.into());
    }
    Ok(Some((request, len)))
}

pub fn respond(out: &mut Vec<u8>, id: u64, lines: [String; 2], complete: bool) -> io::Result<()> {
    write!(out, "R\t{id}")?;
    for line in lines {
        out.push(b'\t');
        for byte in line.bytes() {
            match byte {
                b'\\' => out.extend_from_slice(br"\\"),
                b'\t' => out.extend_from_slice(br"\t"),
                b'\n' => out.extend_from_slice(br"\n"),
                b'\r' => out.extend_from_slice(br"\r"),
                _ => out.push(byte),
            }
        }
    }
    writeln!(out, "\t{}", u8::from(complete))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_frames_and_payload_sizes_have_inclusive_bounds() {
        let mut bytes = b"S\t1\t1\t0\t\t80\tmain\t262144\n".to_vec();
        let header = bytes.len();
        bytes.extend_from_slice(b"/\0PAD\0");
        bytes.resize(header + 262_144, b'x');
        assert!(decode(&bytes[..bytes.len() - 1]).unwrap().is_none());
        assert_eq!(decode(&bytes).unwrap().unwrap().1, bytes.len());
        let mut partial = vec![b'x'; 524_288];
        assert!(decode(&partial).unwrap().is_none());
        partial.push(b'x');
        for bad in [
            partial.as_slice(),
            b"S\t1\t1\t0\t\t80\tmain\t262145\n",
            b"L\t1\t\xff\tmain\n",
        ] {
            assert_eq!(decode(bad).err().unwrap().kind(), InvalidData);
        }
    }

    #[test]
    fn snapshot_retains_raw_fields_and_empty_exports() {
        let s = Snapshot::decode(b"/\xff\0X\0\xfe\0EMPTY\0").unwrap();
        assert_eq!(s.cwd.as_os_str().as_bytes(), b"/\xff");
        assert_eq!(s.env("X").unwrap().as_bytes(), b"\xfe");
        assert_eq!(s.env("EMPTY"), Some(OsStr::new("")));
        assert_eq!(s.env("MISSING"), None);
        let empty = Snapshot::decode(b"/tmp\0").unwrap();
        assert_eq!(empty.cwd, Path::new("/tmp"));
        assert_eq!(empty.env("X"), None);
        for bad in [b"".as_slice(), b"/\0X"] {
            assert_eq!(Snapshot::decode(bad).err().unwrap().kind(), InvalidData);
        }
    }
}
