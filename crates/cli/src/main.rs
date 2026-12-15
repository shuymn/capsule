#![deny(unsafe_code)]

mod config;
mod context;
#[allow(unsafe_code)]
mod os;
mod render;
mod wire;
mod worker;

use std::{
    env,
    io::{self, Write},
    os::unix::ffi::OsStrExt,
};

const LIMIT: usize = 65_536;
const USAGE: &str = "Usage: capsule init zsh | preset | --version";

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let args: Vec<_> = args.iter().map(|s| s.as_bytes()).collect();
    match args.as_slice() {
        [b"--version" | b"-V"] => writeln!(io::stdout(), "capsule {}", env!("CARGO_PKG_VERSION")),
        [b"--help" | b"-h"] => writeln!(io::stdout(), "{USAGE}"),
        [b"preset"] => io::stdout().write_all(include_bytes!("../../../examples/config.toml")),
        [b"init", b"zsh"] => {
            let exe = env::current_exe()?.canonicalize()?;
            let mut out = io::stdout().lock();
            out.write_all(b"typeset -g _CAPSULE_BIN='")?;
            for &byte in exe.as_os_str().as_bytes() {
                if byte == b'\'' {
                    out.write_all(b"'\\'")?;
                }
                out.write_all(&[byte])?;
            }
            writeln!(out, "'")?;
            out.write_all(include_bytes!("init.zsh"))
        }
        [b"worker"] => worker::run(),
        [b"fd-config"] => os::nonblock_stdio(),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
}
