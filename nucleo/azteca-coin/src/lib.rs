//! Azteca Coin protocol prototype (AZT).
//!
//! V0.1 is a single-process, deterministic Proof-of-Authority chain validator.
//! It is NOT yet a distributed BFT consensus implementation or production network.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use fips204::{ml_dsa_44, traits::{SerDes as MlDsaSerDes, Verifier as MlDsaVerifier}};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

pub type Amount = u64; // smallest AZT units; 1 AZT = 100,000,000 units
pub mod emission;
pub mod treasury;
pub const DECIMALS: u8 = 8;
pub const PROTOCOL_VERSION: &str = "azteca-0.1";
pub const CHAIN_ID_PROTOCOL_VERSION: &str = "azteca-0.2";
pub const ML_DSA_44_TRANSACTION_VERSION: &str = "azteca-0.3-ml-dsa-44";
pub const ML_DSA_44_ADDRESS_PREFIX: &str = "ml-dsa-44:";

const ML_DSA_44_PUBLIC_KEY_BYTES: usize = 1312;
const ML_DSA_44_SIGNATURE_BYTES: usize = 2420;

fn decode_public_key(value: &str) -> Result<VerifyingKey, ChainError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(ChainError::InvalidPublicKey);
    }
    let bytes = hex::decode(value).map_err(|_| ChainError::InvalidPublicKey)?;
    let key_bytes: [u8; 32] = bytes.try_into().map_err(|_| ChainError::InvalidPublicKey)?;
    VerifyingKey::from_bytes(&key_bytes).map_err(|_| ChainError::InvalidPublicKey)
}

fn decode_ml_dsa_44_address(value: &str) -> Result<ml_dsa_44::PublicKey, ChainError> {
    let encoded = value.strip_prefix(ML_DSA_44_ADDRESS_PREFIX)
        .ok_or(ChainError::InvalidPublicKey)?;
    if encoded.len() != ML_DSA_44_PUBLIC_KEY_BYTES * 2
        || !encoded.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(ChainError::InvalidPublicKey);
    }
    let bytes = hex::decode(encoded).map_err(|_| ChainError::InvalidPublicKey)?;
    let bytes: [u8; ML_DSA_44_PUBLIC_KEY_BYTES] = bytes.try_into()
        .map_err(|_| ChainError::InvalidPublicKey)?;
    ml_dsa_44::PublicKey::try_from_bytes(bytes).map_err(|_| ChainError::InvalidPublicKey)
}

/// Builds the canonical AZT address for a raw ML-DSA-44 public key in lowercase hex.
pub fn ml_dsa_44_address_from_public_key_hex(public_key: &str) -> Result<String, ChainError> {
    let address = format!("{ML_DSA_44_ADDRESS_PREFIX}{public_key}");
    decode_ml_dsa_44_address(&address)?;
    Ok(address)
}

pub(crate) fn account_address_uses_ml_dsa_44(address: &str) -> bool {
    address.starts_with(ML_DSA_44_ADDRESS_PREFIX)
}

pub(crate) fn validate_account_address(address: &str) -> Result<(), ChainError> {
    if account_address_uses_ml_dsa_44(address) {
        decode_ml_dsa_44_address(address).map(|_| ())
    } else {
        decode_public_key(address).map(|_| ())
    }
}

pub(crate) fn verify_account_signature(address: &str, message: &[u8], encoded_signature: &str) -> Result<(), ChainError> {
    let signature = hex::decode(encoded_signature).map_err(|_| ChainError::InvalidSignature)?;
    if account_address_uses_ml_dsa_44(address) {
        let key = decode_ml_dsa_44_address(address)?;
        let signature: [u8; ML_DSA_44_SIGNATURE_BYTES] = signature.try_into()
            .map_err(|_| ChainError::InvalidSignature)?;
        if key.verify(message, &signature, &[]) {
            Ok(())
        } else {
            Err(ChainError::InvalidSignature)
        }
    } else {
        let key = decode_public_key(address)?;
        let signature = Signature::from_slice(&signature).map_err(|_| ChainError::InvalidSignature)?;
        key.verify(message, &signature).map_err(|_| ChainError::InvalidSignature)
    }
}

