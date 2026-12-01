use anyhow::{Context, Result, bail};
use std::path::Path;

const USAGE: &str = "usage: iota-bundle [install] BUNDLE.zip";

fn main() -> Result<()> {
    let mut arguments = std::env::args_os().skip(1);
    let first = arguments.next().context(USAGE)?;
    match (first.as_os_str(), arguments.next()) {
        (command, Some(bundle)) if command == "install" && arguments.next().is_none() => {
            iota_installer::install_linux_bundle(Path::new(&bundle))
        }
        (bundle, None) if bundle != "install" => {
            iota_installer::validate_linux_bundle(Path::new(bundle))
        }
        _ => bail!("{USAGE}"),
    }
}
