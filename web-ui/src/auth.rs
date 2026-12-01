use crate::{Admin, api::ApiError};
use actix_web::{
    HttpRequest, HttpResponse,
    http::{StatusCode, header},
    web,
};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use ipnet::IpNet;
use rand::{RngCore, rngs::OsRng, seq::SliceRandom};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs, io,
    net::IpAddr,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;

const TOKEN_ALPHABET: &[u8] = b"0123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const TOKEN_LENGTH: usize = 8;
const SESSION_COOKIE: &str = "iota-admin-session";
const DAY: u64 = 86_400;
const DEFAULT_REMEMBER_DAYS: u16 = 30;
const MAX_REMEMBER_DAYS: u16 = 365;
const ATTEMPT_WINDOW: Duration = Duration::from_secs(60);
const MAX_ATTEMPTS: usize = 12;
const MAX_REMOTE_ATTEMPTS: usize = 60;

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Method {
    Password,
    PasswordTotp,
    ServerToken,
    None,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "method", rename_all = "snake_case")]
enum Credentials {
    Password {
        hash: String,
    },
    PasswordTotp {
        hash: String,
        secret: String,
        last_step: u64,
    },
    ServerToken {
        remember_days: u16,
    },
    None,
}

impl Credentials {
    fn method(&self) -> Method {
        match self {
            Self::Password { .. } => Method::Password,
            Self::PasswordTotp { .. } => Method::PasswordTotp,
            Self::ServerToken { .. } => Method::ServerToken,
            Self::None => Method::None,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Stored {
    credentials: Credentials,
    allowed_ips: Vec<IpNet>,
    sessions: HashMap<String, u64>,
}

pub(crate) struct Auth {
    path: PathBuf,
    boot_token: String,
    stored: Option<Stored>,
    current_sessions: HashSet<String>,
    attempts: VecDeque<(Instant, IpAddr)>,
}

impl Auth {
    pub(crate) fn load(state_dir: &Path) -> io::Result<Self> {
        let path = state_dir.join("web-admin-auth.json");
        let stored = match fs::read(&path) {
            Ok(bytes) => {
                let mut stored: Stored = serde_json::from_slice(&bytes)?;
                stored.sessions.retain(|_, expiry| *expiry > now());
                Some(stored)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(Self {
            path,
            boot_token: short_token(),
            stored,
            current_sessions: HashSet::new(),
            attempts: VecDeque::new(),
        })
    }

    pub(crate) fn log_boot_token(&self) {
        if self
            .stored
            .as_ref()
            .is_some_and(|stored| matches!(stored.credentials, Credentials::ServerToken { .. }))
        {
            eprintln!("Iota web UI server token: {}", self.boot_token);
        }
    }

    pub(crate) fn allows_peer(&self, ip: IpAddr) -> bool {
        match &self.stored {
            Some(stored) if !stored.allowed_ips.is_empty() => stored
                .allowed_ips
                .iter()
                .any(|network| network.contains(&ip)),
            _ => ip.is_loopback(),
        }
    }

    pub(crate) fn authorized(&self, request: &HttpRequest) -> bool {
        if self
            .stored
            .as_ref()
            .is_some_and(|stored| matches!(stored.credentials, Credentials::None))
        {
            return request
                .peer_addr()
                .is_some_and(|peer| self.allows_peer(peer.ip().to_canonical()));
        }
        let Some(key) = session_key(request) else {
            return false;
        };

        self.current_sessions.contains(&key)
            || self.stored.as_ref().is_some_and(|stored| {
                stored
                    .sessions
                    .get(&key)
                    .is_some_and(|expiry| *expiry > now())
            })
    }

    fn authenticate_token(&self, input: &str) -> bool {
        let input = input.trim().as_bytes();
        if input.len() != TOKEN_LENGTH {
            return false;
        }
        let mut normalized = [0; TOKEN_LENGTH];
        for (byte, output) in input.iter().zip(&mut normalized) {
            *output = match byte {
                b'I' | b'l' => b'1',
                b'O' => b'0',
                byte => *byte,
            };
        }
        bool::from(normalized.ct_eq(self.boot_token.as_bytes()))
    }

    fn check_attempt(&mut self, peer: IpAddr) -> Result<(), ApiError> {
        let now = Instant::now();
        while self
            .attempts
            .front()
            .is_some_and(|(attempt, _)| now.duration_since(*attempt) >= ATTEMPT_WINDOW)
        {
            self.attempts.pop_front();
        }
        let for_peer = self.attempts.iter().filter(|(_, ip)| *ip == peer).count();
        let remote = self
            .attempts
            .iter()
            .filter(|(_, ip)| !ip.is_loopback())
            .count();
        if for_peer >= MAX_ATTEMPTS || (!peer.is_loopback() && remote >= MAX_REMOTE_ATTEMPTS) {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many sign-in attempts. Try again in a minute.".into(),
            ));
        }
        Ok(())
    }

    fn save(&mut self, stored: Stored) -> Result<(), ApiError> {
        let bytes = serde_json::to_vec(&stored).map_err(storage_error)?;
        iota_util::atomic_file::replace_private(&self.path, &bytes, 0).map_err(storage_error)?;
        self.stored = Some(stored);
        Ok(())
    }

    fn session(
        &mut self,
        mut stored: Stored,
        save: bool,
        previous: Option<String>,
    ) -> Result<HttpResponse, ApiError> {
        let token = hex::encode(random_bytes::<32>());
        let key = hash_session(&token);
        let days = match stored.credentials {
            Credentials::ServerToken { remember_days } => remember_days,
            _ => 0,
        };

        let now = now();
        let revoked = previous
            .as_ref()
            .is_some_and(|key| stored.sessions.remove(key).is_some());
        if days > 0 {
            stored.sessions.retain(|_, expiry| *expiry > now);
            stored
                .sessions
                .insert(key.clone(), now + u64::from(days) * DAY);
        }
        if save || revoked || days > 0 {
            self.save(stored)?;
        }
        if let Some(previous) = previous {
            self.current_sessions.remove(&previous);
        }
        if days == 0 {
            self.current_sessions.insert(key);
        }

        Ok(HttpResponse::NoContent()
            .insert_header((
                header::SET_COOKIE,
                session_cookie(&token, (days > 0).then_some(u64::from(days) * DAY)),
            ))
            .finish())
    }
}

#[derive(Deserialize)]
struct Setup {
    method: SetupMethod,
    password: Option<String>,
    password_confirmation: Option<String>,
    allowed_ips: Vec<String>,
    remember_days: Option<u16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SetupMethod {
    Password,
    ServerToken,
    None,
}

#[derive(Deserialize)]
struct Login {
    token: Option<String>,
    password: Option<String>,
    code: Option<String>,
}

pub(crate) fn configure(config: &mut web::ServiceConfig) {
    config.service(
        web::scope("/api/auth")
            .app_data(crate::api::json_config())
            .route("", web::get().to(status))
            .route("/setup", web::post().to(setup))
            .route("/login", web::post().to(login))
            .route("/logout", web::post().to(logout)),
    );
}

async fn status(admin: web::Data<Admin>, request: HttpRequest) -> HttpResponse {
    let auth = admin.auth.lock().await;
    HttpResponse::Ok().json(serde_json::json!({
        "method": auth.stored.as_ref().map(|stored| stored.credentials.method()),
        "authenticated": auth.authorized(&request),
    }))
}

async fn setup(
    admin: web::Data<Admin>,
    request: HttpRequest,
    body: web::Json<Setup>,
) -> Result<HttpResponse, ApiError> {
    let mut auth = admin.auth.lock().await;
    if auth.stored.is_some() {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Iota web access is already configured.".into(),
        ));
    }
    let Setup {
        method,
        password,
        password_confirmation,
        allowed_ips,
        remember_days,
    } = body.into_inner();
    let allowed_ips = parse_allowed_ips(allowed_ips, admin.remote_bound)?;
    let credentials = match method {
        SetupMethod::ServerToken => {
            let remember_days = remember_days.unwrap_or(DEFAULT_REMEMBER_DAYS);
            if remember_days > MAX_REMEMBER_DAYS {
                return Err(invalid("Choose between 0 and 365 days."));
            }
            Credentials::ServerToken { remember_days }
        }
        SetupMethod::Password => {
            if password != password_confirmation {
                return Err(invalid("Passwords do not match."));
            }
            Credentials::Password {
                hash: hash_password(password).await?,
            }
        }
        SetupMethod::None => Credentials::None,
    };

    let stored = Stored {
        credentials,
        allowed_ips,
        sessions: HashMap::new(),
    };
    if matches!(method, SetupMethod::None) {
        auth.save(stored)?;
        return Ok(HttpResponse::NoContent().finish());
    }
    let response = auth.session(stored, true, session_key(&request))?;
    auth.log_boot_token();
    Ok(response)
}

async fn login(
    admin: web::Data<Admin>,
    request: HttpRequest,
    body: web::Json<Login>,
) -> Result<HttpResponse, ApiError> {
    let mut auth = admin.auth.lock().await;
    let Some(mut stored) = auth.stored.clone() else {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Set up Iota web access first.".into(),
        ));
    };
    let peer = peer(&request)?;
    auth.check_attempt(peer)?;
    let Login {
        token,
        password,
        code,
    } = body.into_inner();
    let verified = match &mut stored.credentials {
        Credentials::ServerToken { .. } => auth
            .authenticate_token(token.as_deref().unwrap_or_default())
            .then_some(())
            .ok_or_else(bad_login),
        Credentials::Password { hash } => verify_password(hash, password).await,
        Credentials::None => {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "This Iota does not require sign-in.".into(),
            ));
        }
        Credentials::PasswordTotp {
            hash,
            secret,
            last_step,
        } => verify_password(hash, password).await.and_then(|()| {
            *last_step = totp_step(secret, code.as_deref().unwrap_or_default(), *last_step)
                .ok_or_else(bad_login)?;
            Ok(())
        }),
    };
    if let Err(error) = verified {
        if error.0 == StatusCode::UNAUTHORIZED {
            auth.attempts.push_back((Instant::now(), peer));
        }
        return Err(error);
    }
    let save = matches!(stored.credentials, Credentials::PasswordTotp { .. });
    auth.session(stored, save, session_key(&request))
}

