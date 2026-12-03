mod commands;
use crate::log_buffer::LogBuffer;
use crate::{DaemonRuntime, DaemonServices};
use iota_ipc::{
    CommunitySummary, ComponentStatusResponse, ConfigResponse, ExitIntent, InvitationAuthority,
    InvitationCreated, InvitationState, InvitationSummary, IpcErrorCode, LocalRequest,
    LogEntriesResponse, LogEntry, OmikronStatusResponse, ReconcileAction, ResponseEnvelope,
    ResponsePayload, ResponseResult, StatusResponse, TaskSummary, UpdateStatusResponse,
    UserDetailResponse, UserDiagnostics, UserOperationKind, UserOperationSummary,
    UserReconcileResult, UserSummary,
};
use iota_logger::{LogLevel, PrintType, log, log_command, log_event};
use iota_storage::users::pending_operations::{self, PendingUserOperationKind};
use iota_storage::users::user_manager;
use iota_storage::util::config_util::{self};
use iota_util::mtp_compat::OptionalDataValueExt;
use mtp::codec::{CommunicationType, CommunicationValue, DataType, DataValue};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::accounts::{AccountError, CreateUserRequest};
use crate::daemon_state::{ShutdownReason, StartupPhase};
use iota_identity::LocalUserId;

pub use iota_ipc::IpcRole;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerContext {
    pub pid: i32,
    pub uid: u32,
    pub role: IpcRole,
}

