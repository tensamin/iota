use crate::{install as install_file, run};
use anyhow::{Context, Result, bail};
use iota_paths::{IotaPaths, SYSTEM_DAEMON_EXECUTABLE};
use iota_updater::manifest::{ReleaseManifest, verify_same_release};
use std::{
    ffi::OsStr,
    fs, io,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt, chown, lchown},
    path::{Path, PathBuf},
    process::Command,
};

const DAEMON: &str = "iota-daemon.service";
const SOCKET: &str = "iota-daemon.socket";
const TIMER: &str = "iota-update.timer";
const UNITS: &str = "/usr/local/lib/systemd/system";
const DAEMON_UNIT: &str = "/usr/local/lib/systemd/system/iota-daemon.service";
const UPDATE_ENV: &str = "/etc/iota/update.env";
const CLI: &str = "/usr/local/bin/iota";
const SYSTEM_FILES: [(&str, &str); 6] = [
    ("systemd/iota-daemon.service", DAEMON_UNIT),
    (
        "systemd/iota-update.service",
        "/usr/local/lib/systemd/system/iota-update.service",
    ),
    (
        "systemd/iota-update.timer",
        "/usr/local/lib/systemd/system/iota-update.timer",
    ),
    ("systemd/sysusers.d/iota.conf", "/etc/sysusers.d/iota.conf"),
    ("systemd/update.env", UPDATE_ENV),
    (
        "systemd/tmpfiles.d/iota.conf",
        "/usr/local/lib/tmpfiles.d/iota.conf",
    ),
];
const RELEASE_FILES: [(&str, &str); 4] = [
    ("bin/iota", "0755"),
    ("bin/iota-daemon", "0755"),
    ("bin/iota-updater", "0755"),
    ("manifest.json", "0644"),
];

pub(super) fn install(staging: &Path, paths: &IotaPaths, version: &str) -> Result<()> {
    let current = paths.install_root.join("current");
    let socket_file = Path::new(UNITS).join(SOCKET);
    let daemon = Unit::query(DAEMON)?;
    let timer = Unit::query(TIMER)?;
    let socket = socket_file
        .try_exists()?
        .then(|| Unit::query(SOCKET))
        .transpose()?;
    let previous_web_release = (daemon.active && socket.is_none())
        .then(|| fs::canonicalize(&current))
        .transpose()
        .context("resolve previous web release")?;
    let previous = SYSTEM_FILES
        .iter()
        .map(|&(_, destination)| Path::new(destination))
        .chain([
            current.as_path(),
            socket_file.as_path(),
            Path::new(CLI),
            Path::new(SYSTEM_DAEMON_EXECUTABLE),
        ])
        .map(InstalledFile::capture)
        .collect::<Result<Vec<_>>>()?;
    let port = preserve_ui_port(&staging.join("systemd/update.env"))?;
    let (release, newly_staged) = stage_release(staging, &paths.install_root, version)?;

    let mut switched = false;
    let mut enable_daemon = false;
    let mut enable_timer = false;
    let mut start_timer = false;
    let mut disable_socket = false;
    let activate: Result<()> = (|| {
        for (source, destination) in SYSTEM_FILES {
            install_file(&staging.join(source), Path::new(destination), "0644")?;
        }
        run("systemd-sysusers", &[] as &[&str])?;
        for directory in ["/var/lib/iota", "/var/cache/iota", "/var/log/iota"] {
            run(
                "install",
                &["-d", "-m", "0750", "-o", "iota", "-g", "iota", directory],
            )?;
        }
        replace_link(&current, &release)?;
        replace_link(Path::new(CLI), &current.join("bin/iota"))?;
        replace_link(
            Path::new(SYSTEM_DAEMON_EXECUTABLE),
            &current.join("bin/iota-daemon"),
        )?;
        run("systemctl", &["daemon-reload"])?;

        switched = true;
        if socket.as_ref().is_some_and(|socket| socket.active) {
            run("systemctl", &["stop", SOCKET])?;
        }
        run("systemctl", &["restart", DAEMON])?;
        iota_updater::verify_systemd_daemon_ready(paths, &release, port)?;

        if let Some(socket) = &socket {
            if let Some(scope) = socket.enabled {
                disable_socket = true;
                run("systemctl", &["disable", scope, SOCKET])?;
            }
            fs::remove_file(&socket_file).context("remove retired Iota socket unit")?;
            run("systemctl", &["daemon-reload"])?;
        }
        if daemon.enabled.is_none() {
            enable_daemon = true;
            run("systemctl", &["enable", DAEMON])?;
        }
        if timer.enabled.is_none() {
            enable_timer = true;
            run("systemctl", &["enable", TIMER])?;
        }
        if !timer.active {
            start_timer = true;
            run("systemctl", &["start", TIMER])?;
        }
        Ok(())
    })();
    let Err(error) = activate else { return Ok(()) };

    let mut rollback_errors = Vec::new();
    if start_timer {
        record_rollback_error(&mut rollback_errors, run("systemctl", &["stop", TIMER]));
    }
    for (enabled, unit) in [(enable_daemon, DAEMON), (enable_timer, TIMER)] {
        if enabled {
            record_rollback_error(&mut rollback_errors, run("systemctl", &["disable", unit]));
        }
    }
    let stopped = !switched
        || record_rollback_error(&mut rollback_errors, run("systemctl", &["stop", DAEMON]));
    let mut daemon_files_restored = true;
    for file in previous {
        let restored = record_rollback_error(
            &mut rollback_errors,
            file.restore()
                .with_context(|| format!("restore {}", file.path.display())),
        );
        if matches!(
            file.path.to_str(),
            Some(UPDATE_ENV | DAEMON_UNIT | SYSTEM_DAEMON_EXECUTABLE)
        ) || file.path == current
            || file.path == socket_file
        {
            daemon_files_restored &= restored;
        }
    }
    let reloaded =
        record_rollback_error(&mut rollback_errors, run("systemctl", &["daemon-reload"]));
    if let Some(socket) = socket
        && disable_socket
        && let Some(scope) = socket.enabled
    {
        record_rollback_error(
            &mut rollback_errors,
            run("systemctl", &["enable", scope, SOCKET]),
        );
    }
    if switched && stopped && daemon_files_restored && reloaded {
        if socket.is_some_and(|socket| socket.active) {
            record_rollback_error(
                &mut rollback_errors,
                run("systemctl", &["start", SOCKET])
                    .and_then(|()| run("systemctl", &["is-active", "--quiet", SOCKET]))
                    .context("restore active socket"),
            );
        }
        if daemon.active {
            record_rollback_error(
                &mut rollback_errors,
                run("systemctl", &["start", DAEMON])
                    .and_then(|()| match previous_web_release {
                        Some(previous) => {
                            iota_updater::verify_systemd_daemon_ready(paths, &previous, port)
                        }
                        None => run("systemctl", &["is-active", "--quiet", DAEMON]),
                    })
                    .context("restore active daemon"),
            );
        }
    }
    if rollback_errors.is_empty()
        && newly_staged
        && let Err(cleanup_error) = fs::remove_dir_all(&release)
    {
        rollback_errors.push(format!(
            "remove failed release {}: {cleanup_error}",
            release.display()
        ));
    }
    if rollback_errors.is_empty() {
        Err(error.context("bundle activation failed. Previous service configuration restored"))
    } else {
        bail!(
            "bundle activation failed: {error:#}. Rollback failed: {}",
            rollback_errors.join(". ")
        )
    }
}