pub(crate) fn verify_fee_sponsor_signature(address: &str, message: &[u8], encoded_signature: &str) -> Result<(), ChainError> {
    if account_address_uses_ml_dsa_44(address) {
        verify_account_signature(address, message, encoded_signature)
    } else {
        let key = decode_public_key(address)?;
        let signature = hex::decode(encoded_signature).map_err(|_| ChainError::InvalidSignature)?;
        let signature = Signature::from_slice(&signature).map_err(|_| ChainError::InvalidSignature)?;
        key.verify_strict(message, &signature).map_err(|_| ChainError::InvalidSignature)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ChainError {
    #[error("invalid block reward configuration or commit")]
    InvalidReward,
    #[error("invalid gas payment or veto reserve")]
    InvalidFee,
    #[error("invalid public key")]
    InvalidPublicKey,
    #[error("invalid signature")]
    InvalidSignature,
    #[error("unsupported transaction protocol version")]
    UnsupportedTransactionVersion,
    #[error("transaction is signed for a different chain")]
    WrongChainId,
    #[error("legacy transactions are disabled on this chain")]
    LegacyTransactionDisabled,
    #[error("this chain requires ML-DSA-44 transaction keys")]
    PostQuantumTransactionsRequired,
    #[error("validator is not authorized")]
    UnauthorizedValidator,
    #[error("block index is not the expected next index")]
    InvalidIndex,
    #[error("previous block hash does not match")]
    InvalidPreviousHash,
    #[error("block timestamp is older than its predecessor")]
    InvalidTimestamp,
    #[error("transaction amount must be greater than zero")]
    ZeroAmount,
    #[error("insufficient balance")]
    InsufficientBalance,
    #[error("transaction nonce is invalid")]
    InvalidNonce,
    #[error("transaction sender does not match signing key")]
    SenderMismatch,
    #[error("self-transfers are not allowed")]
    SelfTransfer,
    #[error("genesis allocations exceed configured maximum supply")]
    SupplyExceeded,
    #[error("arithmetic overflow")]
    ArithmeticOverflow,
    #[error("chain must have at least one validator")]
    NoValidators,
    #[error("chain ID must be nonempty when legacy transactions are disabled")]
    InvalidChainId,
    #[error("genesis timestamp must be nonzero")]
    InvalidGenesisTimestamp,
    #[error("genesis block does not match the configured genesis state")]
    GenesisMismatch,
    #[error("serialization failed")]
    Serialization,
    #[error("vault action rejected by account policy")]
    InvalidVault,
}

pub mod vault;
pub mod fees;
pub const BATCH_VERSION: &str = "azt-batch-1";

pub fn supports_chain_bound_fees(version: &str) -> bool {
    matches!(version, CHAIN_ID_PROTOCOL_VERSION | BATCH_VERSION | ML_DSA_44_TRANSACTION_VERSION)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Payment {
    pub recipient: String,
    pub amount: Amount,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Transaction {
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chain_id: String,
    pub sender: String,
    pub recipient: String,
    pub amount: Amount,
    pub nonce: u64,
    pub signature: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<vault::Authorization>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee: Option<fees::Authorization>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_payments: Vec<Payment>,
}

#[derive(Serialize)]
struct TransactionPayload<'a> {
    version: &'a str,
    sender: &'a str,
    recipient: &'a str,
    amount: Amount,
    nonce: u64,
}

#[derive(Serialize)]
struct ChainBoundTransactionPayload<'a> {
    version: &'a str,
    chain_id: &'a str,
    sender: &'a str,
    recipient: &'a str,
    amount: Amount,
    nonce: u64,
}

impl Transaction {
    fn payments_by_recipient(&self) -> Result<BTreeMap<&str, Amount>, ChainError> {
        let mut grouped = BTreeMap::new();
        for (recipient, amount) in std::iter::once((self.recipient.as_str(), self.amount))
            .chain(self.additional_payments.iter().map(|p| (p.recipient.as_str(), p.amount))) {
            validate_account_address(recipient)?;
            if recipient == self.sender { return Err(ChainError::SelfTransfer); }
            if amount == 0 { return Err(ChainError::ZeroAmount); }
            let entry = grouped.entry(recipient).or_insert(0u64);
            *entry = entry.checked_add(amount).ok_or(ChainError::ArithmeticOverflow)?;
        }
        Ok(grouped)
    }

    pub fn signing_payload(&self) -> Result<Vec<u8>, ChainError> {
        self.payload_bytes()
    }

    fn payload_bytes(&self) -> Result<Vec<u8>, ChainError> {
        if let Some(fee) = &self.fee {
            let mut bare = self.clone();
            bare.fee = None;
            return serde_json::to_vec(&("azt-gas-1", bare.payload_bytes()?, &fee.payer, fee.charge, fee.reserve))
                .map_err(|_| ChainError::Serialization);
        }
        if self.version == BATCH_VERSION {
            if self.chain_id.is_empty() || self.additional_payments.is_empty() || self.vault.is_some() {
                return Err(ChainError::UnsupportedTransactionVersion);
            }
            return serde_json::to_vec(&(BATCH_VERSION, &self.chain_id, &self.sender,
                &self.recipient, self.amount, self.nonce, &self.additional_payments))
                .map_err(|_| ChainError::Serialization);
        }
        if self.version == ML_DSA_44_TRANSACTION_VERSION {
            if self.chain_id.is_empty() || !account_address_uses_ml_dsa_44(&self.sender) || self.vault.is_some() {
                return Err(ChainError::UnsupportedTransactionVersion);
            }
            validate_account_address(&self.recipient)?;
            return serde_json::to_vec(&(
                "azt-transaction-ml-dsa-44-v1",
                &self.version,
                &self.chain_id,
                &self.sender,
                &self.recipient,
                self.amount,
                self.nonce,
                &self.additional_payments,
            )).map_err(|_| ChainError::Serialization);
        }
        if self.version == vault::VERSION && !self.chain_id.is_empty() {
            let auth = self.vault.as_ref().ok_or(ChainError::InvalidVault)?;
            return serde_json::to_vec(&(
                vault::VERSION,
                &self.chain_id,
                &self.sender,
                &self.recipient,
                self.amount,
                self.nonce,
                &auth.action,
            ))
            .map_err(|_| ChainError::Serialization);
        }
        if self.vault.is_some() {
            return Err(ChainError::InvalidVault);
        }
        match self.version.as_str() {
            PROTOCOL_VERSION if self.chain_id.is_empty() => {
                serde_json::to_vec(&TransactionPayload {
                    version: &self.version,
                    sender: &self.sender,
                    recipient: &self.recipient,
                    amount: self.amount,
                    nonce: self.nonce,
                })
            }
            CHAIN_ID_PROTOCOL_VERSION if !self.chain_id.is_empty() => {
                serde_json::to_vec(&ChainBoundTransactionPayload {
                    version: &self.version,
                    chain_id: &self.chain_id,
                    sender: &self.sender,
                    recipient: &self.recipient,
                    amount: self.amount,
                    nonce: self.nonce,
                })
            }
            _ => return Err(ChainError::UnsupportedTransactionVersion),
        }
        .map_err(|_| ChainError::Serialization)
    }

    pub fn sign(
        sender: &SigningKey,
        recipient: &VerifyingKey,
        amount: Amount,
        nonce: u64,
    ) -> Result<Self, ChainError> {
        let mut tx = Self {
            version: PROTOCOL_VERSION.to_string(),
            chain_id: String::new(),
            sender: hex::encode(sender.verifying_key().as_bytes()),
            recipient: hex::encode(recipient.as_bytes()),
            amount,
            nonce,
            signature: String::new(),
            vault: None,
            fee: None,
            additional_payments: Vec::new(),
        };
        let sig = sender.sign(&tx.payload_bytes()?);
        tx.signature = hex::encode(sig.to_bytes());
        Ok(tx)
    }

    pub fn sign_for_chain(
        chain_id: impl Into<String>,
        sender: &SigningKey,
        recipient: &VerifyingKey,
        amount: Amount,
        nonce: u64,
    ) -> Result<Self, ChainError> {
        let chain_id = chain_id.into();
        if chain_id.is_empty() {
            return Err(ChainError::WrongChainId);
        }
        let mut tx = Self {
            version: CHAIN_ID_PROTOCOL_VERSION.to_string(),
            chain_id,
            sender: hex::encode(sender.verifying_key().as_bytes()),
            recipient: hex::encode(recipient.as_bytes()),
            amount,
            nonce,
            signature: String::new(),
            vault: None,
            fee: None,
            additional_payments: Vec::new(),
        };
        tx.signature = hex::encode(sender.sign(&tx.payload_bytes()?).to_bytes());
        Ok(tx)
    }

    /// Creates an unsigned ML-DSA-44 transfer. A hardware or external signer signs
    /// `signing_payload()`; the private key never needs to enter the AZT core.
    pub fn unsigned_ml_dsa_44_for_chain(
        chain_id: impl Into<String>,
        sender: impl Into<String>,
        recipient: impl Into<String>,
        amount: Amount,
        nonce: u64,
    ) -> Result<Self, ChainError> {
        let chain_id = chain_id.into();
        let sender = sender.into();
        let recipient = recipient.into();
        if chain_id.trim().is_empty() {
            return Err(ChainError::WrongChainId);
        }
        if !account_address_uses_ml_dsa_44(&sender) {
            return Err(ChainError::InvalidPublicKey);
        }
        validate_account_address(&sender)?;
        validate_account_address(&recipient)?;
        let tx = Self {
            version: ML_DSA_44_TRANSACTION_VERSION.to_string(),
            chain_id,
            sender,
            recipient,
            amount,
            nonce,
            signature: String::new(),
            vault: None,
            fee: None,
            additional_payments: Vec::new(),
        };
        tx.payload_bytes()?;
        Ok(tx)
    }

    /// Creates an unsigned ML-DSA-44 multi-recipient transfer for a hardware signer.
    pub fn unsigned_ml_dsa_44_batch_for_chain(
        chain_id: impl Into<String>,
        sender: impl Into<String>,
        payments: Vec<Payment>,
        nonce: u64,
    ) -> Result<Self, ChainError> {
        if payments.len() < 2 {
            return Err(ChainError::UnsupportedTransactionVersion);
        }
        let mut payments = payments.into_iter();
        let first = payments.next().ok_or(ChainError::UnsupportedTransactionVersion)?;
        let mut tx = Self::unsigned_ml_dsa_44_for_chain(
            chain_id, sender, first.recipient, first.amount, nonce,
        )?;
        tx.additional_payments = payments.collect();
        tx.payments_by_recipient()?;
        tx.payload_bytes()?;
        Ok(tx)
    }

    pub fn verify_signature(&self) -> Result<(), ChainError> {
        self.verify_with_key(&self.sender)
    }

    fn verify_with_key(&self, address: &str) -> Result<(), ChainError> {
        let message = self.payload_bytes()?;
        match self.version.as_str() {
            ML_DSA_44_TRANSACTION_VERSION => {
                if !account_address_uses_ml_dsa_44(address) { return Err(ChainError::InvalidPublicKey); }
                verify_account_signature(address, &message, &self.signature)
            }
            vault::VERSION => verify_account_signature(address, &message, &self.signature),
            _ => {
                if account_address_uses_ml_dsa_44(address) { return Err(ChainError::InvalidPublicKey); }
                verify_account_signature(address, &message, &self.signature)
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Block {
    pub index: u64,
    pub timestamp: u64,
    pub previous_hash: String,
    pub transactions: Vec<Transaction>,
    pub validator: String,
    pub signature: String,
}

#[derive(Serialize)]
struct BlockPayload<'a> {
    index: u64,
    timestamp: u64,
    previous_hash: &'a str,
    transactions: &'a [Transaction],
    validator: &'a str,
}

impl Block {
    fn payload_bytes(&self) -> Result<Vec<u8>, ChainError> {
        serde_json::to_vec(&BlockPayload {
            index: self.index,
            timestamp: self.timestamp,
            previous_hash: &self.previous_hash,
            transactions: &self.transactions,
            validator: &self.validator,
        })
        .map_err(|_| ChainError::Serialization)
    }

    pub fn signed(
        index: u64,
        timestamp: u64,
        previous_hash: String,
        transactions: Vec<Transaction>,
        key: &SigningKey,
    ) -> Result<Self, ChainError> {
        let mut block = Self {
            index,
            timestamp,
            previous_hash,
            transactions,
            validator: hex::encode(key.verifying_key().as_bytes()),
            signature: String::new(),
        };
        block.signature = hex::encode(key.sign(&block.payload_bytes()?).to_bytes());
        Ok(block)
    }

    pub fn hash(&self) -> Result<String, ChainError> {
        let bytes = serde_json::to_vec(self).map_err(|_| ChainError::Serialization)?;
        Ok(hex::encode(Sha256::digest(bytes)))
    }

    fn verify_signature(&self) -> Result<(), ChainError> {
        let key = decode_public_key(&self.validator)?;
        let sig_bytes = hex::decode(&self.signature).map_err(|_| ChainError::InvalidSignature)?;
        let sig = Signature::from_slice(&sig_bytes).map_err(|_| ChainError::InvalidSignature)?;
        key.verify(&self.payload_bytes()?, &sig)
            .map_err(|_| ChainError::InvalidSignature)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChainConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub treasury_devices: Option<[String; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_treasury: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reward_accounts: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gas: Option<fees::Config>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_veto_priority_height: Option<u64>,
    #[serde(default)]
    pub chain_id: String,
    #[serde(default = "legacy_enabled")]
    pub allow_legacy_transactions: bool,
    /// Requires ML-DSA-44 for user-account transaction signatures and genesis accounts.
    /// This does not change the consensus engine's validator signature algorithm.
    #[serde(default)]
    pub require_post_quantum_transactions: bool,
    /// Authorized validator public keys, hex encoded.
    pub validators: BTreeSet<String>,
    /// None means no protocol-level cap has been selected yet.
    pub max_supply: Option<Amount>,
    /// Initial balances in smallest units. These are created only in genesis.
    pub initial_allocations: BTreeMap<String, Amount>,
    pub genesis_timestamp: u64,
}

fn legacy_enabled() -> bool {
    true
}

impl ChainConfig {
    pub fn new(
        validators: BTreeSet<String>,
        max_supply: Option<Amount>,
        initial_allocations: BTreeMap<String, Amount>,
        genesis_timestamp: u64,
    ) -> Self {
        Self {
            chain_id: String::new(),
            allow_legacy_transactions: true,
            require_post_quantum_transactions: false,
            gas: None,
            treasury_devices: None,
            fee_treasury: None,
            reward_accounts: BTreeMap::new(),
            vault_veto_priority_height: None,
            validators,
            max_supply,
            initial_allocations,
            genesis_timestamp,
        }
    }

    pub fn for_chain(
        chain_id: impl Into<String>,
        validators: BTreeSet<String>,
        max_supply: Option<Amount>,
        initial_allocations: BTreeMap<String, Amount>,
        genesis_timestamp: u64,
    ) -> Self {
        Self {
            chain_id: chain_id.into(),
            allow_legacy_transactions: false,
            require_post_quantum_transactions: false,
            gas: None,
            treasury_devices: None,
            fee_treasury: None,
            reward_accounts: BTreeMap::new(),
            vault_veto_priority_height: None,
            validators,
            max_supply,
            initial_allocations,
            genesis_timestamp,
        }
    }

    pub fn for_post_quantum_chain(
        chain_id: impl Into<String>,
        validators: BTreeSet<String>,
        max_supply: Option<Amount>,
        initial_allocations: BTreeMap<String, Amount>,
        genesis_timestamp: u64,
    ) -> Self {
        let mut config = Self::for_chain(chain_id, validators, max_supply, initial_allocations, genesis_timestamp);
        config.require_post_quantum_transactions = true;
        config
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ledger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    treasury: Option<treasury::Treasury>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gas: Option<fees::State>,
    balances: BTreeMap<String, Amount>,
    nonces: BTreeMap<String, u64>,
    total_supply: Amount,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    vaults: BTreeMap<String, vault::Vault>,
}

impl Ledger {
    pub fn treasury(&self) -> Option<&treasury::Treasury> { self.treasury.as_ref() }

    pub fn vault(&self, address: &str) -> Option<&vault::Vault> {
        self.vaults.get(address)
    }

    pub fn balance(&self, address: &str) -> Amount {
        *self.balances.get(address).unwrap_or(&0)
    }
    pub fn next_nonce(&self, address: &str) -> u64 {
        self.nonces.get(address).copied().unwrap_or(0)
    }
    pub fn total_supply(&self) -> Amount {
        self.total_supply
    }
    pub fn balances(&self) -> &BTreeMap<String, Amount> {
        &self.balances
    }

    /// Stable application commitment over chain ID, committed height, and ordered state maps.
    pub fn application_hash(&self, chain_id: &str, height: u64) -> Result<String, ChainError> {
        let bytes = serde_json::to_vec(&LedgerCommitment {
            domain: "azteca-abci-app-state-v1",
            chain_id,
            height,
            balances: &self.balances,
            nonces: &self.nonces,
            total_supply: self.total_supply,
            treasury: &self.treasury,
            vaults: &self.vaults,
            gas: &self.gas,
        })
        .map_err(|_| ChainError::Serialization)?;
        Ok(hex::encode(Sha256::digest(bytes)))
    }

    fn apply(
        &mut self,
        tx: &Transaction,
        chain_id: &str,
        allow_legacy: bool,
        require_post_quantum_transactions: bool,
        height: u64,
    ) -> Result<(), ChainError> {
        match tx.version.as_str() {
            PROTOCOL_VERSION if allow_legacy && tx.chain_id.is_empty() => {}
            PROTOCOL_VERSION => return Err(ChainError::LegacyTransactionDisabled),
            CHAIN_ID_PROTOCOL_VERSION if tx.chain_id == chain_id && !chain_id.is_empty() => {}
            CHAIN_ID_PROTOCOL_VERSION => return Err(ChainError::WrongChainId),
            BATCH_VERSION if tx.chain_id == chain_id && !chain_id.is_empty() => {}
            BATCH_VERSION => return Err(ChainError::WrongChainId),
            ML_DSA_44_TRANSACTION_VERSION if tx.chain_id == chain_id && !chain_id.is_empty() => {}
            ML_DSA_44_TRANSACTION_VERSION => return Err(ChainError::WrongChainId),
            vault::VERSION if tx.chain_id == chain_id && !chain_id.is_empty() => {}
            vault::VERSION => return Err(ChainError::WrongChainId),
            _ => return Err(ChainError::UnsupportedTransactionVersion),
        }
        validate_account_address(&tx.sender)?;
        validate_account_address(&tx.recipient)?;
        if require_post_quantum_transactions {
            let is_treasury_operation = tx.version == vault::VERSION
                && self.treasury.as_ref().is_some_and(|treasury| treasury.address() == tx.sender)
                && tx.vault.as_ref().is_some_and(|auth| matches!(
                    &auth.action,
                    vault::Action::TreasuryPay { .. } | vault::Action::TreasuryRotate { .. }
                ));
            let vault_signing_key_is_pq = tx.version == vault::VERSION && tx.vault.as_ref().is_some_and(|auth| {
                match &auth.action {
                    vault::Action::Open { policy } => {
                        account_address_uses_ml_dsa_44(&tx.sender)
                            && account_address_uses_ml_dsa_44(&policy.spending_key)
                    }
                    vault::Action::Replace { policy } => account_address_uses_ml_dsa_44(&policy.spending_key),
                    _ => self.vaults.get(&tx.sender).is_some_and(|vault| {
                        account_address_uses_ml_dsa_44(vault.spending_key())
                    }),
                }
            });
            if tx.version != ML_DSA_44_TRANSACTION_VERSION && !is_treasury_operation && !vault_signing_key_is_pq {
                return Err(ChainError::PostQuantumTransactionsRequired);
            }
        }
        let control = tx.version == vault::VERSION
            && tx
                .vault
                .as_ref()
                .is_some_and(|auth| auth.action.is_control());
        if !control && tx.nonce != self.next_nonce(&tx.sender) {
            return Err(ChainError::InvalidNonce);
        }
        let next_nonce = tx
            .nonce
            .checked_add(1)
            .ok_or(ChainError::ArithmeticOverflow)?;
        let existing = self.vaults.get(&tx.sender);
        let next_vault = if let Some(t) = self.treasury.as_mut().filter(|t| t.address() == tx.sender) {
            if !t.authorize(tx)? {
                self.nonces.insert(tx.sender.clone(), next_nonce);
                return Ok(());
            }
            None
        } else if tx.version == vault::VERSION {
            let (updated, transfers) = vault::apply(existing, tx, height)?;
            if !transfers {
                self.vaults.insert(tx.sender.clone(), updated);
                if !control {
                    self.nonces.insert(tx.sender.clone(), next_nonce);
                }
                return Ok(());
            }
            Some(updated)
        } else {
            if existing.is_some() {
                return Err(ChainError::InvalidVault);
            }
            tx.verify_signature()?;
            None
        };
        if tx.version == BATCH_VERSION
            || (tx.version == ML_DSA_44_TRANSACTION_VERSION && !tx.additional_payments.is_empty())
        {
            let payments = tx.payments_by_recipient()?;
            let total = payments.values().try_fold(0u64, |sum, &n|
                sum.checked_add(n).ok_or(ChainError::ArithmeticOverflow))?;
            let remaining = self.balance(&tx.sender).checked_sub(total)
                .ok_or(ChainError::InsufficientBalance)?;
            self.balances.insert(tx.sender.clone(), remaining);
            for (recipient, amount) in payments {
                let balance = self.balance(recipient).checked_add(amount)
                    .ok_or(ChainError::ArithmeticOverflow)?;
                self.balances.insert(recipient.to_owned(), balance);
            }
            self.nonces.insert(tx.sender.clone(), next_nonce);
            return Ok(());
        }
        if tx.amount == 0 {
            return Err(ChainError::ZeroAmount);
        }
        if tx.sender == tx.recipient {
            return Err(ChainError::SelfTransfer);
        }
        let current = self.balance(&tx.sender);
        if current < tx.amount {
            return Err(ChainError::InsufficientBalance);
        }
        let recipient_balance = self
            .balance(&tx.recipient)
            .checked_add(tx.amount)
            .ok_or(ChainError::ArithmeticOverflow)?;
        self.balances.insert(tx.sender.clone(), current - tx.amount);
        self.balances
            .insert(tx.recipient.clone(), recipient_balance);
        self.nonces.insert(tx.sender.clone(), next_nonce);
        if let Some(updated) = next_vault {
            self.vaults.insert(tx.sender.clone(), updated);
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct LedgerCommitment<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    treasury: &'a Option<treasury::Treasury>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gas: &'a Option<fees::State>,
    domain: &'static str,
    chain_id: &'a str,
    height: u64,
    balances: &'a BTreeMap<String, Amount>,
    nonces: &'a BTreeMap<String, u64>,
    total_supply: Amount,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    vaults: &'a BTreeMap<String, vault::Vault>,
}

#[derive(Clone, Debug)]
pub struct Blockchain {
    pub blocks: Vec<Block>,
    pub ledger: Ledger,
    pub config: ChainConfig,
}

impl Blockchain {
    pub fn new(config: ChainConfig) -> Result<Self, ChainError> {
        if !config.allow_legacy_transactions && config.chain_id.trim().is_empty() {
            return Err(ChainError::InvalidChainId);
        }
        if config.require_post_quantum_transactions && config.allow_legacy_transactions {
            return Err(ChainError::PostQuantumTransactionsRequired);
        }
        if config.validators.is_empty() {
            return Err(ChainError::NoValidators);
        }
        for validator in &config.validators {
            decode_public_key(validator)?;
        }
        if let Some(treasury) = &config.fee_treasury {
            if config.reward_accounts.is_empty() || !config.initial_allocations.contains_key(treasury)
                || !config.gas.as_ref().is_some_and(|g| g.native_azt.is_some()) {
                return Err(ChainError::InvalidFee);
            }
            if config.require_post_quantum_transactions && !account_address_uses_ml_dsa_44(treasury) {
                return Err(ChainError::PostQuantumTransactionsRequired);
            }
        }
        if config.require_post_quantum_transactions && config.gas.as_ref().is_some_and(|gas| {
            gas.allocations.keys().any(|address| !account_address_uses_ml_dsa_44(address))
        }) {
            return Err(ChainError::PostQuantumTransactionsRequired);
        }
        if !config.reward_accounts.is_empty() {
            if config.max_supply != Some(emission::SUPPLY_CAP) || config.initial_allocations.len() != 2
                || !config.initial_allocations.values().all(|v| *v == emission::FOUNDER_ALLOCATION)
                || config.reward_accounts.len() != config.validators.len() {
                return Err(ChainError::InvalidReward);
            }
            for validator in &config.validators {
                let bytes = decode_public_key(validator)?.to_bytes();
                let id = hex::encode_upper(&Sha256::digest(bytes)[..20]);
                let account = config.reward_accounts.get(&id).ok_or(ChainError::InvalidReward)?;
                validate_account_address(account)?;
                if config.require_post_quantum_transactions && !account_address_uses_ml_dsa_44(account) {
                    return Err(ChainError::PostQuantumTransactionsRequired);
                }
            }
        }
        if config.genesis_timestamp == 0 {
            return Err(ChainError::InvalidGenesisTimestamp);
        }
        let total = config
            .initial_allocations
            .values()
            .try_fold(0u64, |sum, amount| {
                sum.checked_add(*amount)
                    .ok_or(ChainError::ArithmeticOverflow)
            })?;
        if config.max_supply.is_some_and(|cap| total > cap) {
            return Err(ChainError::SupplyExceeded);
        }
        let treasury = match &config.treasury_devices {
            Some(keys) => {
                if config.allow_legacy_transactions { return Err(ChainError::InvalidVault); }
                let address = config.fee_treasury.clone().ok_or(ChainError::InvalidVault)?;
                Some(treasury::Treasury::new(address, keys.clone())?)
            }
            None => None,
        };
        let mut ledger = Ledger {
            treasury,
            gas: config.gas.as_ref().map(fees::State::new).transpose()?,
            balances: config.initial_allocations.clone(),
            nonces: BTreeMap::new(),
            total_supply: total,
            vaults: BTreeMap::new(),
        };
        // Reject malformed allocation addresses before the chain is created.
        for address in ledger.balances.keys() {
            validate_account_address(address)?;
            if config.require_post_quantum_transactions && !account_address_uses_ml_dsa_44(address) {
                return Err(ChainError::PostQuantumTransactionsRequired);
            }
        }
        let genesis = Block {
            index: 0,
            timestamp: config.genesis_timestamp,
            previous_hash: "0".repeat(64),
            transactions: vec![],
            validator: "GENESIS".to_string(),
            signature: "GENESIS".to_string(),
        };
        // Keep initialization explicit; the genesis block is a protocol constant, not validator-signed.
        ledger.total_supply = total;
        Ok(Self {
            blocks: vec![genesis],
            ledger,
            config,
        })
    }

    pub fn latest_hash(&self) -> Result<String, ChainError> {
        self.blocks.last().ok_or(ChainError::InvalidIndex)?.hash()
    }

    pub fn append_block(&mut self, block: Block) -> Result<(), ChainError> {
        if !self.config.reward_accounts.is_empty() { return Err(ChainError::InvalidReward); }
        let previous = self.blocks.last().ok_or(ChainError::InvalidIndex)?;
        if block.index
            != previous
                .index
                .checked_add(1)
                .ok_or(ChainError::ArithmeticOverflow)?
        {
            return Err(ChainError::InvalidIndex);
        }
        if block.previous_hash != previous.hash()? {
            return Err(ChainError::InvalidPreviousHash);
        }
        if block.timestamp < previous.timestamp {
            return Err(ChainError::InvalidTimestamp);
        }
        if !self.config.validators.contains(&block.validator) {
            return Err(ChainError::UnauthorizedValidator);
        }
        block.verify_signature()?;

        // Apply to a temporary ledger so an invalid transaction cannot partially mutate state.
        let candidate = self.execute_at_height(&block.transactions, block.index)?;
        self.blocks.push(block);
        self.ledger = candidate;
        Ok(())
    }

    /// Validates a deterministic ordered batch against a clone of the current ledger.
    pub fn preview_transactions(&self, transactions: &[Transaction]) -> Result<(), ChainError> {
        self.execute_transactions(transactions).map(|_| ())
    }

    /// Applies an ordered transaction batch to an isolated ledger copy without creating a block.
    /// ABCI adapters can use this to keep proposal/finality logic outside AZT's prototype engine.
    pub fn execute_transactions(&self, transactions: &[Transaction]) -> Result<Ledger, ChainError> {
        let height = self
            .blocks
            .last()
            .ok_or(ChainError::InvalidIndex)?
            .index
            .checked_add(1)
            .ok_or(ChainError::ArithmeticOverflow)?;
        self.execute_at_height(transactions, height)
    }

    pub fn execute_at_height(
        &self,
        transactions: &[Transaction],
        height: u64,
    ) -> Result<Ledger, ChainError> {
        let mut candidate = self.ledger.clone();
        let priority = self
            .config
            .vault_veto_priority_height
            .is_some_and(|h| height >= h);
        let mut released = BTreeSet::new();
        for tx in transactions {
            let is_pq_batch = tx.version == ML_DSA_44_TRANSACTION_VERSION && !tx.additional_payments.is_empty();
            if (tx.version == BATCH_VERSION || is_pq_batch)
                && !self.config.gas.as_ref().is_some_and(|g| g.native_azt.is_some() || g.transfer_rates.is_some()) {
                return Err(ChainError::InvalidFee);
            }
            if tx.version != BATCH_VERSION && tx.version != ML_DSA_44_TRANSACTION_VERSION
                && !tx.additional_payments.is_empty() {
                return Err(ChainError::UnsupportedTransactionVersion);
            }
            if priority {
                match tx.vault.as_ref().map(|v| &v.action) {
                    Some(vault::Action::Release { .. }) => {
                        released.insert(&tx.sender);
                    }
                    Some(vault::Action::Freeze) if released.contains(&tx.sender) => {
                        return Err(ChainError::InvalidVault);
                    }
                    _ => {}
                }
            }
            match (&mut candidate.gas, &self.config.gas, &tx.fee) {
                (Some(state), Some(config), Some(fee)) if tx.version != PROTOCOL_VERSION => {
                    if self.config.require_post_quantum_transactions
                        && fee.payer.as_ref().is_some_and(|payer| !account_address_uses_ml_dsa_44(payer)) {
                        return Err(ChainError::PostQuantumTransactionsRequired);
                    }
                    if config.native_azt.is_some() && fee.payer.as_ref().is_some_and(|p| candidate.vaults.contains_key(p)
                        || candidate.treasury.as_ref().is_some_and(|t| t.address() == p)) {
                        return Err(ChainError::InvalidVault);
                    }
                    state.apply(config, tx, fee, &mut candidate.balances)?;
                }
                (None, None, None) => {}
                _ => return Err(ChainError::InvalidFee),
            }
            candidate.apply(
                tx,
                &self.config.chain_id,
                self.config.allow_legacy_transactions,
                self.config.require_post_quantum_transactions,
                height,
            )?;
        }
        Ok(candidate)
    }

    pub fn verify_integrity(&self) -> Result<(), ChainError> {
        if self.blocks.is_empty() {
            return Err(ChainError::InvalidIndex);
        }
        let mut rebuilt = Blockchain::new(self.config.clone())?;
        if self.blocks.first() != rebuilt.blocks.first() {
            return Err(ChainError::GenesisMismatch);
        }
        for block in self.blocks.iter().skip(1) {
            rebuilt.append_block(block.clone())?;
        }
        if rebuilt.ledger != self.ledger {
            return Err(ChainError::InvalidSignature);
        }
        Ok(())
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use rand::rngs::OsRng;

    fn key() -> SigningKey {
        SigningKey::generate(&mut OsRng)
    }
    fn address(key: &SigningKey) -> String {
        hex::encode(key.verifying_key().as_bytes())
    }

    #[test]
    fn genesis_allocations_are_recorded() {
        let owner = key();
        let validator = key();
        let mut allocations = BTreeMap::new();
        allocations.insert(address(&owner), 500);
        let cfg = ChainConfig::new(
            [address(&validator)].into_iter().collect(),
            Some(1_000),
            allocations,
            1,
        );
        let chain = Blockchain::new(cfg).unwrap();
        assert_eq!(chain.ledger.total_supply(), 500);
        assert_eq!(chain.ledger.balance(&address(&owner)), 500);
    }

    #[test]
    fn rejects_genesis_above_custom_supply_cap() {
        let owner = key();
        let validator = key();
        let mut allocations = BTreeMap::new();
        allocations.insert(address(&owner), 501);
        let cfg = ChainConfig::new(
            [address(&validator)].into_iter().collect(),
            Some(500),
            allocations,
            1,
        );
        assert_eq!(
            Blockchain::new(cfg).unwrap_err(),
            ChainError::SupplyExceeded
        );
    }
}
