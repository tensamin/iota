use crate::{Admin, require_session};
use actix_web::{Handler, HttpRequest, HttpResponse, http::StatusCode, middleware::from_fn, web};
use hmac::{Hmac, Mac};
use iota_daemon_lib::{CommandRouter, StartupPhase};
use iota_ipc::{
    HealthStatus, InvitationAuthority, IpcErrorCode, LocalRequest, ResponsePayload, ResponseResult,
    SecretString, readiness,
};
use iota_terms::{LegalDocument, consent};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;
use std::{sync::atomic::Ordering, time::Duration};

type ApiResponse = Result<HttpResponse, ApiError>;

pub fn configure(config: &mut web::ServiceConfig) {
    config
        .route(readiness::PATH, web::get().to(health))
        .service(
            web::scope("/api")
                .wrap(from_fn(require_session))
                .app_data(json_config())
                .app_data(web::PathConfig::default().error_handler(|_, _| {
                    ApiError(StatusCode::BAD_REQUEST, "Invalid resource ID.".into()).into()
                }))
                .route("/status", web::get().to(status))
                .route("/terms", web::get().to(terms))
                .route("/terms", web::post().to(accept_terms))
                .route("/logs", web::get().to(logs))
                .route("/users", web::get().to(users))
                .route("/users", web::post().to(create_user))
                .route("/users/inspect", web::post().to(inspect_credential))
                .route("/users/attach", web::post().to(attach_user))
                .service(
                    web::scope("/users/{user_id}")
                        .route(
                            "/credential",
                            web::get().to(user_command(|user_id| {
                                LocalRequest::ExportUserCredential { user_id }
                            })),
                        )
                        .route(
                            "/diagnostics",
                            web::get().to(user_command(|user_id| {
                                LocalRequest::GetUserDiagnostics { user_id }
                            })),
                        )
                        .route(
                            "/release",
                            web::post().to(user_command(|user_id| LocalRequest::ReleaseUser {
                                user_id,
                            })),
                        )
                        .route(
                            "/reconcile",
                            web::post().to(user_command(|user_id| LocalRequest::ReconcileUser {
                                user_id,
                            })),
                        )
                        .route(
                            "/force-detach",
                            web::post().to(user_command(|user_id| LocalRequest::ForceDetachUser {
                                user_id,
                            })),
                        )
                        .route(
                            "/forget",
                            web::post().to(user_command(|user_id| {
                                LocalRequest::ForgetReleasedUser { user_id }
                            })),
                        )
                        .route(
                            "/purge",
                            web::post().to(user_command(|user_id| LocalRequest::PurgeUserData {
                                user_id,
                            })),
                        )
                        .route(
                            "/delete",
                            web::post().to(user_command(|user_id| {
                                LocalRequest::CompleteDeleteUser {
                                    user_id,
                                    credential: None,
                                }
                            })),
                        ),
                )
                .route("/invitations", web::get().to(invitations))
                .route("/invitations", web::post().to(create_invitation))
                .route(
                    "/invitations/{authority}/{id}",
                    web::delete().to(revoke_invitation),
                )
                .route("/settings", web::get().to(settings)),
        );
}

pub fn error(status: StatusCode, message: &str) -> HttpResponse {
    HttpResponse::build(status).json(json!({ "error": message }))
}

pub(crate) fn json_config() -> web::JsonConfig {
    web::JsonConfig::default()
        .limit(16 * 1024)
        .error_handler(|_, _| ApiError(StatusCode::BAD_REQUEST, "Invalid JSON body.".into()).into())
}

#[derive(Debug)]
pub(crate) struct ApiError(pub StatusCode, pub String);

impl actix_web::ResponseError for ApiError {
    fn error_response(&self) -> HttpResponse {
        error(self.0, &self.1)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.1)
    }
}

impl From<IpcErrorCode> for ApiError {
    fn from(code: IpcErrorCode) -> Self {
        let status = match code {
            IpcErrorCode::InvalidRequest => StatusCode::BAD_REQUEST,
            IpcErrorCode::NotFound => StatusCode::NOT_FOUND,
            IpcErrorCode::Conflict => StatusCode::CONFLICT,
            IpcErrorCode::Unauthorized => StatusCode::FORBIDDEN,
            IpcErrorCode::OmikronUnavailable
            | IpcErrorCode::NotReady
            | IpcErrorCode::Disconnected => StatusCode::SERVICE_UNAVAILABLE,
            IpcErrorCode::Timeout => StatusCode::GATEWAY_TIMEOUT,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let message = match code {
            IpcErrorCode::Unauthorized => "The daemon denied this operation.".into(),
            _ => code.to_string(),
        };
        Self(status, message)
    }
}

async fn health(admin: web::Data<Admin>, request: HttpRequest) -> HttpResponse {
    let usable = *admin.consent_required.borrow()
        || admin.runtime.current_startup_phase() == StartupPhase::Ready;
    if !usable
        || admin.runtime.is_shutting_down()
        || admin.runtime.overall_health() == HealthStatus::Failed
    {
        return HttpResponse::ServiceUnavailable().finish();
    }
    let Some(challenge) = request.headers().get(readiness::CHALLENGE_HEADER) else {
        return HttpResponse::BadRequest().finish();
    };
    let challenge = challenge.as_bytes();
    if challenge.len() != 32
        || !challenge
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return HttpResponse::BadRequest().finish();
    }

