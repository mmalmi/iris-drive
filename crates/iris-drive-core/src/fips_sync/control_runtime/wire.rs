use super::{DRIVE_CONTROL_MAX_PAYLOAD_BYTES, FipsSyncError, endpoint_error};

pub(super) const WIRE_VERSION: u8 = 1;
pub(super) const RECORD_ID_BYTES: usize = 16;
pub(super) const MAX_TOPIC_BYTES: usize = 256;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct DecodedRecord {
    pub(super) id: [u8; RECORD_ID_BYTES],
    pub(super) topic: String,
    pub(super) data: Vec<u8>,
}

pub(crate) fn encode_record(topic: &str, data: &[u8]) -> Result<Vec<u8>, FipsSyncError> {
    let topic = topic.trim();
    if topic.is_empty() || topic.len() > MAX_TOPIC_BYTES {
        return Err(endpoint_error("invalid Drive control topic length"));
    }
    if data.len() > DRIVE_CONTROL_MAX_PAYLOAD_BYTES {
        return Err(endpoint_error("Drive control payload exceeds limit"));
    }
    let topic_len = u16::try_from(topic.len())
        .map_err(|_| endpoint_error("Drive control topic exceeds wire limit"))?;
    let data_len = u32::try_from(data.len())
        .map_err(|_| endpoint_error("Drive control payload exceeds wire limit"))?;
    let body_len = 1usize
        .checked_add(RECORD_ID_BYTES)
        .and_then(|len| len.checked_add(2))
        .and_then(|len| len.checked_add(4))
        .and_then(|len| len.checked_add(topic.len()))
        .and_then(|len| len.checked_add(data.len()))
        .ok_or_else(|| endpoint_error("Drive control frame length overflow"))?;
    let body_len = u32::try_from(body_len)
        .map_err(|_| endpoint_error("Drive control frame exceeds wire limit"))?;
    let mut out = Vec::with_capacity(4 + body_len as usize);
    out.extend_from_slice(&body_len.to_be_bytes());
    out.push(WIRE_VERSION);
    out.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    out.extend_from_slice(&topic_len.to_be_bytes());
    out.extend_from_slice(&data_len.to_be_bytes());
    out.extend_from_slice(topic.as_bytes());
    out.extend_from_slice(data);
    Ok(out)
}

pub(super) fn decode_record(input: &mut Vec<u8>) -> Result<Option<DecodedRecord>, FipsSyncError> {
    if input.len() < 4 {
        return Ok(None);
    }
    let body_len = u32::from_be_bytes(input[..4].try_into().expect("four bytes")) as usize;
    let header_len = 1 + RECORD_ID_BYTES + 2 + 4;
    if !(header_len..=DRIVE_CONTROL_MAX_PAYLOAD_BYTES + MAX_TOPIC_BYTES + header_len)
        .contains(&body_len)
    {
        return Err(endpoint_error("invalid Drive control record length"));
    }
    if input.len() < 4 + body_len {
        return Ok(None);
    }
    let body = &input[4..4 + body_len];
    if body[0] != WIRE_VERSION {
        return Err(endpoint_error("unsupported Drive control wire version"));
    }
    let id = body[1..=RECORD_ID_BYTES]
        .try_into()
        .expect("record ID bytes");
    let topic_len = u16::from_be_bytes(
        body[1 + RECORD_ID_BYTES..3 + RECORD_ID_BYTES]
            .try_into()
            .expect("two bytes"),
    ) as usize;
    let data_len = u32::from_be_bytes(
        body[3 + RECORD_ID_BYTES..header_len]
            .try_into()
            .expect("four bytes"),
    ) as usize;
    if topic_len == 0
        || topic_len > MAX_TOPIC_BYTES
        || data_len > DRIVE_CONTROL_MAX_PAYLOAD_BYTES
        || header_len + topic_len + data_len != body_len
    {
        return Err(endpoint_error("invalid Drive control record fields"));
    }
    let topic = std::str::from_utf8(&body[header_len..header_len + topic_len])
        .map_err(|_| endpoint_error("Drive control topic is not UTF-8"))?
        .to_string();
    let data = body[header_len + topic_len..].to_vec();
    input.drain(..4 + body_len);
    Ok(Some(DecodedRecord { id, topic, data }))
}

pub(super) fn same_logical_record(left: &[u8], right: &[u8]) -> bool {
    const ID_START: usize = 4 + 1;
    const ID_END: usize = ID_START + RECORD_ID_BYTES;

    left.len() == right.len()
        && left.len() >= ID_END
        && left[..ID_START] == right[..ID_START]
        && left[ID_END..] == right[ID_END..]
}