fn record_rollback_error(errors: &mut Vec<String>, result: Result<()>) -> bool {
    match result {
        Ok(()) => true,
        Err(error) => {
            errors.push(format!("{error:#}"));
            false
        }
    }
}

fn preserve_ui_port(staged_env: &Path) -> Result<u16> {
    let previous = match fs::read_to_string(UPDATE_ENV) {
        Ok(previous) => previous,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(iota_paths::DEFAULT_UI_PORT);
        }
        Err(error) => return Err(error).context("read installed updater environment"),
    };
    let mut ports = previous.lines().filter_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == "IOTA_UI_PORT").then_some(value.trim())
    });
    let Some(value) = ports.next() else {
        return Ok(iota_paths::DEFAULT_UI_PORT);
    };
    if ports.next().is_some() {
        bail!("duplicate IOTA_UI_PORT in {UPDATE_ENV}");
    }

    let value = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .or_else(|| {
            value
                .strip_prefix('\'')
                .and_then(|value| value.strip_suffix('\''))
        })
        .unwrap_or(value);
    let port: u16 = value
        .parse()
        .context("invalid IOTA_UI_PORT in installed updater environment")?;
    if port == 0 {
        bail!("IOTA_UI_PORT must be nonzero for systemd readiness verification");
    }
    writeln!(
        fs::OpenOptions::new().append(true).open(staged_env)?,
        "\nIOTA_UI_PORT={port}"
    )?;
    Ok(port)
}