    let mut proof =
        Hmac::<Sha256>::new_from_slice(admin.readiness_key.as_bytes()).expect("valid HMAC key");
    proof.update(challenge);
    HttpResponse::NoContent()
        .insert_header((
            readiness::PROOF_HEADER,
            hex::encode(proof.finalize().into_bytes()),
        ))
        .finish()
}

async fn status(admin: web::Data<Admin>) -> HttpResponse {
    #[derive(serde::Serialize)]
    struct Status {
        consent_required: bool,
        version: &'static str,
        omega_accounts: bool,
        #[serde(flatten)]
        snapshot: iota_ipc::StateSnapshot,
    }

    HttpResponse::Ok().json(Status {
        consent_required: *admin.consent_required.borrow(),
        version: env!("CARGO_PKG_VERSION"),
        omega_accounts: admin
            .router
            .get()
            .is_some_and(CommandRouter::has_omega_accounts),
        snapshot: admin.runtime.snapshot(),
    })
}

async fn documents() -> Result<[LegalDocument; 3], ApiError> {
    tokio::time::timeout(Duration::from_secs(15), iota_terms::get_current_docs())
        .await
        .ok()
        .flatten()
        .map(|(eula, tos, privacy)| [eula, tos, privacy])
        .ok_or_else(|| {
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "Could not load the agreements.".into(),
            )
        })
}

async fn terms(admin: web::Data<Admin>) -> ApiResponse {
    let documents = documents().await?;
    let [eula, tos, privacy] = documents.each_ref().map(LegalDocument::metadata);
    let accepted = consent::load(&admin.state_dir).accepts(&eula, &tos, &privacy);
    let documents = documents.map(|document| {
        let kind = document.kind();
        json!({
            "kind": kind.to_str(),
            "title": kind.to_string(),
            "content": document.content(),
            "hash": document.hash(),
            "url": iota_terms::get_link(kind),
        })
    });
    Ok(HttpResponse::Ok().json(json!({ "documents": documents, "accepted": accepted })))
}

async fn accept_terms(admin: web::Data<Admin>, body: web::Json<AcceptTerms>) -> ApiResponse {
    let _write = admin.consent_write.lock().await;
    let documents = documents().await?;
    if !documents
        .iter()
        .zip(&body.hashes)
        .all(|(document, hash)| document.hash() == hash)
    {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "The agreements changed. Reload them before accepting.".into(),
        ));
    }

    let mut record = consent::ConsentRecord::default();
    for document in &documents {
        record.accept(&document.metadata());
    }
    consent::save(&admin.state_dir, &record).map_err(|error| {
        eprintln!("Cannot save Iota terms acceptance: {error}");
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not save terms acceptance.".into(),
        )
    })?;
    admin.consent_required.send_replace(false);
    Ok(HttpResponse::NoContent().finish())
}

#[derive(Deserialize)]
struct AcceptTerms {
    hashes: [String; 3],
}

async fn logs(admin: web::Data<Admin>) -> ApiResponse {
    dispatch(&admin, LocalRequest::GetLogs { limit: 200 }).await
}

async fn users(admin: web::Data<Admin>) -> ApiResponse {
    dispatch(&admin, LocalRequest::ListUsers).await
}

async fn create_user(admin: web::Data<Admin>, body: web::Json<CreateUser>) -> ApiResponse {
    dispatch(
        &admin,
        LocalRequest::CreateUser {
            username: body.into_inner().username,
        },
    )
    .await
}

#[derive(Deserialize)]
struct CreateUser {
    username: String,
}

#[derive(Deserialize)]
struct CredentialBody {
    credential: SecretString,
}

async fn inspect_credential(
    admin: web::Data<Admin>,
    body: web::Json<CredentialBody>,
) -> ApiResponse {
    dispatch(
        &admin,
        LocalRequest::InspectTuCredential {
            credential: body.into_inner().credential,
        },
    )
    .await
}

async fn attach_user(admin: web::Data<Admin>, body: web::Json<CredentialBody>) -> ApiResponse {
    dispatch(
        &admin,
        LocalRequest::AttachUserFromTu {
            credential: body.into_inner().credential,
        },
    )
    .await
}

fn user_command(
    request: impl Fn(i64) -> LocalRequest + Clone + 'static,
) -> impl Handler<(web::Data<Admin>, web::Path<i64>), Output = ApiResponse> {
    move |admin: web::Data<Admin>, path: web::Path<i64>| {
        let request = request(path.into_inner());
        async move { dispatch(&admin, request).await }
    }
}

