//! Minimal CometBFT v0.40.0 ABCI socket protobuf codec.
//! Schema tags follow the pinned upstream `tendermint/abci/types.proto`.
use crate::{AztecaApp, MAX_ADMISSION_BYTES, MAX_ADMISSION_TXS, MAX_ADMISSION_TX_BYTES};
use azteca_coin::Transaction;
use std::path::Path;

// Covers CometBFT's default ~21 MiB consensus block plus ABCI/protobuf overhead.
pub const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
const MAX_PROTO_FIELDS: usize = MAX_ADMISSION_TXS + 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Echo(String),
    Flush,
    Info,
    InitChain {
        chain_id: String,
        app_state_bytes: Vec<u8>,
    },
    Query {
        path: String,
        data: Vec<u8>,
    },
    CheckTx(Vec<u8>),
    Commit,
    ListSnapshots,
    OfferSnapshot,
    LoadSnapshotChunk,
    ApplySnapshotChunk,
    PrepareProposal {
        max_bytes: usize,
        txs: Vec<Vec<u8>>,
    },
    ProcessProposal {
        height: u64,
        txs: Vec<Vec<u8>>,
    },
    ExtendVote,
    VerifyVoteExtension {
        extension: Vec<u8>,
    },
    FinalizeBlock {
        votes: Vec<azteca_coin::emission::CommitVote>,
        height: u64,
        txs: Vec<Vec<u8>>,
    },
    InsertTx(Vec<u8>),
    ReapTxs(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Value<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed,
}

