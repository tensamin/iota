mod api;
mod auth;

use actix_web::{
    App, HttpResponse, HttpServer,
    body::MessageBody,
    dev::{Server, ServiceRequest, ServiceResponse},
    http::{Method, StatusCode, header},
    middleware::{DefaultHeaders, Next, from_fn},
    web,
};
use std::{
    io::{self, Write},
    net::{IpAddr, SocketAddr, SocketAddrV4, TcpListener},
    path::PathBuf,
    sync::{Arc, OnceLock, atomic::AtomicU64},
};
use tokio::sync::{Mutex, watch};

use iota_daemon_lib::{CommandRouter, DaemonRuntime};
use iota_ipc::readiness;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

pub struct Admin {
    addresses: Vec<(String, String)>,
    remote_bound: bool,
    runtime: Arc<DaemonRuntime>,
    router: OnceLock<CommandRouter>,
    state_dir: PathBuf,
    readiness_key: String,
    auth: Mutex<auth::Auth>,
    consent_required: watch::Sender<bool>,
    consent_write: Mutex<()>,
    request_ids: AtomicU64,
}

impl Admin {
    pub fn bind(
        address: SocketAddrV4,
        paths: &iota_paths::IotaPaths,
        runtime: Arc<DaemonRuntime>,
    ) -> io::Result<(web::Data<Self>, Server)> {
        let listener = TcpListener::bind(address)?;
        let address = listener.local_addr()?;
        let remote_listener = match std::env::var("IOTA_UI_BIND") {
            Ok(value) => {
                let ip = value.parse::<IpAddr>().map_err(io::Error::other)?;
                if ip.is_unspecified() || ip.is_multicast() || ip.is_loopback() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "IOTA_UI_BIND must name a non-loopback interface address",
                    ));
                }
                Some(TcpListener::bind(SocketAddr::new(ip, address.port()))?)
            }
            Err(std::env::VarError::NotPresent) => None,
            Err(error) => return Err(io::Error::other(error)),
        };
        let mut addresses = vec![web_address(address)];
        if let Some(remote) = &remote_listener {
            addresses.push(web_address(remote.local_addr()?));
        }
        let auth = auth::Auth::load(&paths.state_dir)?;
        let admin = web::Data::new(Self {
            addresses,
            remote_bound: remote_listener.is_some(),
            runtime,
            router: OnceLock::new(),
            state_dir: paths.state_dir.clone(),
            readiness_key: uuid::Uuid::new_v4().simple().to_string(),
            auth: Mutex::new(auth),
            consent_required: watch::Sender::new(
                !iota_terms::consent::load(&paths.state_dir).has_all_required(),
            ),
            consent_write: Mutex::new(()),
            request_ids: AtomicU64::new(1),
        });

        let state = admin.clone();
        let server = HttpServer::new(move || {
            App::new()
                .app_data(state.clone())
                .configure(auth::configure)
                .configure(api::configure)
                .default_service(web::get().to(serve_asset))
                .wrap(from_fn(require_admin_origin))
                .wrap(
                    DefaultHeaders::new()
                        .add((header::CACHE_CONTROL, "no-store"))
                        .add((header::REFERRER_POLICY, "no-referrer"))
                        .add((header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
                        .add((
                            header::CONTENT_SECURITY_POLICY,
                            "default-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; img-src 'self' data:",
                        )),
                )
        })
        .workers(2)
        .disable_signals()
        .shutdown_timeout(2)
        .listen(listener)?;
        let server = if let Some(remote) = remote_listener {
            server.listen(remote)?
        } else {
            server
        };

        let token_path = paths.web_token_file();
        let mut token_file = tempfile::NamedTempFile::new_in(&paths.state_dir)?;
        writeln!(token_file, "{}", admin.readiness_key)?;
        token_file.persist(&token_path)?;
        for (_, origin) in &admin.addresses {
            eprintln!("Iota web UI: {origin}");
        }
        admin
            .auth
            .try_lock()
            .expect("server has not been polled")
            .log_boot_token();

        Ok((admin, server.run()))
    }

    pub async fn wait_for_consent(&self) {
        let _ = self
            .consent_required
            .subscribe()
            .wait_for(|required| !required)
            .await;
    }

    pub fn activate(&self, router: CommandRouter) {
        let _ = self.router.set(router);
    }
}

fn web_address(address: SocketAddr) -> (String, String) {
    let host = match (address.ip(), address.port()) {
        (IpAddr::V4(ip), 80) => ip.to_string(),
        (IpAddr::V6(ip), 80) => format!("[{ip}]"),
        _ => address.to_string(),
    };
    let origin = format!("http://{host}");
    (host, origin)
}

async fn require_admin_origin(
    admin: web::Data<Admin>,
    request: ServiceRequest,
    next: Next<impl MessageBody + 'static>,
) -> actix_web::Result<ServiceResponse<impl MessageBody>> {
    let headers = request.headers();
    let read_only = matches!(*request.method(), Method::GET | Method::HEAD);
    let trusted = admin.addresses.iter().any(|(host, origin)| {
        headers
            .get(header::HOST)
            .is_some_and(|value| value == host.as_str())
            && headers
                .get(header::ORIGIN)
                .map_or(read_only, |value| value == origin.as_str())
    });
    let allowed_peer = match request.peer_addr().map(|peer| peer.ip().to_canonical()) {
        Some(ip) if request.path() == readiness::PATH => ip.is_loopback(),
        Some(ip) => admin.auth.lock().await.allows_peer(ip),
        None => false,
    };

    if trusted && allowed_peer {
        Ok(next.call(request).await?.map_into_left_body())
    } else {
        let error = api::error(
            StatusCode::FORBIDDEN,
            "This address is not allowed to access the Iota web UI.",
        );
        Ok(request.into_response(error).map_into_right_body())
    }
}

async fn require_session(
    admin: web::Data<Admin>,
    request: ServiceRequest,
    next: Next<impl MessageBody + 'static>,
) -> actix_web::Result<ServiceResponse<impl MessageBody>> {
    let authorized = admin.auth.lock().await.authorized(request.request());

    if authorized {
        Ok(next.call(request).await?.map_into_left_body())
    } else {
        let error = api::error(StatusCode::UNAUTHORIZED, "Sign in to Iota.");
        Ok(request.into_response(error).map_into_right_body())
    }
}

async fn serve_asset(request: actix_web::HttpRequest) -> HttpResponse {
    let path = match request.path() {
        "/" => "/index.html",
        path => path,
    };
    let Some(data) = asset(path) else {
        return HttpResponse::NotFound().finish();
    };
    let content_type = match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    HttpResponse::Ok().content_type(content_type).body(data)
}
