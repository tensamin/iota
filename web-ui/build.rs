use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

fn assets(dir: &Path, root: &Path, output: &mut File) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_unstable_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            assets(&path, root, output)?;
        } else {
            let url = format!("/{}", path.strip_prefix(root).unwrap().display());
            writeln!(output, "    {url:?} => Some(include_bytes!({path:?})),")?;
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-env-changed=IOTA_WEB_DIST");
    let source = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let dist = env::var_os("IOTA_WEB_DIST")
        .map(|path| source.join(path))
        .unwrap_or_else(|| source.join("dist"));
    println!("cargo:rerun-if-changed={}", dist.display());

    if !dist.join("index.html").is_file() {
        return Err(io::Error::other(
            "Iota web UI is missing. Run pnpm install --frozen-lockfile and pnpm build in web-ui.",
        ));
    }

    let mut bundled =
        File::create(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("assets.rs"))?;
    writeln!(
        bundled,
        "fn asset(path: &str) -> Option<&'static [u8]> {{ match path {{"
    )?;
    assets(&dist, &dist, &mut bundled)?;
    writeln!(bundled, "    _ => None, }} }}")
}
