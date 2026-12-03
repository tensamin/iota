use async_trait::async_trait;
use iota_connection::connection_handler::{PeerRouter, RouteDestination, RouteError, RouteOutcome};
use iota_identity::{IdentityError, NodeIdentityResolver};
use iota_storage::node_directory::SqliteNodeDirectory;
use mtp::codec::{CommunicationType, CommunicationValue};
use std::sync::Arc;
use std::time::Duration;

use crate::{OmikronClient, OmikronError, sealed_relay};

pub struct OmikronPeerRouter {
    client: Arc<dyn OmikronClient>,
    nodes: Arc<dyn NodeIdentityResolver>,
}

impl OmikronPeerRouter {
    pub fn new(client: Arc<dyn OmikronClient>) -> Self {
        Self {
            client,
            nodes: Arc::new(SqliteNodeDirectory),
        }
    }
}

#[async_trait]
impl PeerRouter for OmikronPeerRouter {
    async fn route(
        &self,
        destination: &RouteDestination,
        frame: CommunicationValue,
    ) -> Result<RouteOutcome, RouteError> {
        let RouteDestination::Iota(node) = destination else {
            return Err(RouteError::Delivery(
                "legacy numeric relay routing is unsupported".into(),
            ));
        };
        if frame.payload().as_encrypted().is_none() {
            let declared =
                iota_connection::federated_relay::parse_wire(&frame).map_err(|error| {
                    RouteError::Delivery(format!("invalid relay envelope: {error}"))
                })?;
            if declared.destination != node.as_str() {
                return Err(RouteError::Delivery(
                    "signed relay destination does not match its route target".into(),
                ));
            }
        }
        let keys = match self.nodes.resolve_node(node).await {
            Ok(resolved) => resolved
                .public_keys
                .into_iter()
                .next()
                .ok_or(IdentityError::NotFound),
            Err(IdentityError::Unavailable(_)) => {
                SqliteNodeDirectory.relay_destination_key(node).await
            }
            Err(error) => Err(error),
        }
        .map_err(|error| {
            RouteError::Delivery(format!("destination Iota key is unavailable: {error}"))
        })?;
        let (sealed, reply) = sealed_relay::seal(&frame, node, &keys)?;

        let response = match self
            .client
            .await_response(&sealed, Duration::from_secs(20))
            .await
        {
            Ok(response) => response,
            Err(OmikronError::Rejected(CommunicationType::ErrorInternal, _)) => {
                return Ok(RouteOutcome::Retryable {
                    reason: "destination reported a temporary relay failure".into(),
                });
            }
            Err(OmikronError::Rejected(_, _)) => {
                return Ok(RouteOutcome::Retryable {
                    reason: "relay rejection omitted its immutable acknowledgement fields".into(),
                });
            }
            Err(error) => return Err(RouteError::Delivery(error.to_string())),
        };
        if !response.is_type(CommunicationType::Success) {
            return Ok(RouteOutcome::Retryable {
                reason: format!("relay hop returned {}", response.get_type()),
            });
        }
        let response = reply.open(&frame, &response)?;
        RouteOutcome::from_relay_response(&frame, response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OmikronError;
    use iota_connection::{
        connection_handler::bind_relay_response_identity, federated_relay::FederatedRelay,
    };
    use iota_identity::IotaNodeId;
    use iota_identity::{AuthorityId, IdentityError, PrincipalId, ResolvedNodeIdentity};
    use mtp::codec::{DataType, DataValue};
    use mtp::crypto::Keyring;
    use std::sync::{Mutex, OnceLock};

    struct MockClient {
        response: CommunicationValue,
        frames: Mutex<Vec<Vec<u8>>>,
        node: Arc<Keyring>,
    }

    #[async_trait]
    impl OmikronClient for MockClient {
        async fn send_message(&self, _: &CommunicationValue) -> Result<(), OmikronError> {
            unreachable!()
        }

        async fn await_response(
            &self,
            frame: &CommunicationValue,
            timeout: Duration,
        ) -> Result<CommunicationValue, OmikronError> {
            assert_eq!(timeout, Duration::from_secs(20));
            self.frames.lock().unwrap().push(frame.to_bytes().unwrap());
            let (request, cipher) = sealed_relay::open(frame, &self.node).unwrap();
            let response = if self.response.is_type(CommunicationType::Success) {
                bind_relay_response_identity(&request, self.response.clone()).unwrap()
            } else {
                self.response.clone()
            };
            Ok(cipher.seal(frame, response).unwrap())
        }

        async fn reconnect(&self) -> Result<(), OmikronError> {
            unreachable!()
        }

        async fn rotate_identity(&self) -> Result<(), OmikronError> {
            unreachable!()
        }

        async fn is_connected(&self) -> bool {
            unreachable!()
        }
    }

    #[async_trait]
    impl NodeIdentityResolver for MockClient {
        async fn resolve_node(
            &self,
            node: &IotaNodeId,
        ) -> Result<ResolvedNodeIdentity, IdentityError> {
            let keys = self.node.public_key_bundle();
            assert_eq!(IotaNodeId::from_public_keys(&keys).unwrap(), *node);
            Ok(ResolvedNodeIdentity {
                node: node.clone(),
                public_keys: vec![keys],
                descriptor_revision: 1,
                valid_until: None,
                direct_endpoints: vec![],
                relay_hints: vec![],
                last_successful_endpoint: None,
                resolved_at: 1,
            })
        }
    }

    fn destination_key() -> &'static Arc<Keyring> {
        static KEY: OnceLock<Arc<Keyring>> = OnceLock::new();
        KEY.get_or_init(|| Arc::new(Keyring::generate()))
    }

    fn destination_node() -> IotaNodeId {
        IotaNodeId::from_public_keys(&destination_key().public_key_bundle()).unwrap()
    }

    fn router(response: CommunicationValue) -> (OmikronPeerRouter, Arc<MockClient>) {
        let client = Arc::new(MockClient {
            response,
            frames: Mutex::new(Vec::new()),
            node: destination_key().clone(),
        });
        let router = OmikronPeerRouter {
            nodes: client.clone(),
            client: client.clone(),
        };
        (router, client)
    }

    fn relay_frame(destination: &IotaNodeId) -> CommunicationValue {
        static KEYS: OnceLock<[Keyring; 2]> = OnceLock::new();
        let keys = KEYS.get_or_init(|| [Keyring::generate(), Keyring::generate()]);
        let frame = FederatedRelay::sign(
            PrincipalId {
                authority: AuthorityId::for_omega(&keys[0].public_key_bundle()).unwrap(),
                user_id: 1,
            },
            PrincipalId {
                authority: AuthorityId::for_omega(&keys[1].public_key_bundle()).unwrap(),
                user_id: 2,
            },
            destination.clone(),
            "original-message".into(),
            1,
            CommunicationValue::new(CommunicationType::Success),
            &keys[0],
            vec![keys[1].public_key_bundle()],
        )
        .unwrap()
        .into_frame(73)
        .unwrap();
        let Some(DataValue::Bytes(payload)) = frame.get_data(DataType::SecurePayload) else {
            panic!("signed relay payload is missing")
        };
        // Preserve noncanonical whitespace while retaining the authentic signed envelope.
        let wire: serde_json::Value = serde_json::from_slice(payload).unwrap();
        frame.add_typed_default(
            DataType::SecurePayload,
            DataValue::Bytes(serde_json::to_vec_pretty(&wire).unwrap()),
        )
    }

    #[tokio::test]
    async fn matching_canonical_destination_seals_original_frame() {
        let node = destination_node();
        let frame = relay_frame(&node);
        let original = frame.to_bytes().unwrap();
        let (router, client) = router(CommunicationValue::new(CommunicationType::ErrorNotFound));

        assert!(matches!(
            router
                .route(&RouteDestination::Iota(node), frame)
                .await
                .unwrap(),
            RouteOutcome::Retryable { .. }
        ));
        let frames = client.frames.lock().unwrap();
        let sealed =
            CommunicationValue::try_from_bytes_with(&frames[0], &mtp::codec::TypeMap::latest())
                .unwrap();
        assert_eq!(sealed.data_len(), 2);
        assert!(
            sealed
                .get_data(DataType::SecurePayload)
                .unwrap()
                .as_encrypted()
                .is_some()
        );
        assert!(
            !frames[0]
                .windows(b"original-message".len())
                .any(|window| window == b"original-message")
        );
        let (opened, _) = sealed_relay::open(&sealed, &client.node).unwrap();
        assert_eq!(opened.to_bytes().unwrap(), original);
    }

    #[tokio::test]
    async fn mismatching_canonical_destination_is_rejected_before_forwarding() {
        let declared = IotaNodeId::new(format!("iota:v1:{}", "01".repeat(32))).unwrap();
        let target = IotaNodeId::new(format!("iota:v1:{}", "02".repeat(32))).unwrap();
        let (router, client) = router(CommunicationValue::new(CommunicationType::ErrorInternal));

        assert_eq!(
            router
                .route(&RouteDestination::Iota(target), relay_frame(&declared))
                .await,
            Err(RouteError::Delivery(
                "signed relay destination does not match its route target".into(),
            )),
        );
        assert!(client.frames.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn legacy_omega_iota_is_rejected_before_forwarding() {
        let node = destination_node();
        let (router, client) = router(CommunicationValue::new(CommunicationType::ErrorInternal));
        let destination = RouteDestination::LegacyOmegaIota {
            omega: AuthorityId::new("omega:router.example").unwrap(),
            iota_id: 7,
        };

        assert_eq!(
            router.route(&destination, relay_frame(&node)).await,
            Err(RouteError::Delivery(
                "legacy numeric relay routing is unsupported".into()
            )),
        );
        assert!(client.frames.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn error_internal_is_retryable() {
        let node = destination_node();
        let (router, client) = router(CommunicationValue::new(CommunicationType::ErrorInternal));

        assert!(matches!(
            router
                .route(&RouteDestination::Iota(node.clone()), relay_frame(&node))
                .await
                .unwrap(),
            RouteOutcome::Retryable { .. }
        ));
        assert_eq!(client.frames.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn success_extracts_ack_identity() {
        let node = destination_node();
        let request = relay_frame(&node);
        let response = CommunicationValue::new(CommunicationType::Success)
            .add_typed_default(
                DataType::RelayMessageId,
                DataValue::Str("original-message".into()),
            )
            .add_typed_default(
                DataType::RelayAcceptedAt,
                DataValue::SignedNumber(1_700_000_123),
            )
            .add_typed_default(DataType::Status, DataValue::Str("accepted".into()));
        let (router, client) = router(response);

        assert_eq!(
            router
                .route(&RouteDestination::Iota(node), request)
                .await
                .unwrap(),
            RouteOutcome::Accepted {
                relay_message_id: "original-message".into(),
                destination_accepted_at: 1_700_000_123,
            },
        );
        assert_eq!(client.frames.lock().unwrap().len(), 1);
    }
}