fn stage_release(staging: &Path, root: &Path, version: &str) -> Result<(PathBuf, bool)> {
    let versions = root.join("versions");
    let destination = versions.join(version);
    if destination.try_exists()? {
        let read_manifest = |root: &Path| -> Result<ReleaseManifest> {
            let path = root.join("manifest.json");
            let file = fs::File::open(&path).with_context(|| format!("open {}", path.display()))?;
            serde_json::from_reader(file).with_context(|| format!("parse {}", path.display()))
        };
        verify_same_release(read_manifest(&destination)?, &read_manifest(staging)?)?;
        for (name, _) in RELEASE_FILES
            .into_iter()
            .filter(|(name, _)| name.starts_with("bin/"))
        {
            if !same_file_contents(&staging.join(name), &destination.join(name))
                .with_context(|| format!("compare installed release file {name}"))?
            {
                bail!("installed release {version} differs from the bundle at {name}");
            }
        }
        return Ok((destination, false));
    }
    fs::create_dir_all(&versions)?;
    let release = tempfile::tempdir_in(&versions)?;
    for (name, mode) in RELEASE_FILES {
        install_file(&staging.join(name), &release.path().join(name), mode)?;
    }
    fs::set_permissions(release.path(), fs::Permissions::from_mode(0o755))?;
    fs::rename(release.path(), &destination).context("publish staged bundle release")?;
    Ok((destination, true))
}

fn same_file_contents(left: &Path, right: &Path) -> io::Result<bool> {
    let mut left = fs::File::open(left)?;
    let mut right = fs::File::open(right)?;
    let mut remaining = left.metadata()?.len();
    if remaining != right.metadata()?.len() {
        return Ok(false);
    }

    let mut left_bytes = [0; 8192];
    let mut right_bytes = [0; 8192];
    while remaining > 0 {
        let length = remaining.min(left_bytes.len() as u64) as usize;
        left.read_exact(&mut left_bytes[..length])?;
        right.read_exact(&mut right_bytes[..length])?;
        if left_bytes[..length] != right_bytes[..length] {
            return Ok(false);
        }
        remaining -= length as u64;
    }
    Ok(true)
}

fn replace_link(path: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(path.parent().context("link requires a parent directory")?)?;
    run(
        "ln",
        &[OsStr::new("-sfnT"), target.as_os_str(), path.as_os_str()],
    )
}

#[derive(Clone, Copy)]
struct Unit {
    active: bool,
    enabled: Option<&'static str>,
}

impl Unit {
    fn query(name: &str) -> Result<Self> {
        let output = Command::new("systemctl")
            .args(["show", "--property=ActiveState,UnitFileState", name])
            .output()
            .with_context(|| format!("query {name}"))?;
        if !output.status.success() {
            bail!("systemctl show {name} failed with {}", output.status);
        }
        let properties = std::str::from_utf8(&output.stdout)?;
        let state = properties
            .lines()
            .find_map(|line| line.strip_prefix("ActiveState="))
            .with_context(|| format!("systemctl did not report the active state of {name}"))?;
        let active = match state {
            "active" | "reloading" => true,
            "inactive" | "failed" => false,
            _ => bail!("wait for {name} to finish {state} before installing"),
        };
        let enabled = properties.lines().find_map(|line| match line {
            "UnitFileState=enabled" => Some("--system"),
            "UnitFileState=enabled-runtime" => Some("--runtime"),
            _ => None,
        });
        Ok(Self { active, enabled })
    }
}

struct InstalledFile<'a> {
    path: &'a Path,
    previous: Option<(FileContents, fs::Metadata)>,
}

enum FileContents {
    Link(PathBuf),
    Regular(Vec<u8>),
}

impl<'a> InstalledFile<'a> {
    fn capture(path: &'a Path) -> Result<Self> {
        let previous = match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_symlink() => {
                Some((FileContents::Link(fs::read_link(path)?), metadata))
            }
            Ok(metadata) if metadata.is_file() => {
                if matches!(path.to_str(), Some(CLI | SYSTEM_DAEMON_EXECUTABLE)) {
                    bail!("{} is managed outside the bundle installer", path.display());
                }
                Some((FileContents::Regular(fs::read(path)?), metadata))
            }
            Ok(_) => bail!("{} is neither a file nor a symbolic link", path.display()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error).with_context(|| format!("inspect {}", path.display())),
        };
        Ok(Self { path, previous })
    }

    fn restore(&self) -> Result<()> {
        match &self.previous {
            Some((FileContents::Link(target), metadata)) => {
                replace_link(self.path, target)?;
                lchown(self.path, Some(metadata.uid()), Some(metadata.gid()))?;
                Ok(())
            }
            Some((FileContents::Regular(contents), metadata)) => {
                let mut file = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
                file.write_all(contents)?;
                chown(file.path(), Some(metadata.uid()), Some(metadata.gid()))?;
                file.as_file().set_permissions(metadata.permissions())?;
                file.persist(self.path)?;
                Ok(())
            }
            None => match fs::remove_file(self.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.into()),
            },
        }
    }
}
