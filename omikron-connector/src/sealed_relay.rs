use iota_connection::connection_handler::RouteError;
use iota_identity::IotaNodeId;
use mtp::codec::{
    CommunicationType, CommunicationValue, DataType, DataValue, ProtectionPurpose, TypeMap,
};
use mtp::crypto::{AeadDecrypt, AeadEncrypt, Keyring, PublicKeyBundle, XChaCha20Poly1305};
use rand_core::{OsRng, RngCore};

const REQUEST_PURPOSE: ProtectionPurpose = ProtectionPurpose(0x70);
const REPLY_CONTEXT: &[u8] = b"tensamin/omikron-sealed-relay-reply/v1";
const MAX_REPLY_BYTES: usize = 8 * 1024;

pub(crate) struct RelayReply(XChaCha20Poly1305);

fn delivery(error: impl std::fmt::Display) -> RouteError {
    RouteError::Delivery(error.to_string())
}

pub(crate) fn seal(
    frame: &CommunicationValue,
    node: &IotaNodeId,
    keys: &PublicKeyBundle,
) -> Result<(CommunicationValue, RelayReply), RouteError> {
    if IotaNodeId::from_public_keys(keys).map_err(delivery)? != *node {
        return Err(delivery("relay key does not match destination Iota"));
    }
    let id = frame
        .id()
        .ok_or_else(|| delivery("relay has no request ID"))?;
    let map = frame
        .type_map()
        .ok_or_else(|| delivery("relay has no type map"))?;

    let mut reply_key = [0; 32];
    OsRng.try_fill_bytes(&mut reply_key).map_err(delivery)?;
    let ciphertext = DataValue::Array(vec![
        DataValue::Str(map.version.to_string()),
        DataValue::Bytes(frame.clone().without_id().to_bytes().map_err(delivery)?),
        DataValue::Bytes(reply_key.to_vec()),
    ])
    .encrypt_for(std::slice::from_ref(keys), REQUEST_PURPOSE)
    .map_err(delivery)?;

    let request = CommunicationValue::new(CommunicationType::Relay)
        .with_id(id)
        .add_typed_default(DataType::NodeId, DataValue::Str(node.as_str().into()))
        .add_typed_default(DataType::SecurePayload, ciphertext);
    Ok((request, RelayReply(XChaCha20Poly1305::new(reply_key))))
}

pub(crate) fn open(
    request: &CommunicationValue,
    keyring: &Keyring,
) -> Result<(CommunicationValue, RelayReply), RouteError> {
    let invalid = || delivery("invalid sealed relay request");
    let id = request.id().ok_or_else(invalid)?;
    let node = IotaNodeId::from_public_keys(&keyring.public_key_bundle()).map_err(delivery)?;
    if !request.is_type(CommunicationType::Relay)
        || request.sender().is_some()
        || request.receiver().is_some()
        || request.data_len() != 2
        || request.get_str(DataType::NodeId) != Some(node.as_str())
    {
        return Err(invalid());
    }

    let DataValue::Array(fields) = request
        .get_data(DataType::SecurePayload)
        .ok_or_else(invalid)?
        .decrypt(keyring, REQUEST_PURPOSE)
        .map_err(delivery)?
    else {
        return Err(invalid());
    };
    let [
        DataValue::Str(version),
        DataValue::Bytes(bytes),
        DataValue::Bytes(reply_key),
    ] = fields.as_slice()
    else {
        return Err(invalid());
    };
    let version = mtp::type_map::Version::parse(version).ok_or_else(invalid)?;
    let frame =
        CommunicationValue::try_from_bytes_with(bytes, &TypeMap::new(version)).map_err(delivery)?;
    if !frame.is_type(CommunicationType::Relay) || frame.id().is_some() {
        return Err(invalid());
    }

    let reply_key = reply_key.as_slice().try_into().map_err(|_| invalid())?;
    Ok((
        frame.with_id(id),
        RelayReply(XChaCha20Poly1305::new(reply_key)),
    ))
}

impl RelayReply {
    pub(crate) fn seal(
        &self,
        request: &CommunicationValue,
        response: CommunicationValue,
    ) -> Result<CommunicationValue, RouteError> {
        let map = request
            .type_map()
            .ok_or_else(|| delivery("relay has no type map"))?;
        let id = request
            .id()
            .ok_or_else(|| delivery("relay has no request ID"))?;
        let bytes = response.without_id().to_bytes().map_err(delivery)?;
        let ciphertext = self.0.encrypt(&bytes, REPLY_CONTEXT).map_err(delivery)?;
        Ok(
            CommunicationValue::new_with_type_map(CommunicationType::Success, map)
                .with_id(id)
                .with_payload(DataValue::Bytes(ciphertext)),
        )
    }

    pub(crate) fn open(
        &self,
        request: &CommunicationValue,
        response: &CommunicationValue,
    ) -> Result<CommunicationValue, RouteError> {
        let invalid = || delivery("invalid sealed relay reply");
        if !response.is_type(CommunicationType::Success) || response.id() != request.id() {
            return Err(invalid());
        }
        let ciphertext = response
            .payload()
            .as_bytes_slice()
            .filter(|bytes| bytes.len() <= MAX_REPLY_BYTES)
            .ok_or_else(invalid)?;
        let bytes = self
            .0
            .decrypt(ciphertext, REPLY_CONTEXT)
            .map_err(delivery)?;
        let map = request.type_map().ok_or_else(invalid)?;
        let response = CommunicationValue::try_from_bytes_with(&bytes, map).map_err(delivery)?;
        if response.id().is_some() {
            return Err(invalid());
        }
        Ok(response.with_id(request.id().ok_or_else(invalid)?))
    }
}
