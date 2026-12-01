pub mod protocol;

pub mod readiness {
    pub const PATH: &str = "/healthz";
    pub const CHALLENGE_HEADER: &str = "x-iota-health-challenge";
    pub const PROOF_HEADER: &str = "x-iota-health-proof";
}

pub use protocol::{
    CommunitySummary, ComponentHealth, ComponentId, ComponentStatusResponse, ConfigResponse,
    CredentialStatus, DaemonStatusResponse, DeploymentMode, ExitIntent, HealthStatus,
    InvitationAuthority, InvitationCreated, InvitationState, InvitationSummary, IpcErrorCode,
    IpcRole, LifecyclePhase, LocalRequest, LocalUserState, LogEntriesResponse, LogEntry,
    OmikronStatusResponse, ReconcileAction, ResponseEnvelope, ResponsePayload, ResponseResult,
    SecretString, StartupPhase, StateSnapshot, StatusResponse, SupervisorKind, TaskSummary,
    TuCredentialPreview, UpdateStatusResponse, UserDetailResponse, UserDiagnostics,
    UserOperationKind, UserOperationSummary, UserReconcileResult, UserSummary,
};

/// Release compatibility generation for the embedded web UI and its updater readiness endpoint.
pub const PROTOCOL_VERSION: u16 = 7;
pub const MIN_PROTOCOL_VERSION: u16 = 7;