#[derive(Debug, serde::Serialize)]
pub struct UserAssignment {
    pub local_state: iota_ipc::LocalUserState,
    pub state: AssignmentState,
    pub iota_id: Option<String>,
    pub checked_at_ms: Option<i64>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssignmentState {
    ThisIota,
    AnotherIota,
    Unassigned,
    Unavailable,
}

const MAX_LOG_ENTRIES_PER_RESPONSE: usize = 512;
const MAX_LOG_RESPONSE_BYTES: usize = 1024 * 1024;

fn ipc_local_user_state(state: user_manager::LocalUserState) -> iota_ipc::LocalUserState {
    match state {
        user_manager::LocalUserState::Managed => iota_ipc::LocalUserState::Managed,
        user_manager::LocalUserState::Released => iota_ipc::LocalUserState::Released,
    }
}

fn credential_status(
    residency: &user_manager::UserResidency,
    profile: Option<&iota_storage::users::user_profile::UserProfile>,
) -> iota_ipc::CredentialStatus {
    match (residency.state, residency.credential_origin) {
        (user_manager::LocalUserState::Released, _) => iota_ipc::CredentialStatus::None,
        (_, user_manager::CredentialOrigin::External) => iota_ipc::CredentialStatus::External,
        (_, user_manager::CredentialOrigin::Local)
            if profile.is_some_and(|profile| {
                iota_util::file_util::read_user_credential_with_legacy(
                    residency.user_id,
                    &profile.username,
                )
                .ok()
                .flatten()
                .is_some()
            }) =>
        {
            iota_ipc::CredentialStatus::LocalPresent
        }
        _ => iota_ipc::CredentialStatus::Missing,
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn invitation_created_after_mirror(
    request_id: u64,
    authority: InvitationAuthority,
    invitation_id: i64,
    raw_token: String,
    expires_at: i64,
    short_url: Option<String>,
    mirror_result: Result<(), iota_storage::storage_error::StorageError>,
) -> InvitationCreated {
    let mirror_synced = match mirror_result {
        Ok(()) => true,
        Err(error) => {
            log_event!(
                PrintType::Command,
                LogLevel::Error,
                "invitation.mirror_store_failed",
                "request_id={} invitation_id={} error={}",
                request_id,
                invitation_id,
                error
            );
            false
        }
    };
    InvitationCreated {
        authority,
        invitation_id,
        raw_token: iota_ipc::SecretString(raw_token),
        expires_at,
        short_url,
        mirror_synced,
    }
}

fn bounded_log_entries(mut entries: Vec<LogEntry>) -> Vec<LogEntry> {
    entries.truncate(MAX_LOG_ENTRIES_PER_RESPONSE);
    let mut response = LogEntriesResponse { entries };
    while !response.entries.is_empty() {
        let fits = serde_json::to_vec(&response)
            .map(|encoded| encoded.len() <= MAX_LOG_RESPONSE_BYTES)
            .unwrap_or(false);
        if fits {
            break;
        }
        response.entries.remove(0);
    }
    response.entries
}

#[derive(Clone)]
pub struct CommandRouter {
    runtime: Arc<DaemonRuntime>,
    services: Arc<DaemonServices>,
    log_buffer: Arc<Mutex<LogBuffer>>,
}

impl CommandRouter {
    pub fn new(
        runtime: Arc<DaemonRuntime>,
        services: Arc<DaemonServices>,
        log_buffer: Arc<Mutex<LogBuffer>>,
    ) -> Self {
        Self {
            runtime,
            services,
            log_buffer,
        }
    }

    pub async fn route(
        &self,
        peer: &PeerContext,
        request_id: u64,
        request: LocalRequest,
    ) -> ResponseEnvelope {
        if !peer.role.allows(request.required_role()) {
            log_event!(
                PrintType::Command,
                LogLevel::Warn,
                "ipc.authorization_denied",
                "request_id={} pid={} uid={} role={:?} request={}",
                request_id,
                peer.pid,
                peer.uid,
                peer.role,
                request.log_name()
            );
            return ResponseEnvelope {
                request_id,
                result: ResponseResult::Error(IpcErrorCode::Unauthorized),
            };
        }

        log_command!(
            "request_id={} pid={} uid={} role={:?} request={}",
            request_id,
            peer.pid,
            peer.uid,
            peer.role,
            request.log_name()
        );
        let result = self.execute(request_id, request).await;
        ResponseEnvelope { request_id, result }
    }

    pub fn has_omega_accounts(&self) -> bool {
        self.services.centralized.is_some()
    }

    pub async fn user_assignment(&self, user_id: i64) -> Result<UserAssignment, IpcErrorCode> {
        if !self.services.active {
            return Err(IpcErrorCode::NotReady);
        }
        let residency = user_manager::get_residency_by_id(user_id)
            .map_err(|_| IpcErrorCode::StorageFailure)?
            .ok_or(IpcErrorCode::NotFound)?;
        let unavailable = UserAssignment {
            local_state: ipc_local_user_state(residency.state),
            state: AssignmentState::Unavailable,
            iota_id: None,
            checked_at_ms: None,
        };
        let Some(centralized) = &self.services.centralized else {
            return Ok(unavailable);
        };
        let Ok(assignment) = omikron_connector::user_ops::get_verified_remote_user_assignment(
            centralized.omikron.as_ref(),
            user_id,
        )
        .await
        else {
            return Ok(unavailable);
        };

        let state = match assignment {
            Some(remote) => {
                let Some(local) = config_util::CONFIG
                    .load()
                    .iota_id
                    .and_then(|id| i64::try_from(id).ok())
                    .filter(|id| *id > 0)
                else {
                    return Ok(unavailable);
                };
                if remote == local {
                    AssignmentState::ThisIota
                } else {
                    AssignmentState::AnotherIota
                }
            }
            None => AssignmentState::Unassigned,
        };
        Ok(UserAssignment {
            state,
            iota_id: assignment.map(|id| id.to_string()),
            checked_at_ms: Some(now_millis()),
            ..unavailable
        })
    }

    pub async fn route_web(&self, request_id: u64, request: LocalRequest) -> ResponseResult {
        if request.required_role() != IpcRole::Read {
            log_command!(
                "request_id={} source=web_admin request={}",
                request_id,
                request.log_name()
            );
        }
        self.execute(request_id, request).await
    }
}

#[cfg(test)]
mod tests;
