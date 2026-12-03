use iota_ipc::{DeploymentMode, SupervisorKind};
pub use iota_updater::{InstallationManagement, InstallationStatus, installation_status};

pub struct DeploymentContext {
    pub mode: DeploymentMode,
    pub supervisor: SupervisorKind,
}

pub fn from_environment() -> DeploymentContext {
    let mode = match std::env::var("IOTA_DEPLOYMENT_MODE").ok().as_deref() {
        Some("system_always_on") => DeploymentMode::SystemAlwaysOn,
        _ => DeploymentMode::External,
    };
    let supervisor = match std::env::var("IOTA_SUPERVISOR").ok().as_deref() {
        Some("systemd") => SupervisorKind::Systemd,
        _ => SupervisorKind::None,
    };
    DeploymentContext { mode, supervisor }
}
