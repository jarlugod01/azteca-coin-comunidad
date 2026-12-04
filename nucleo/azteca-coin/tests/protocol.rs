use azteca_coin::{Block, Blockchain, ChainConfig, ChainError, Transaction};
use ed25519_dalek::SigningKey;
use rand::rngs::OsRng;
use sha2::{Digest, Sha512};
use std::collections::{BTreeMap, BTreeSet};

fn key() -> SigningKey {
    SigningKey::generate(&mut OsRng)
}
fn addr(k: &SigningKey) -> String {
    hex::encode(k.verifying_key().as_bytes())
}
fn setup() -> (Blockchain, SigningKey, SigningKey, SigningKey) {
    let owner = key();
    let validator = key();
    let recipient = key();
    let mut allocations = BTreeMap::new();
    allocations.insert(addr(&owner), 1_000);
    let cfg = ChainConfig::new(
        [addr(&validator)].into_iter().collect::<BTreeSet<_>>(),
        Some(10_000),
        allocations,
        1,
    );
    (Blockchain::new(cfg).unwrap(), owner, validator, recipient)
}

#[test]
fn signed_transfer_updates_balances_and_nonce() {
    let (mut chain, owner, validator, recipient) = setup();
    let tx = Transaction::sign(&owner, &recipient.verifying_key(), 125, 0).unwrap();
    let block = Block::signed(1, 2, chain.latest_hash().unwrap(), vec![tx], &validator).unwrap();
    chain.append_block(block).unwrap();
    assert_eq!(chain.ledger.balance(&addr(&owner)), 875);
    assert_eq!(chain.ledger.balance(&addr(&recipient)), 125);
    assert_eq!(chain.ledger.next_nonce(&addr(&owner)), 1);
    chain.verify_integrity().unwrap();
}

