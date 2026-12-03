use crate::{
    CHANNEL_ENV, UpdateState, config, read_installed_manifest, update_state, validate_version,
};
use std::{fs, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InstallationManagement {
    Installer,
    Nix,
    #[default]
    Unknown,
}

#[derive(Default)]
pub struct InstallationStatus {
    pub management: InstallationManagement,
    pub channel: Option<String>,
    pub active_release: Option<String>,
    pub last_failed_activation_sequence: Option<u64>,
    pub pending_version: Option<String>,
    pub activation_history_available: bool,
}

pub fn installation_status(paths: &iota_paths::IotaPaths) -> InstallationStatus {
    let Ok(executable) = std::env::current_exe() else {
        return InstallationStatus::default();
    };
    if executable.starts_with("/nix/store") {
        return InstallationStatus {
            management: InstallationManagement::Nix,
            ..InstallationStatus::default()
        };
    }

    let versions = paths.install_root.join("versions");
    let versions = versions.canonicalize().unwrap_or(versions);
    let Some(release) = executable
        .parent()
        .filter(|bin| bin.file_name().is_some_and(|name| name == "bin"))
        .and_then(Path::parent)
        .filter(|release| release.parent() == Some(versions.as_path()))
    else {
        return InstallationStatus::default();
    };

    let manifest = read_installed_manifest(release).ok();
    let channel = std::env::var(CHANNEL_ENV)
        .ok()
        .or_else(|| config::selected_channel().ok())
        .or_else(|| manifest.as_ref().map(|manifest| manifest.channel.clone()))
        .filter(|channel| matches!(channel.as_str(), "stable" | "canary"));
    let active_release = manifest
        .map(|manifest| manifest.product_version)
        .filter(|version| validate_version(version).is_ok());
    let mut status = InstallationStatus {
        management: InstallationManagement::Installer,
        channel,
        active_release,
        ..InstallationStatus::default()
    };

    if let Some(channel) = status.channel.as_deref()
        && let Some(history) = activation_history(&paths.update_status_file(), channel)
    {
        status.activation_history_available = true;
        status.last_failed_activation_sequence = history.last_failed_sequence;
        status.pending_version = history
            .pending_version
            .filter(|version| validate_version(version).is_ok());
    }

    status
}

#[derive(Default, serde::Deserialize, serde::Serialize)]
struct ActivationHistory {
    last_failed_sequence: Option<u64>,
    pending_version: Option<String>,
}

impl ActivationHistory {
    fn for_channel(state: &UpdateState, channel: &str) -> Self {
        Self {
            last_failed_sequence: state
                .channels
                .get(channel)
                .and_then(|state| state.last_failed_sequence),
            pending_version: state
                .pending_activation
                .as_ref()
                .filter(|pending| pending.channel == channel)
                .map(|pending| &pending.product_version)
                .filter(|version| validate_version(version).is_ok())
                .cloned(),
        }
    }
}

fn activation_history(path: &Path, channel: &str) -> Option<ActivationHistory> {
    match update_state::read_update_state(path) {
        Ok(Some(state)) => Some(ActivationHistory::for_channel(&state, channel)),
        Ok(None) => Some(ActivationHistory::default()),
        Err(_) => {
            #[cfg(unix)]
            {
                let mut projection = history_projection::read(path)?;
                projection.channels.remove(channel)
            }
            #[cfg(not(unix))]
            None
        }
    }
}

pub(super) fn publish_activation_history(path: &Path, state_file: &fs::File, state: &UpdateState) {
    #[cfg(unix)]
    if let Err(error) = history_projection::write(path, state_file, state) {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr().lock(),
            "Iota update diagnostics could not publish activation history: {error}"
        );
    }
    #[cfg(not(unix))]
    let _ = (path, state_file, state);
}

pub(super) fn refresh_activation_history(path: &Path, state: &UpdateState) {
    #[cfg(unix)]
    if history_projection::read(path).is_none()
        && let Ok(state_file) = fs::File::open(path)
    {
        publish_activation_history(path, &state_file, state);
    }
    #[cfg(not(unix))]
    let _ = (path, state);
}

#[cfg(unix)]
mod history_projection {
    use super::*;
    use std::{collections::BTreeMap, os::unix::fs::MetadataExt};

    #[derive(serde::Deserialize, serde::Serialize)]
    pub(super) struct Projection {
        revision: Revision,
        pub channels: BTreeMap<String, ActivationHistory>,
    }

    #[derive(PartialEq, Eq, serde::Deserialize, serde::Serialize)]
    struct Revision {
        device: u64,
        inode: u64,
        modified_at: i64,
        modified_nanos: i64,
    }

    impl From<fs::Metadata> for Revision {
        fn from(metadata: fs::Metadata) -> Self {
            Self {
                device: metadata.dev(),
                inode: metadata.ino(),
                modified_at: metadata.mtime(),
                modified_nanos: metadata.mtime_nsec(),
            }
        }
    }

    fn projection_path(path: &Path) -> std::path::PathBuf {
        path.with_file_name("update-diagnostics.json")
    }

    pub(super) fn write(
        path: &Path,
        state_file: &fs::File,
        state: &UpdateState,
    ) -> anyhow::Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let projection = Projection {
            revision: state_file.metadata()?.into(),
            channels: ["stable", "canary"]
                .into_iter()
                .map(|channel| {
                    (
                        channel.to_owned(),
                        ActivationHistory::for_channel(state, channel),
                    )
                })
                .collect(),
        };
        let path = projection_path(path);
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("update diagnostics path has no parent"))?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(temporary.as_file_mut(), &projection)?;
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o644))?;
        temporary.as_file().sync_all()?;
        temporary.persist(&path)?;
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    }

    pub(super) fn read(path: &Path) -> Option<Projection> {
        let projection: Projection =
            serde_json::from_slice(&fs::read(projection_path(path)).ok()?).ok()?;
        let revision = Revision::from(fs::metadata(path).ok()?);
        (projection.revision == revision).then_some(projection)
    }
}
