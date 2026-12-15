use std::{collections::BTreeSet, fs, path::Path};

#[test]
fn runtime_dependencies_stay_explicit() {
    let names = "libc rustix serde toml regex-lite unicode-segmentation unicode-width";
    let allowed: BTreeSet<_> = names.split_whitespace().collect();
    let root: toml::Table = toml::from_str(include_str!("../../../Cargo.toml")).unwrap();
    let cli: toml::Table = toml::from_str(include_str!("../Cargo.toml")).unwrap();
    let direct = cli["dependencies"].as_table().unwrap();
    let shared = root["workspace"]["dependencies"].as_table().unwrap();
    for deps in [shared, direct] {
        let keys: BTreeSet<_> = deps.keys().map(String::as_str).collect();
        assert_eq!(keys, allowed);
        assert!(deps.values().all(|d| d.get("package").is_none()));
    }
    assert!(cli.get("target").is_none());
    let inherit = toml::Value::Boolean(true);
    assert!(direct.values().all(|d| d["workspace"] == inherit));
}

#[test]
fn implementation_stays_small_and_ffi_stays_in_os() -> std::io::Result<()> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let deny = "#![deny(unsafe_code)]";
    let allow = "#[allow(unsafe_code)]\nmod os;";
    let mut dirs = vec![src.clone()];
    let mut lines = 0;
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let mut code = fs::read_to_string(&path)?;
                lines += code.lines().count();
                if path == src.join("main.rs") {
                    assert!(code.starts_with(deny) && code.contains(allow));
                    code = code.replacen(deny, "", 1).replacen(allow, "", 1);
                }
                if path != src.join("os.rs") {
                    assert!(!code.contains("unsafe"), "{}", path.display());
                }
            }
        }
    }
    assert!(lines <= 2000, "{lines} Rust lines");
    let zsh = fs::read_to_string(src.join("init.zsh"))?.lines().count();
    assert!(zsh <= 360, "{zsh} zsh lines");
    Ok(())
}