fn hmac_sha512(key: &[u8], message: &[u8]) -> [u8; 64] {
    let mut block_key = [0u8; 128];
    if key.len() > block_key.len() {
        block_key[..64].copy_from_slice(&Sha512::digest(key));
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36u8; 128];
    let mut outer_pad = [0x5cu8; 128];
    for index in 0..128 {
        inner_pad[index] ^= block_key[index];
        outer_pad[index] ^= block_key[index];
    }
    let mut inner = Sha512::new();
    inner.update(inner_pad);
    inner.update(message);
    let inner_hash = inner.finalize();
    let mut outer = Sha512::new();
    outer.update(outer_pad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn bip39_test_seed(mnemonic: &str) -> [u8; 64] {
    let mut salt = b"mnemonic".to_vec();
    salt.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha512(mnemonic.as_bytes(), &salt);
    let mut output = u;
    for _ in 1..2048 {
        u = hmac_sha512(mnemonic.as_bytes(), &u);
        for (target, byte) in output.iter_mut().zip(u) {
            *target ^= byte;
        }
    }
    output
}

#[test]
fn wallet_bip39_ed25519_json_signature_matches_shared_flutter_vector() {
    // The phrase is the public BIP-39 test vector only; never use it for a wallet.
    let vector: serde_json::Value = serde_json::from_str(include_str!(
        "../../azteca-wallet-v0.2/test_vectors/wallet_v1.json"
    ))
    .unwrap();
    let mnemonic = vector["mnemonic"].as_str().unwrap();
    let derived = bip39_test_seed(mnemonic);
    let sender = SigningKey::from_bytes(derived[..32].try_into().unwrap());
    let recipient = SigningKey::from_bytes(&[0x5a; 32]);
    let payload = &vector["payload"];
    assert_eq!(addr(&sender), payload["sender"].as_str().unwrap());
    assert_eq!(addr(&recipient), payload["recipient"].as_str().unwrap());

    let transaction = Transaction::sign_for_chain(
        payload["chain_id"].as_str().unwrap_or("azt-local-alpha"),
        &sender,
        &recipient.verifying_key(),
        payload["amount"].as_u64().unwrap(),
        payload["nonce"].as_u64().unwrap(),
    )
    .unwrap();
    println!("V2_SIGNATURE={}", transaction.signature);
    assert_eq!(transaction.verify_signature(), Ok(()));
    let encoded = serde_json::to_value(&transaction).unwrap();
    assert_eq!(encoded["sender"], payload["sender"]);
    assert_eq!(encoded["recipient"], payload["recipient"]);
    assert_eq!(encoded["version"], payload["version"]);
    assert_eq!(
        encoded["chain_id"],
        payload["chain_id"].as_str().unwrap_or("azt-local-alpha")
    );
    assert_eq!(encoded["amount"], payload["amount"]);
    assert_eq!(encoded["nonce"], payload["nonce"]);
}

#[test]
fn chain_id_prevents_cross_network_replay() {
    let owner = key();
    let validator = key();
    let recipient = key();
    let mut allocations = BTreeMap::new();
    allocations.insert(addr(&owner), 1_000);
    let make_chain = |id: &str| {
        Blockchain::new(ChainConfig::for_chain(
            id,
            [addr(&validator)].into_iter().collect(),
            Some(10_000),
            allocations.clone(),
            1,
        ))
        .unwrap()
    };
    let tx = Transaction::sign_for_chain("azt-alpha", &owner, &recipient.verifying_key(), 100, 0)
        .unwrap();
    let mut alpha = make_chain("azt-alpha");
    let mut beta = make_chain("azt-beta");
    let block_a = Block::signed(
        1,
        2,
        alpha.latest_hash().unwrap(),
        vec![tx.clone()],
        &validator,
    )
    .unwrap();
    alpha.append_block(block_a).unwrap();
    let block_b = Block::signed(1, 2, beta.latest_hash().unwrap(), vec![tx], &validator).unwrap();
    assert_eq!(beta.append_block(block_b), Err(ChainError::WrongChainId));
    assert_eq!(beta.ledger.balance(&addr(&owner)), 1_000);
    assert_eq!(beta.blocks.len(), 1);
}

#[test]
fn legacy_transaction_is_explicitly_rejected_on_chain_bound_network() {
    let (legacy, owner, validator, recipient) = setup();
    let legacy_tx = Transaction::sign(&owner, &recipient.verifying_key(), 100, 0).unwrap();
    let mut strict = Blockchain::new(ChainConfig::for_chain(
        "azt-strict",
        [addr(&validator)].into_iter().collect(),
        Some(10_000),
        [(addr(&owner), 1_000)].into_iter().collect(),
        1,
    ))
    .unwrap();
    assert!(legacy.config.allow_legacy_transactions);
    let block = Block::signed(
        1,
        2,
        strict.latest_hash().unwrap(),
        vec![legacy_tx],
        &validator,
    )
    .unwrap();
    assert_eq!(
        strict.append_block(block),
        Err(ChainError::LegacyTransactionDisabled)
    );
}

#[test]
fn old_transaction_and_config_json_remain_legacy_compatible() {
    let owner = key();
    let recipient = key();
    let tx = Transaction::sign(&owner, &recipient.verifying_key(), 1, 0).unwrap();
    let mut json = serde_json::to_value(&tx).unwrap();
    json.as_object_mut().unwrap().remove("chain_id");
    let restored: Transaction = serde_json::from_value(json).unwrap();
    assert!(restored.chain_id.is_empty());
    assert_eq!(restored.verify_signature(), Ok(()));
    assert!(serde_json::to_value(restored)
        .unwrap()
        .get("chain_id")
        .is_none());

    let validator = key();
    let old_config = serde_json::json!({
        "validators": [addr(&validator)], "max_supply": null,
        "initial_allocations": {}, "genesis_timestamp": 1
    });
    let restored: ChainConfig = serde_json::from_value(old_config).unwrap();
    assert!(restored.chain_id.is_empty());
    assert!(restored.allow_legacy_transactions);
}

#[test]
fn rejects_double_spend_and_keeps_state_unchanged() {
    let (mut chain, owner, validator, recipient) = setup();
    let tx1 = Transaction::sign(&owner, &recipient.verifying_key(), 700, 0).unwrap();
    let tx2 = Transaction::sign(&owner, &recipient.verifying_key(), 700, 1).unwrap();
    let block = Block::signed(
        1,
        2,
        chain.latest_hash().unwrap(),
        vec![tx1, tx2],
        &validator,
    )
    .unwrap();
    assert_eq!(
        chain.append_block(block),
        Err(ChainError::InsufficientBalance)
    );
    assert_eq!(chain.ledger.balance(&addr(&owner)), 1_000);
    assert_eq!(chain.blocks.len(), 1);
}

#[test]
fn rejects_unauthorized_validator() {
    let (mut chain, _owner, _validator, _recipient) = setup();
    let attacker = key();
    let block = Block::signed(1, 2, chain.latest_hash().unwrap(), vec![], &attacker).unwrap();
    assert_eq!(
        chain.append_block(block),
        Err(ChainError::UnauthorizedValidator)
    );
}

#[test]
fn rejects_tampered_transaction() {
    let (mut chain, owner, validator, recipient) = setup();
    let mut tx = Transaction::sign(&owner, &recipient.verifying_key(), 100, 0).unwrap();
    tx.amount = 101;
    let block = Block::signed(1, 2, chain.latest_hash().unwrap(), vec![tx], &validator).unwrap();
    assert_eq!(chain.append_block(block), Err(ChainError::InvalidSignature));
}

#[test]
fn rejects_wrong_previous_hash() {
    let (mut chain, _owner, validator, _recipient) = setup();
    let block = Block::signed(1, 2, "bad-parent".into(), vec![], &validator).unwrap();
    assert_eq!(
        chain.append_block(block),
        Err(ChainError::InvalidPreviousHash)
    );
}

#[test]
fn rejects_self_transfer_without_changing_balance() {
    let (mut chain, owner, validator, _recipient) = setup();
    let tx = Transaction::sign(&owner, &owner.verifying_key(), 100, 0).unwrap();
    let block = Block::signed(1, 2, chain.latest_hash().unwrap(), vec![tx], &validator).unwrap();
    assert_eq!(chain.append_block(block), Err(ChainError::SelfTransfer));
    assert_eq!(chain.ledger.balance(&addr(&owner)), 1_000);
    assert_eq!(chain.blocks.len(), 1);
}

#[test]
fn rejects_transaction_with_unsupported_version() {
    let (mut chain, owner, validator, recipient) = setup();
    let mut tx = Transaction::sign(&owner, &recipient.verifying_key(), 100, 0).unwrap();
    tx.version = "azteca-99.0".into();
    let block = Block::signed(1, 2, chain.latest_hash().unwrap(), vec![tx], &validator).unwrap();
    assert_eq!(
        chain.append_block(block),
        Err(ChainError::UnsupportedTransactionVersion)
    );
    assert_eq!(chain.blocks.len(), 1);
    assert_eq!(chain.ledger.balance(&addr(&owner)), 1_000);
}

#[test]
fn integrity_check_rejects_modified_genesis() {
    let (mut chain, _owner, _validator, _recipient) = setup();
    chain.blocks[0].timestamp += 1;
    assert_eq!(chain.verify_integrity(), Err(ChainError::GenesisMismatch));
}

#[test]
fn genesis_rejects_noncanonical_public_key_addresses() {
    let owner = key();
    let validator = key();
    let mut allocations = BTreeMap::new();
    allocations.insert(addr(&owner).to_uppercase(), 500);
    let cfg = ChainConfig::new(
        [addr(&validator)].into_iter().collect(),
        Some(1_000),
        allocations,
        1,
    );
    assert!(matches!(
        Blockchain::new(cfg),
        Err(ChainError::InvalidPublicKey)
    ));
}

#[test]
fn rejects_replay_of_transaction_already_in_chain() {
    let (mut chain, owner, validator, recipient) = setup();
    let tx = Transaction::sign(&owner, &recipient.verifying_key(), 100, 0).unwrap();
    let first = Block::signed(
        1,
        2,
        chain.latest_hash().unwrap(),
        vec![tx.clone()],
        &validator,
    )
    .unwrap();
    chain.append_block(first).unwrap();

    let replay = Block::signed(2, 3, chain.latest_hash().unwrap(), vec![tx], &validator).unwrap();
    assert_eq!(chain.append_block(replay), Err(ChainError::InvalidNonce));
    assert_eq!(chain.blocks.len(), 2);
    assert_eq!(chain.ledger.balance(&addr(&owner)), 900);
    assert_eq!(chain.ledger.balance(&addr(&recipient)), 100);
}

#[test]
fn rejects_block_mutated_after_validator_signed_it() {
    let (mut chain, _owner, validator, _recipient) = setup();
    let mut block = Block::signed(1, 2, chain.latest_hash().unwrap(), vec![], &validator).unwrap();
    block.timestamp += 1;
    assert_eq!(chain.append_block(block), Err(ChainError::InvalidSignature));
    assert_eq!(chain.blocks.len(), 1);
}

#[test]
fn integrity_check_rejects_manipulated_ledger_state() {
    let (mut chain, _owner, _validator, _recipient) = setup();
    chain.ledger = Default::default();
    assert_eq!(chain.verify_integrity(), Err(ChainError::InvalidSignature));
}
