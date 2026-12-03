pub mod client;
pub mod identity;
pub mod omega_discovery;
pub mod omikron_connection;
mod password;
pub mod router;
mod sealed_relay;
pub mod user_ops;

pub use client::{OmikronClient, OmikronError, OmikronStartupError};
pub use omikron_connection::{OmikronConnection, ShutdownOutcome};
pub use password::{
    PasswordCredentialCounts, PasswordHealth, PasswordReadiness, password_stage_counts,
};