#[derive(Debug)]
pub enum WireError {
    InvalidProtobuf,
    UnsupportedRequest,
    InvalidTransaction,
    TooManyFields,
    TooManyTransactions,
    TransactionTooLarge,
    AggregateTransactionBytesExceeded,
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for WireError {}

fn decode_varint(input: &[u8], cursor: &mut usize) -> Result<u64, WireError> {
    let mut value = 0u64;
    for shift in (0..70).step_by(7) {
        let byte = *input.get(*cursor).ok_or(WireError::InvalidProtobuf)?;
        *cursor += 1;
        if shift == 63 && byte > 1 {
            return Err(WireError::InvalidProtobuf);
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(WireError::InvalidProtobuf)
}

fn fields(input: &[u8]) -> Result<Vec<(u32, Value<'_>)>, WireError> {
    let mut cursor = 0;
    let mut result = Vec::new();
    while cursor < input.len() {
        let key = decode_varint(input, &mut cursor)?;
        let tag = u32::try_from(key >> 3).map_err(|_| WireError::InvalidProtobuf)?;
        if tag == 0 {
            return Err(WireError::InvalidProtobuf);
        }
        let value = match key & 7 {
            0 => Value::Varint(decode_varint(input, &mut cursor)?),
            1 => {
                cursor = cursor
                    .checked_add(8)
                    .filter(|n| *n <= input.len())
                    .ok_or(WireError::InvalidProtobuf)?;
                Value::Fixed
            }
            2 => {
                let len = usize::try_from(decode_varint(input, &mut cursor)?)
                    .map_err(|_| WireError::InvalidProtobuf)?;
                let end = cursor
                    .checked_add(len)
                    .filter(|n| *n <= input.len())
                    .ok_or(WireError::InvalidProtobuf)?;
                let bytes = &input[cursor..end];
                cursor = end;
                Value::Bytes(bytes)
            }
            5 => {
                cursor = cursor
                    .checked_add(4)
                    .filter(|n| *n <= input.len())
                    .ok_or(WireError::InvalidProtobuf)?;
                Value::Fixed
            }
            _ => return Err(WireError::InvalidProtobuf),
        };
        if result.len() >= MAX_PROTO_FIELDS {
            return Err(WireError::TooManyFields);
        }
        result.push((tag, value));
    }
    Ok(result)
}

fn byte_field<'a>(fields: &[(u32, Value<'a>)], tag: u32) -> Option<&'a [u8]> {
    fields.iter().find_map(|(field, value)| {
        if *field == tag {
            if let Value::Bytes(bytes) = value {
                Some(*bytes)
            } else {
                None
            }
        } else {
            None
        }
    })
}
fn all_byte_fields(fields: &[(u32, Value<'_>)], tag: u32) -> Result<Vec<Vec<u8>>, WireError> {
    let mut result = Vec::new();
    let mut total_bytes = 0usize;
    for (field, value) in fields {
        if *field != tag {
            continue;
        }
        let Value::Bytes(bytes) = value else {
            continue;
        };
        if result.len() >= MAX_ADMISSION_TXS {
            return Err(WireError::TooManyTransactions);
        }
        if bytes.len() > MAX_ADMISSION_TX_BYTES {
            return Err(WireError::TransactionTooLarge);
        }
        total_bytes = total_bytes
            .checked_add(bytes.len())
            .filter(|total| *total <= MAX_ADMISSION_BYTES)
            .ok_or(WireError::AggregateTransactionBytesExceeded)?;
        result.push(bytes.to_vec());
    }
    Ok(result)
}
fn commit_votes(data: &[u8]) -> Result<Vec<azteca_coin::emission::CommitVote>, WireError> {
    let mut result = Vec::new();
    for (tag, value) in fields(data)? {
        if tag != 2 { continue; }
        let Value::Bytes(bytes) = value else { return Err(WireError::InvalidProtobuf); };
        let vote = fields(bytes)?;
        let validator = fields(byte_field(&vote, 1).ok_or(WireError::InvalidProtobuf)?)?;
        let address = byte_field(&validator, 1).ok_or(WireError::InvalidProtobuf)?;
        let flag = int_field(&vote, 3);
        if address.len() != 20 || !(1..=3).contains(&flag) { return Err(WireError::InvalidProtobuf); }
        result.push((hex::encode_upper(address), int_field(&validator, 3), flag == 2));
    }
    Ok(result)
}

fn int_field(fields: &[(u32, Value<'_>)], tag: u32) -> u64 {
    fields
        .iter()
        .find_map(|(field, value)| {
            if *field == tag {
                if let Value::Varint(number) = value {
                    Some(*number)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .unwrap_or(0)
}
fn string_field(fields: &[(u32, Value<'_>)], tag: u32) -> Result<String, WireError> {
    let Some(bytes) = byte_field(fields, tag) else {
        return Ok(String::new());
    };
    String::from_utf8(bytes.to_vec()).map_err(|_| WireError::InvalidProtobuf)
}

pub fn decode_request(input: &[u8]) -> Result<Request, WireError> {
    let envelope = fields(input)?;
    let oneof: Vec<_> = envelope
        .iter()
        .filter(|(tag, value)| matches!(value, Value::Bytes(_)) && matches!(*tag, 1..=3 | 5..=22))
        .collect();
    if oneof.len() != 1 {
        return Err(WireError::UnsupportedRequest);
    }
    let (tag, Value::Bytes(payload)) = oneof[0] else {
        return Err(WireError::UnsupportedRequest);
    };
    let nested = match fields(payload) {
        Ok(fields) => fields,
        Err(WireError::TooManyFields) if *tag == 16 => {
            return Ok(Request::PrepareProposal {
                max_bytes: 0,
                txs: Vec::new(),
            });
        }
        Err(WireError::TooManyFields) if *tag == 17 => {
            return Ok(Request::ProcessProposal {
                height: 0,
                txs: vec![Vec::new()],
            });
        }
        Err(error) => return Err(error),
    };
    Ok(match *tag {
        1 => Request::Echo(string_field(&nested, 1)?),
        2 => Request::Flush,
        3 => Request::Info,
        5 => Request::InitChain {
            chain_id: string_field(&nested, 2)?,
            app_state_bytes: byte_field(&nested, 5).unwrap_or_default().to_vec(),
        },
        6 => Request::Query {
            path: string_field(&nested, 2)?,
            data: byte_field(&nested, 1).unwrap_or_default().to_vec(),
        },
        8 => Request::CheckTx(byte_field(&nested, 1).unwrap_or_default().to_vec()),
        11 => Request::Commit,
        12 => Request::ListSnapshots,
        13 => Request::OfferSnapshot,
        14 => Request::LoadSnapshotChunk,
        15 => Request::ApplySnapshotChunk,
        16 => {
            let max_bytes = usize::try_from(int_field(&nested, 1)).unwrap_or(0);
            match all_byte_fields(&nested, 2) {
                Ok(txs) => Request::PrepareProposal { max_bytes, txs },
                Err(
                    WireError::TooManyTransactions
                    | WireError::TransactionTooLarge
                    | WireError::AggregateTransactionBytesExceeded,
                ) => Request::PrepareProposal {
                    max_bytes: 0,
                    txs: Vec::new(),
                },
                Err(error) => return Err(error),
            }
        }
        17 => {
            let height = int_field(&nested, 5);
            match all_byte_fields(&nested, 1) {
                Ok(txs) => Request::ProcessProposal { height, txs },
                Err(
                    WireError::TooManyTransactions
                    | WireError::TransactionTooLarge
                    | WireError::AggregateTransactionBytesExceeded,
                ) => Request::ProcessProposal {
                    height,
                    txs: vec![Vec::new()],
                },
                Err(error) => return Err(error),
            }
        }
        18 => Request::ExtendVote,
        19 => Request::VerifyVoteExtension {
            extension: byte_field(&nested, 4).unwrap_or_default().to_vec(),
        },
        20 => Request::FinalizeBlock {
            votes: commit_votes(byte_field(&nested, 2).unwrap_or_default())?,
            height: int_field(&nested, 5),
            txs: all_byte_fields(&nested, 1)?,
        },
        21 => Request::InsertTx(byte_field(&nested, 1).unwrap_or_default().to_vec()),
        22 => Request::ReapTxs(usize::try_from(int_field(&nested, 1)).unwrap_or(usize::MAX)),
        _ => return Err(WireError::UnsupportedRequest),
    })
}

fn push_varint(output: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        output.push((value as u8) | 0x80);
        value >>= 7;
    }
    output.push(value as u8);
}
fn push_bytes(output: &mut Vec<u8>, tag: u32, bytes: &[u8]) {
    push_varint(output, (u64::from(tag) << 3) | 2);
    push_varint(output, bytes.len() as u64);
    output.extend_from_slice(bytes);
}
fn push_string(output: &mut Vec<u8>, tag: u32, text: &str) {
    if !text.is_empty() {
        push_bytes(output, tag, text.as_bytes());
    }
}
fn push_uint(output: &mut Vec<u8>, tag: u32, number: u64) {
    if number != 0 {
        push_varint(output, u64::from(tag) << 3);
        push_varint(output, number);
    }
}
fn wrap_response(tag: u32, payload: &[u8]) -> Vec<u8> {
    let mut result = Vec::new();
    push_bytes(&mut result, tag, payload);
    result
}
fn tx_from_bytes(bytes: &[u8]) -> Result<Transaction, WireError> {
    serde_json::from_slice(bytes).map_err(|_| WireError::InvalidTransaction)
}

pub fn dispatch(app: &mut AztecaApp, request: Request, data_dir: &Path) -> Vec<u8> {
    match request {
        Request::Echo(message) => {
            let mut p = Vec::new();
            push_string(&mut p, 1, &message);
            wrap_response(2, &p)
        }
        Request::Flush => wrap_response(3, &[]),
        Request::Info => {
            let info = app.info();
            let mut p = Vec::new();
            push_string(&mut p, 2, "azteca-abci-spike-v0.40.0");
            push_uint(&mut p, 3, 2);
            push_uint(&mut p, 4, info.last_block_height);
            if let Ok(hash) = hex::decode(info.last_block_app_hash) {
                push_bytes(&mut p, 5, &hash);
            }
            wrap_response(4, &p)
        }
        Request::InitChain {
            chain_id,
            app_state_bytes,
        } => {
            if let Err(error) = app.validate_init_chain(&chain_id, &app_state_bytes) {
                return exception(&error.to_string());
            }
            let mut p = Vec::new();
            if let Ok(hash) = hex::decode(app.info().last_block_app_hash) {
                push_bytes(&mut p, 3, &hash);
            }
            wrap_response(6, &p)
        }
        Request::Query { path, data } => {
            let value = std::str::from_utf8(&data).ok().and_then(|address| match path.as_str() {
                "/balance" => Some(serde_json::json!({"address":address,"balance_units":app.balance(address),"nonce":app.next_nonce(address)})),
                "/vault" => Some(serde_json::json!({"address":address,"vault":app.vault(address)})),
                "/gas" => app.gas(address),
                "/simular_emision" => address.parse::<u64>().ok().map(|height| {
                    use azteca_coin::emission::{block_reward, scheduled_supply};
                    serde_json::json!({"simulation":true, "height":height,
                        "supply_units":scheduled_supply(height), "reward_units":block_reward(height)})
                }),
                _ => None,
            });
            let mut p = Vec::new();
            if let Some(value) = value {
                push_bytes(&mut p, 7, &serde_json::to_vec(&value).unwrap_or_default());
                push_uint(&mut p, 9, app.info().last_block_height);
            } else {
                push_uint(&mut p, 1, 1);
                push_string(&mut p, 3, "unknown query path");
            }
            wrap_response(7, &p)
        }
        Request::CheckTx(raw) => check_tx_response(app, &raw, 9),
        Request::InsertTx(raw) => check_tx_response(app, &raw, 22),
        Request::ReapTxs(max_bytes) => {
            let mut p = Vec::new();
            for tx in app.reap_txs(max_bytes) {
                push_bytes(&mut p, 1, &tx);
            }
            wrap_response(23, &p)
        }
        Request::Commit => match app.commit(data_dir) {
            Ok(_) => wrap_response(12, &[]),
            Err(error) => exception(&error.to_string()),
        },
        Request::ListSnapshots => wrap_response(13, &[]),
        Request::OfferSnapshot => {
            let mut p = Vec::new();
            push_uint(&mut p, 1, 3);
            wrap_response(14, &p)
        }
        Request::LoadSnapshotChunk => wrap_response(15, &[]),
        Request::ApplySnapshotChunk => {
            let mut p = Vec::new();
            push_uint(&mut p, 1, 5);
            wrap_response(16, &p)
        }
        Request::PrepareProposal { max_bytes, txs } => {
            let parsed: Vec<_> = txs
                .iter()
                .filter_map(|bytes| tx_from_bytes(bytes).ok().map(|tx| (tx, bytes.clone())))
                .collect();
            let selected = app.prepare_proposal_raw(&parsed, max_bytes);
            let mut p = Vec::new();
            for bytes in selected {
                push_bytes(&mut p, 1, &bytes);
            }
            wrap_response(17, &p)
        }
        Request::ProcessProposal { height, txs } => {
            let parsed: Result<Vec<_>, _> = txs.iter().map(|bytes| tx_from_bytes(bytes)).collect();
            let accept =
                parsed.is_ok_and(|transactions| app.process_proposal(height, &transactions));
            let mut p = Vec::new();
            push_uint(&mut p, 1, if accept { 1 } else { 2 });
            wrap_response(18, &p)
        }
        Request::ExtendVote => wrap_response(19, &[]),
        Request::VerifyVoteExtension { extension } => {
            let mut p = Vec::new();
            // Vote extensions have no AZT protocol. Never accept a non-empty one.
            push_uint(&mut p, 1, if extension.is_empty() { 1 } else { 2 });
            wrap_response(20, &p)
        }
        Request::FinalizeBlock { height, txs, votes } => {
            let parsed: Result<Vec<_>, _> = txs.iter().map(|bytes| tx_from_bytes(bytes)).collect();
            match parsed {
                Err(error) => exception(&format!("invalid transaction encoding: {error}")),
                Ok(transactions) => match app.finalize_with_commit(height, &transactions, &votes) {
                    Err(error) => exception(&error.to_string()),
                    Ok(result) => {
                        let mut p = Vec::new();
                        for _ in 0..result.transaction_count {
                            push_bytes(&mut p, 2, &[]);
                        }
                        if let Ok(hash) = hex::decode(result.app_hash) {
                            push_bytes(&mut p, 5, &hash);
                        }
                        wrap_response(21, &p)
                    }
                },
            }
        }
    }
}

fn exception(message: &str) -> Vec<u8> {
    let mut p = Vec::new();
    push_string(&mut p, 1, message);
    wrap_response(1, &p)
}

fn check_tx_response(app: &mut AztecaApp, raw: &[u8], wrapper: u32) -> Vec<u8> {
    let result = match tx_from_bytes(raw) {
        Err(error) => Err(format!("invalid transaction encoding: {error}")),
        Ok(tx) => app.check_tx_with_raw(&tx, raw).map_err(|error| error.to_string()),
    };
    let mut payload = Vec::new();
    if let Err(message) = result {
        push_uint(&mut payload, 1, 1);
        push_string(&mut payload, 3, &message);
    }
    wrap_response(wrapper, &payload)
}

pub fn encode_delimited(message: &[u8]) -> Result<Vec<u8>, WireError> {
    if message.len() > MAX_FRAME_BYTES {
        return Err(WireError::InvalidProtobuf);
    }
    let mut result = Vec::with_capacity(message.len() + 10);
    push_varint(&mut result, message.len() as u64);
    result.extend_from_slice(message);
    Ok(result)
}

pub fn decode_length_prefix(input: &[u8]) -> Result<(usize, usize), WireError> {
    let mut cursor = 0;
    let length = usize::try_from(decode_varint(input, &mut cursor)?)
        .map_err(|_| WireError::InvalidProtobuf)?;
    if length > MAX_FRAME_BYTES {
        return Err(WireError::InvalidProtobuf);
    }
    Ok((length, cursor))
}

#[cfg(test)]
mod tests {
    use super::*;
    use azteca_coin::ChainConfig;
    use ed25519_dalek::SigningKey;
    use std::collections::{BTreeMap, BTreeSet};

    fn test_app() -> (AztecaApp, SigningKey, SigningKey) {
        let owner = SigningKey::from_bytes(&[31; 32]);
        let validator = SigningKey::from_bytes(&[32; 32]);
        let recipient = SigningKey::from_bytes(&[33; 32]);
        let address = |key: &SigningKey| hex::encode(key.verifying_key().as_bytes());
        let config = ChainConfig::for_chain(
            "wire-error-test",
            [address(&validator)].into_iter().collect::<BTreeSet<_>>(),
            Some(500),
            [(address(&owner), 400)]
                .into_iter()
                .collect::<BTreeMap<_, _>>(),
            1,
        );
        (AztecaApp::new(config).unwrap(), owner, recipient)
    }

    fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
        haystack
            .windows(needle.len())
            .any(|window| window == needle)
    }

    #[test]
    fn prepare_proposal_preserves_original_transaction_bytes() {
        let (mut app, owner, recipient) = test_app();
        let tx = Transaction::sign_for_chain(
            "wire-error-test",
            &owner,
            &recipient.verifying_key(),
            1,
            0,
        )
        .unwrap();
        let canonical = serde_json::to_vec(&tx).unwrap();
        let mut raw = Vec::with_capacity(canonical.len() + 1);
        raw.push(b' ');
        raw.extend_from_slice(&canonical);

        dispatch(
            &mut app,
            Request::CheckTx(raw.clone()),
            Path::new("unused"),
        );

        for txs in [Vec::new(), vec![raw.clone()]] {
            let response = dispatch(
                &mut app,
                Request::PrepareProposal {
                    max_bytes: 4_096,
                    txs,
                },
                Path::new("unused"),
            );
            assert!(contains_bytes(&response, &raw));
        }
    }

    #[test]
    fn reap_txs_preserves_original_transaction_bytes() {
        let (mut app, owner, recipient) = test_app();
        let tx = Transaction::sign_for_chain(
            "wire-error-test",
            &owner,
            &recipient.verifying_key(),
            1,
            0,
        )
        .unwrap();
        let canonical = serde_json::to_vec(&tx).unwrap();
        let mut raw = Vec::with_capacity(canonical.len() + 1);
        raw.push(b' ');
        raw.extend_from_slice(&canonical);

        app.check_tx_with_raw(&tx, &raw).unwrap();

        let mut reap_txs = Vec::new();
        push_bytes(&mut reap_txs, 1, &raw);
        let expected = wrap_response(23, &reap_txs);
        let response = dispatch(&mut app, Request::ReapTxs(4_096), Path::new("unused"));

        assert_eq!(response, expected);
    }

    #[test]
    fn decodes_v040_oneof_request_and_repeated_transactions() {
        let mut check = Vec::new();
        push_bytes(&mut check, 1, b"{\"x\":1}");
        push_uint(&mut check, 2, 1);
        let envelope = wrap_response(8, &check);
        assert_eq!(
            decode_request(&envelope).unwrap(),
            Request::CheckTx(b"{\"x\":1}".to_vec())
        );
        let mut prep = Vec::new();
        push_uint(&mut prep, 1, 1000);
        push_bytes(&mut prep, 2, b"a");
        push_bytes(&mut prep, 2, b"b");
        push_uint(&mut prep, 5, 9);
        assert_eq!(
            decode_request(&wrap_response(16, &prep)).unwrap(),
            Request::PrepareProposal {
                max_bytes: 1000,
                txs: vec![b"a".to_vec(), b"b".to_vec()]
            }
        );
    }

    #[test]
    fn accepts_literal_v040_wire_vectors_for_info_and_reap_txs() {
        // Request.info = field 3, empty RequestInfo payload.
        assert_eq!(decode_request(&[0x1a, 0x00]).unwrap(), Request::Info);
        // Request.reap_txs = field 22; RequestReapTxs.max_bytes = field 1 (128).
        assert_eq!(
            decode_request(&[0xb2, 0x01, 0x03, 0x08, 0x80, 0x01]).unwrap(),
            Request::ReapTxs(128)
        );
    }

    #[test]
    fn decodes_init_chain_app_state_bytes_from_official_field_five() {
        let mut init_chain = Vec::new();
        push_string(&mut init_chain, 2, "wire-error-test");
        push_bytes(&mut init_chain, 5, b"{\"chain_id\":\"wire-error-test\"}");
        assert_eq!(
            decode_request(&wrap_response(5, &init_chain)).unwrap(),
            Request::InitChain {
                chain_id: "wire-error-test".to_string(),
                app_state_bytes: b"{\"chain_id\":\"wire-error-test\"}".to_vec(),
            }
        );
    }

    #[test]
    fn init_chain_rejects_app_state_that_differs_from_adapter_config() {
        let (mut app, _, _) = test_app();
        let different = ChainConfig::for_chain(
            "wire-error-test",
            [hex::encode(
                SigningKey::from_bytes(&[32; 32]).verifying_key().as_bytes(),
            )]
            .into_iter()
            .collect::<BTreeSet<_>>(),
            Some(500),
            [(
                hex::encode(SigningKey::from_bytes(&[31; 32]).verifying_key().as_bytes()),
                399,
            )]
            .into_iter()
            .collect::<BTreeMap<_, _>>(),
            1,
        );
        let state = serde_json::to_vec(&different).unwrap();
        let response = dispatch(
            &mut app,
            Request::InitChain {
                chain_id: "wire-error-test".to_string(),
                app_state_bytes: state,
            },
            Path::new("unused"),
        );
        assert!(contains_bytes(
            &response,
            b"AZT genesis app_state does not match the configured chain state"
        ));
        assert_eq!(app.info().last_block_height, 0);
    }
    #[test]
    fn framing_round_trips_and_rejects_oversized_frames() {
        let framed = encode_delimited(b"test").unwrap();
        let (length, prefix) = decode_length_prefix(&framed).unwrap();
        assert_eq!(&framed[prefix..], b"test");
        assert_eq!(length, 4);
        let mut oversized = Vec::new();
        push_varint(&mut oversized, (MAX_FRAME_BYTES + 1) as u64);
        assert!(decode_length_prefix(&oversized).is_err());
    }

    #[test]
    fn rejects_ambiguous_envelopes_and_nonempty_vote_extensions() {
        let mut check = Vec::new();
        push_bytes(&mut check, 1, b"{}");
        let mut ambiguous = wrap_response(8, &check);
        ambiguous.extend(wrap_response(3, &[]));
        assert!(decode_request(&ambiguous).is_err());

        let mut vote = Vec::new();
        push_bytes(&mut vote, 4, b"unsupported");
        assert_eq!(
            decode_request(&wrap_response(19, &vote)).unwrap(),
            Request::VerifyVoteExtension {
                extension: b"unsupported".to_vec()
            }
        );
    }

    #[test]
    fn check_tx_response_preserves_specific_azt_validation_error() {
        let (mut app, owner, recipient) = test_app();
        let tx = Transaction::sign_for_chain(
            "wire-error-test",
            &owner,
            &recipient.verifying_key(),
            1,
            1,
        )
        .unwrap();
        let response = dispatch(
            &mut app,
            Request::CheckTx(serde_json::to_vec(&tx).unwrap()),
            Path::new("unused"),
        );
        assert!(contains_bytes(&response, b"transaction nonce is invalid"));
        assert!(!contains_bytes(&response, b"InvalidTransaction"));
        assert_eq!(app.info().last_block_height, 0);
    }

    #[test]
    fn finalize_block_response_preserves_specific_azt_validation_error() {
        let (mut app, owner, recipient) = test_app();
        let tx = Transaction::sign_for_chain(
            "wire-error-test",
            &owner,
            &recipient.verifying_key(),
            1,
            1,
        )
        .unwrap();
        let response = dispatch(
            &mut app,
            Request::FinalizeBlock {
                votes: vec![],
                height: 1,
                txs: vec![serde_json::to_vec(&tx).unwrap()],
            },
            Path::new("unused"),
        );
        assert!(contains_bytes(&response, b"transaction nonce is invalid"));
        assert!(!contains_bytes(&response, b"InvalidTransaction"));
        assert_eq!(app.info().last_block_height, 0);
    }

    #[test]
    fn invalid_transaction_encoding_remains_distinguishable_from_azt_rejection() {
        let (mut app, _, _) = test_app();
        let response = dispatch(
            &mut app,
            Request::CheckTx(b"not-json".to_vec()),
            Path::new("unused"),
        );
        assert!(contains_bytes(&response, b"invalid transaction encoding"));
        assert!(contains_bytes(&response, b"InvalidTransaction"));
        assert!(!contains_bytes(&response, b"transaction nonce is invalid"));
        assert_eq!(app.info().last_block_height, 0);
    }

    #[test]
    fn oversized_process_proposal_is_rejected_without_closing_abci_request() {
        let (mut app, _, _) = test_app();
        let response = dispatch(
            &mut app,
            Request::ProcessProposal {
                height: 1,
                txs: vec![Vec::new()],
            },
            Path::new("unused"),
        );
        assert_eq!(response, wrap_response(18, &[0x08, 0x02]));
        assert_eq!(app.info().last_block_height, 0);
    }
}