async fn invitations(admin: web::Data<Admin>) -> ApiResponse {
    dispatch(&admin, LocalRequest::ListInvitations { authority: None }).await
}

async fn create_invitation(
    admin: web::Data<Admin>,
    body: web::Json<CreateInvitation>,
) -> ApiResponse {
    let CreateInvitation {
        authority,
        lifetime_seconds,
        password,
        label,
    } = body.into_inner();
    dispatch(
        &admin,
        LocalRequest::CreateInvitation {
            authority,
            lifetime_seconds,
            password,
            label,
        },
    )
    .await
}

#[derive(Deserialize)]
struct CreateInvitation {
    authority: InvitationAuthority,
    lifetime_seconds: u64,
    password: Option<SecretString>,
    label: Option<String>,
}

async fn revoke_invitation(
    admin: web::Data<Admin>,
    path: web::Path<(InvitationAuthority, i64)>,
) -> ApiResponse {
    let (authority, invitation_id) = path.into_inner();
    dispatch(
        &admin,
        LocalRequest::RevokeInvitation {
            authority,
            invitation_id,
        },
    )
    .await
}

async fn settings(admin: web::Data<Admin>) -> ApiResponse {
    if admin.router.get().is_none() {
        return Err(IpcErrorCode::NotReady.into());
    }
    let config = iota_storage::util::config_util::CONFIG.load();
    let yaml = serde_yaml::to_string(&json!({
        "read_receipts_enabled": config.read_receipts_enabled,
        "omikron_host": config.omikron_host,
        "omikron_port": config.omikron_port,
        "web": {
            "mode": config.web.mode,
            "federation_mode": config.web.federation_mode,
            "bind": config.web.bind,
            "port": config.web.port,
            "required": config.web.required
        },
        "storage_limits": config.storage_limits
    }))
    .map_err(|_| IpcErrorCode::InternalFailure)?;

    Ok(HttpResponse::Ok().json(json!({ "yaml": yaml })))
}

async fn dispatch(admin: &Admin, request: LocalRequest) -> ApiResponse {
    let router = admin.router.get().ok_or(IpcErrorCode::NotReady)?;
    let request_id = admin.request_ids.fetch_add(1, Ordering::Relaxed);
    let payload = match router.route_web(request_id, request).await {
        ResponseResult::Ok(payload) => payload,
        ResponseResult::Error(error) => return Err(error.into()),
    };
    let response = match payload {
        ResponsePayload::LogEntries(logs) => HttpResponse::Ok().json(logs),
        ResponsePayload::Users(users) => HttpResponse::Ok().json(json!({
            "users": users.into_iter().map(|user| string_ids(json!(user), &["user_id"])).collect::<Vec<_>>(),
        })),
        ResponsePayload::UserCreated { user_id, username } => {
            HttpResponse::Created().json(json!({ "user_id": user_id.to_string(), "username": username }))
        }
        ResponsePayload::TuCredentialPreview(preview) => {
            HttpResponse::Ok().json(string_ids(json!(preview), &["user_id", "assigned_iota_id"]))
        }
        ResponsePayload::UserCredentialExport { user_id, username, credential } => {
            HttpResponse::Ok().json(json!({
                "user_id": user_id.to_string(),
                "username": username,
                "credential": credential,
            }))
        }
        ResponsePayload::UserReconciled(reconciliation) => {
            HttpResponse::Ok().json(string_ids(json!(reconciliation), &["user_id", "omega_iota_id"]))
        }
        ResponsePayload::UserDiagnostics(diagnostics) => {
            HttpResponse::Ok().json(string_ids(json!(diagnostics), &["user_id"]))
        }
        ResponsePayload::UserDataPurged { user_id } => {
            HttpResponse::Ok().json(json!({ "user_id": user_id.to_string() }))
        }
        ResponsePayload::Acknowledged { message } => HttpResponse::Ok().json(json!({ "message": message })),
        ResponsePayload::Invitations(invitations) => {
            HttpResponse::Ok().json(json!({
                "invitations": invitations.into_iter().map(|invitation| string_ids(json!(invitation), INVITATION_IDS)).collect::<Vec<_>>(),
            }))
        }
        ResponsePayload::InvitationCreated(invitation) => {
            HttpResponse::Created().json(string_ids(json!(invitation), &["invitation_id"]))
        }
        ResponsePayload::InvitationUpdated(invitation) => {
            HttpResponse::Ok().json(string_ids(json!(invitation), INVITATION_IDS))
        }
        _ => return Err(IpcErrorCode::InternalFailure.into()),
    };
    Ok(response)
}

const INVITATION_IDS: &[&str] = &[
    "invitation_id",
    "redeemed_user_id",
    "local_provisioned_user_id",
];

fn string_ids(mut value: Value, keys: &[&str]) -> Value {
    for key in keys {
        if let Some(id) = value[*key].as_i64() {
            value[*key] = Value::String(id.to_string());
        }
    }
    value
}
