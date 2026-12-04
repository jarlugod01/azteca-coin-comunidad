//! Optional genesis protection for an AZT treasury. No single-key fallback.
use crate::{vault::{Action, VERSION}, ChainError, Transaction};
use fips204::{ml_dsa_44, traits::{SerDes, Verifier}};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const CONTEXT: &[u8] = b"AZT treasury 2-of-3 v1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Treasury {
    address: String,
    keys: [String; 3],
    retired: BTreeSet<String>,
    epoch: u64,
}

fn public(s: &str) -> Result<ml_dsa_44::PublicKey, ChainError> {
    if s.len() != 2624 || !s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(ChainError::InvalidVault);
    }
    let bytes = hex::decode(s).map_err(|_| ChainError::InvalidVault)?;
    if bytes.iter().all(|v| *v == 0) { return Err(ChainError::InvalidVault); }
    ml_dsa_44::PublicKey::try_from_bytes(bytes.try_into().map_err(|_| ChainError::InvalidVault)?)
        .map_err(|_| ChainError::InvalidVault)
}

fn verify(key: &str, sig: &str, msg: &[u8]) -> Result<(), ChainError> {
    if sig.len() != 4840 { return Err(ChainError::InvalidSignature); }
    let bytes = hex::decode(sig).map_err(|_| ChainError::InvalidSignature)?;
    let signature = bytes.try_into().map_err(|_| ChainError::InvalidSignature)?;
    if !public(key)?.verify(msg, &signature, CONTEXT) { return Err(ChainError::InvalidSignature); }
    Ok(())
}

impl Treasury {
    pub(crate) fn new(address: String, keys: [String; 3]) -> Result<Self, ChainError> {
        if keys.iter().collect::<BTreeSet<_>>().len() != 3 { return Err(ChainError::InvalidVault); }
        for k in &keys { public(k)?; }
        Ok(Self { address, keys, epoch: 0, retired: BTreeSet::new() })
    }

    pub fn address(&self) -> &str { &self.address }

    pub fn consistent(&self, address: &str, initial: &[String; 3]) -> bool {
        self.address == address && self.epoch == self.retired.len() as u64
            && self.keys.iter().collect::<BTreeSet<_>>().len() == 3
            && self.keys.iter().all(|k| public(k).is_ok() && !self.retired.contains(&fingerprint(k)))
            && initial.iter().all(|k| self.keys.contains(k) || self.retired.contains(&fingerprint(k)))
    }

    pub(crate) fn authorize(&mut self, tx: &Transaction) -> Result<bool, ChainError> {
        if tx.version != VERSION || !tx.signature.is_empty() || !tx.additional_payments.is_empty() {
            return Err(ChainError::InvalidVault);
        }
        let auth = tx.vault.as_ref().ok_or(ChainError::InvalidVault)?;
        let (epoch, pair, rotation) = match &auth.action {
            Action::TreasuryPay { epoch, signers } => (*epoch, signers, None),
            Action::TreasuryRotate { epoch, signers, slot, new_key } =>
                (*epoch, signers, Some((*slot as usize, new_key))),
            _ => return Err(ChainError::InvalidVault),
        };
        if epoch != self.epoch || pair[0] >= pair[1] || pair[1] >= 3
            || auth.signatures.len() != 2 + usize::from(rotation.is_some()) {
            return Err(ChainError::InvalidSignature);
        }
        let msg = tx.signing_payload()?;
        for (idx, sig) in pair.iter().zip(&auth.signatures) {
            verify(&self.keys[*idx as usize], sig, &msg)?;
        }
        if let Some((slot, new_key)) = rotation {
            if tx.amount != 0 || tx.sender != tx.recipient || slot >= 3
                || self.keys.contains(new_key) || self.retired.contains(&fingerprint(new_key)) {
                return Err(ChainError::InvalidVault);
            }
            // The incoming device also proves possession of its fresh key.
            verify(new_key, &auth.signatures[2], &msg)?;
            self.epoch = self.epoch.checked_add(1).ok_or(ChainError::ArithmeticOverflow)?;
            self.retired.insert(fingerprint(&self.keys[slot]));
            self.keys[slot] = new_key.clone();
            return Ok(false);
        }
        Ok(true)
    }
}

fn fingerprint(key: &str) -> String { hex::encode(Sha256::digest(key.as_bytes())) }
