use crate::{validate_account_address, Amount, ChainError, Transaction};
use fips204::{
    ml_dsa_44,
    traits::{SerDes, Verifier},
};
use fips205::{
    slh_dsa_sha2_128s,
    traits::{SerDes as SlhSerDes, Verifier as SlhVerifier},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const VERSION: &str = "azt-vault-1";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Policy {
    pub spending_key: String,
    pub operator: String,
    pub approver: String,
    pub veto: String,
    pub recovery: [String; 2],
    pub beneficiaries: BTreeSet<String>,
    pub window_blocks: u64,
    pub budget: Amount,
    pub delay_blocks: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    TreasuryPay { epoch: u64, signers: [u8; 2] },
    TreasuryRotate { epoch: u64, signers: [u8; 2], slot: u8, new_key: String },
    Open { policy: Policy },
    Pay,
    Request,
    Release { request_nonce: u64 },
    Cancel { request_nonce: u64 },
    Freeze,
    Replace { policy: Policy },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Authorization {
    pub action: Action,
    pub signatures: Vec<String>,
}

impl Action {
    pub(crate) fn is_control(&self) -> bool {
        matches!(
            self,
            Self::Cancel { .. } | Self::Freeze | Self::Replace { .. }
        )
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Pending {
    nonce: u64,
    recipient: String,
    amount: Amount,
    ready_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Vault {
    policy: Policy,
    window: u64,
    spent: Amount,
    frozen: bool,
    pending: Option<Pending>,
    pub(crate) control_nonce: u64,
}

impl Vault {
    pub(crate) fn spending_key(&self) -> &str {
        &self.policy.spending_key
    }
}

fn parse_key<const N: usize>(encoded: &str) -> Result<[u8; N], ChainError> {
    if encoded.len() != 2 * N || encoded.bytes().any(|c| c.is_ascii_uppercase()) {
        return Err(ChainError::InvalidVault);
    }
    let bytes = hex::decode(encoded).map_err(|_| ChainError::InvalidVault)?;
    bytes.try_into().map_err(|_| ChainError::InvalidVault)
}

impl Policy {
    fn validate(&self) -> Result<(), ChainError> {
        validate_account_address(&self.spending_key)?;
        let roles = [
            &self.operator,
            &self.approver,
            &self.veto,
            &self.recovery[0],
            &self.recovery[1],
        ];
        if self.window_blocks == 0
            || self.budget == 0
            || self.delay_blocks == 0
            || self.beneficiaries.len() > 128
            || roles.iter().collect::<BTreeSet<_>>().len() != roles.len()
        {
            return Err(ChainError::InvalidVault);
        }
        for role in [&self.operator, &self.veto, &self.recovery[0]] {
            ml_dsa_44::PublicKey::try_from_bytes(parse_key(role)?)
                .map_err(|_| ChainError::InvalidVault)?;
        }
        for role in [&self.approver, &self.recovery[1]] {
            slh_dsa_sha2_128s::PublicKey::try_from_bytes(parse_key(role)?)
                .map_err(|_| ChainError::InvalidVault)?;
        }
        for address in &self.beneficiaries {
            validate_account_address(address)?;
        }
        Ok(())
    }
}

fn decode_signature<const N: usize>(sig: &str) -> Result<[u8; N], ChainError> {
    if sig.len() != 2 * N {
        return Err(ChainError::InvalidSignature);
    }
    let bytes = hex::decode(sig).map_err(|_| ChainError::InvalidSignature)?;
    bytes.try_into().map_err(|_| ChainError::InvalidSignature)
}

fn verify(encoded: &str, sig: &str, payload: &[u8], hash_based: bool) -> Result<(), ChainError> {
    let valid = if hash_based {
        let key = slh_dsa_sha2_128s::PublicKey::try_from_bytes(parse_key(encoded)?)
            .map_err(|_| ChainError::InvalidVault)?;
        key.verify(payload, &decode_signature(sig)?, b"AZT vault v1")
    } else {
        let key = ml_dsa_44::PublicKey::try_from_bytes(parse_key(encoded)?)
            .map_err(|_| ChainError::InvalidVault)?;
        key.verify(payload, &decode_signature(sig)?, b"AZT vault v1")
    };
    valid.then_some(()).ok_or(ChainError::InvalidSignature)
}

pub(crate) fn apply(
    existing: Option<&Vault>,
    tx: &Transaction,
    height: u64,
) -> Result<(Vault, bool), ChainError> {
    let auth = tx.vault.as_ref().ok_or(ChainError::InvalidVault)?;
    let mut vault = match (&auth.action, existing) {
        (Action::Open { policy }, None) => {
            policy.validate()?;
            Vault {
                policy: policy.clone(),
                window: height / policy.window_blocks,
                spent: 0,
                frozen: false,
                pending: None,
                control_nonce: 0,
            }
        }
        (Action::Open { .. }, Some(_)) | (_, None) => return Err(ChainError::InvalidVault),
        (_, Some(vault)) => vault.clone(),
    };
    let roles: &[&str] = match &auth.action {
        Action::TreasuryPay { .. } | Action::TreasuryRotate { .. } => return Err(ChainError::InvalidVault),
        Action::Open { .. } | Action::Pay | Action::Release { .. } => &[&vault.policy.operator],
        Action::Request => &[&vault.policy.operator, &vault.policy.approver],
        Action::Cancel { .. } | Action::Freeze => &[&vault.policy.veto],
        Action::Replace { .. } => &[&vault.policy.recovery[0], &vault.policy.recovery[1]],
    };
    if roles.len() != auth.signatures.len() {
        return Err(ChainError::InvalidSignature);
    }
    let payload = tx.signing_payload()?;
    for (index, (role, signature)) in roles.iter().zip(&auth.signatures).enumerate() {
        verify(role, signature, &payload, index == 1)?;
    }
    if auth.action.is_control() {
        if !tx.signature.is_empty() || tx.nonce != vault.control_nonce {
            return Err(ChainError::InvalidVault);
        }
        vault.control_nonce = vault
            .control_nonce
            .checked_add(1)
            .ok_or(ChainError::ArithmeticOverflow)?;
    } else if matches!(auth.action, Action::Open { .. }) {
        tx.verify_signature()?;
    } else {
        tx.verify_with_key(&vault.policy.spending_key)?;
    }

    let transfers = match &auth.action {
        Action::TreasuryPay { .. } | Action::TreasuryRotate { .. } => return Err(ChainError::InvalidVault),
        Action::Pay => {
            if vault.frozen || !vault.policy.beneficiaries.contains(&tx.recipient) {
                return Err(ChainError::InvalidVault);
            }
            let window = height / vault.policy.window_blocks;
            if window != vault.window {
                vault.window = window;
                vault.spent = 0;
            }
            vault.spent = vault
                .spent
                .checked_add(tx.amount)
                .ok_or(ChainError::ArithmeticOverflow)?;
            if vault.spent > vault.policy.budget {
                return Err(ChainError::InvalidVault);
            }
            true
        }
        Action::Request => {
            if vault.frozen
                || vault.pending.is_some()
                || tx.amount == 0
                || tx.sender == tx.recipient
            {
                return Err(ChainError::InvalidVault);
            }
            validate_account_address(&tx.recipient)?;
            let ready_at = height
                .checked_add(vault.policy.delay_blocks)
                .ok_or(ChainError::ArithmeticOverflow)?;
            vault.pending = Some(Pending {
                nonce: tx.nonce,
                recipient: tx.recipient.clone(),
                amount: tx.amount,
                ready_at,
            });
            false
        }
        Action::Release { request_nonce } => {
            let pending = vault.pending.as_ref().ok_or(ChainError::InvalidVault)?;
            if vault.frozen
                || height < pending.ready_at
                || pending.nonce != *request_nonce
                || pending.recipient != tx.recipient
                || pending.amount != tx.amount
            {
                return Err(ChainError::InvalidVault);
            }
            vault.pending = None;
            true
        }
        Action::Cancel { request_nonce } => {
            if vault
                .pending
                .as_ref()
                .is_none_or(|pending| pending.nonce != *request_nonce)
            {
                return Err(ChainError::InvalidVault);
            }
            vault.pending = None;
            false
        }
        Action::Freeze => {
            vault.frozen = true;
            vault.pending = None;
            false
        }
        Action::Replace { policy } => {
            policy.validate()?;
            // Keep the spending window stable during recovery to preserve its accumulated spending.
            if policy.window_blocks != vault.policy.window_blocks {
                return Err(ChainError::InvalidVault);
            }
            vault.policy = policy.clone();
            vault.pending = None;
            vault.frozen = false;
            false
        }
        Action::Open { .. } => false,
    };
    if !transfers
        && !matches!(auth.action, Action::Request)
        && (tx.amount != 0 || tx.sender != tx.recipient)
    {
        return Err(ChainError::InvalidVault);
    }
    Ok((vault, transfers))
}