async fn logout(admin: web::Data<Admin>, request: HttpRequest) -> Result<HttpResponse, ApiError> {
    let mut auth = admin.auth.lock().await;
    if let Some(key) = session_key(&request) {
        if let Some(mut stored) = auth.stored.clone()
            && stored.sessions.remove(&key).is_some()
        {
            auth.save(stored)?;
        }
        auth.current_sessions.remove(&key);
    }

    Ok(HttpResponse::NoContent()
        .insert_header((header::SET_COOKIE, session_cookie("", Some(0))))
        .finish())
}

fn parse_allowed_ips(values: Vec<String>, remote_bound: bool) -> Result<Vec<IpNet>, ApiError> {
    let networks = values
        .into_iter()
        .map(|value| {
            let input = value.trim();
            input
                .parse::<IpNet>()
                .or_else(|_| input.parse::<IpAddr>().map(IpNet::from))
                .map_err(|_| invalid("Enter IP addresses or CIDR ranges, such as 100.64.0.0/24."))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if !remote_bound
        && !networks.is_empty()
        && !networks
            .iter()
            .any(|network| network.contains(&IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)))
    {
        return Err(invalid(
            "Include 127.0.0.1 in the allowed IPs or configure IOTA_UI_BIND on the server first.",
        ));
    }
    Ok(networks)
}

async fn hash_password(password: Option<String>) -> Result<String, ApiError> {
    let password = password
        .filter(|password| password.len() <= 1024 && password.chars().count() >= 12)
        .ok_or_else(|| {
            invalid("Use a password of at least 12 characters and at most 1024 bytes.")
        })?;

    web::block(move || {
        let salt = SaltString::encode_b64(&random_bytes::<16>()).expect("valid salt length");
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
    })
    .await
    .map_err(storage_error)?
    .map_err(storage_error)
}

async fn verify_password(hash: &str, password: Option<String>) -> Result<(), ApiError> {
    let password = password
        .filter(|password| !password.is_empty() && password.len() <= 1024)
        .ok_or_else(bad_login)?;
    let hash = hash.to_owned();
    web::block(move || {
        PasswordHash::new(&hash).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
    })
    .await
    .map_err(storage_error)?
    .then_some(())
    .ok_or_else(bad_login)
}

fn totp_step(secret: &str, code: &str, previous: u64) -> Option<u64> {
    let code = code.trim().as_bytes();
    if code.len() != 6 || !code.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let secret = BASE32_NOPAD.decode(secret.as_bytes()).ok()?;
    if secret.len() != 20 {
        return None;
    }
    let current = now() / 30;
    (current.saturating_sub(1)..=current + 1)
        .rev()
        .find(|step| {
            if *step <= previous {
                return false;
            }
            let mut mac =
                Hmac::<Sha1>::new_from_slice(&secret).expect("HMAC supports any key length");
            mac.update(&step.to_be_bytes());
            let hash = mac.finalize().into_bytes();
            let offset = usize::from(hash[19] & 15);
            let truncated = u32::from_be_bytes(
                hash[offset..offset + 4]
                    .try_into()
                    .expect("four digest bytes"),
            );
            let expected = format!("{:06}", (truncated & 0x7fff_ffff) % 1_000_000);
            bool::from(code.ct_eq(expected.as_bytes()))
        })
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

fn short_token() -> String {
    let mut rng = OsRng;
    (0..TOKEN_LENGTH)
        .map(|_| {
            char::from(
                *TOKEN_ALPHABET
                    .choose(&mut rng)
                    .expect("nonempty token alphabet"),
            )
        })
        .collect()
}

fn peer(request: &HttpRequest) -> Result<IpAddr, ApiError> {
    let ip = request
        .peer_addr()
        .ok_or_else(|| {
            ApiError(
                StatusCode::FORBIDDEN,
                "Cannot identify the remote address.".into(),
            )
        })?
        .ip()
        .to_canonical();
    Ok(if ip.is_loopback() {
        std::net::Ipv4Addr::LOCALHOST.into()
    } else {
        ip
    })
}

fn session_key(request: &HttpRequest) -> Option<String> {
    request
        .headers()
        .get_all(header::COOKIE)
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find(|(name, _)| *name == SESSION_COOKIE)
        .map(|(_, token)| token)
        .filter(|token| token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(hash_session)
}

fn hash_session(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn session_cookie(token: &str, max_age: Option<u64>) -> String {
    let mut cookie = format!("{SESSION_COOKIE}={token}; Path=/api; HttpOnly; SameSite=Strict");
    if let Some(max_age) = max_age {
        cookie.push_str(&format!("; Max-Age={max_age}"));
    }
    cookie
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn bad_login() -> ApiError {
    ApiError(
        StatusCode::UNAUTHORIZED,
        "The sign-in details are incorrect.".into(),
    )
}

fn invalid(message: &str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message.into())
}

fn storage_error(error: impl std::fmt::Display) -> ApiError {
    eprintln!("Iota web authentication: {error}");
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Iota could not update web access.".into(),
    )
}
