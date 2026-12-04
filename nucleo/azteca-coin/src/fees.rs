use crate::{decode_public_key, vault::Action, Amount, ChainError, Transaction};
use ed25519_dalek::Signature;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Config {
    pub allocations: BTreeMap<String, Amount>,
    pub charge: Amount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer_rates: Option<TransferRates>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_azt: Option<NativeFees>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NativeFees {
    pub mxn_cents_per_azt: Option<u64>,
}

impl NativeFees {
    pub fn charge(&self, tx: &Transaction, base: Amount) -> Result<Amount, ChainError> {
        if base == 0 || self.mxn_cents_per_azt == Some(0) { return Err(ChainError::InvalidFee); }
        let payments = tx.payments_by_recipient()?;
        let mut total = 0u128;
        let unit = 10u128.pow(crate::DECIMALS.into());
        for amount in payments.values() {
            total += match self.mxn_cents_per_azt {
                Some(price) => {
                    let numerator = u128::from(*amount) * u128::from(price);
                    let denominator = 100 * unit;
                    (numerator / denominator + u128::from(numerator % denominator >= denominator / 2))
                        .clamp(200, 100_000)
                }
                None => u128::from(base),
            };
        }
        if payments.len() >= 5 { total = total.div_ceil(2); }
        if let Some(price) = self.mxn_cents_per_azt {
            total = (total * unit).div_ceil(u128::from(price));
        }
        u64::try_from(total).map_err(|_| ChainError::ArithmeticOverflow)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TransferRates {
    pub mxn_cents_per_azt: u64,
    pub gas_units_per_mxn_cent: u64,
}

impl TransferRates {
    pub fn charge(&self, tx: &Transaction) -> Result<Amount, ChainError> {
        let payments = tx.payments_by_recipient()?;
        let denominator = 100 * 10u128.pow(crate::DECIMALS.into());
        let mut cents = 0u128;
        for amount in payments.values() {
            let numerator = u128::from(*amount) * u128::from(self.mxn_cents_per_azt);
            let rounded = numerator / denominator
                + u128::from(numerator % denominator >= denominator / 2);
            cents += rounded.clamp(200, 100_000);
        }
        if payments.len() >= 5 { cents = cents.div_ceil(2); }
        let cents = u64::try_from(cents).map_err(|_| ChainError::ArithmeticOverflow)?;
        cents.checked_mul(self.gas_units_per_mxn_cent).ok_or(ChainError::ArithmeticOverflow)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Authorization {
    pub payer: Option<String>, // None spends the pending withdrawal's veto reserve.
    pub charge: Amount,
    pub reserve: Amount,
    pub signature: String,
}

pub fn sponsor_payload(tx: &Transaction) -> Result<Vec<u8>, ChainError> {
    serde_json::to_vec(&("azt-gas-sponsor-1", tx.signing_payload()?))
        .map_err(|_| ChainError::Serialization)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Reserve {
    pub payer: String,
    pub amount: Amount,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct State {
    pub balances: BTreeMap<String, Amount>,
    pub reserves: BTreeMap<String, Reserve>,
    pub collected: Amount,
}

impl State {
    pub(super) fn new(config: &Config) -> Result<Self, ChainError> {
        if config.native_azt.as_ref().is_some_and(|native|
            !config.allocations.is_empty() || config.transfer_rates.is_some() || native.mxn_cents_per_azt == Some(0)) {
            return Err(ChainError::InvalidFee);
        }
        if config.charge == 0 || config.transfer_rates.as_ref().is_some_and(|rates|
            rates.mxn_cents_per_azt == 0 || rates.gas_units_per_mxn_cent == 0) {
            return Err(ChainError::InvalidFee);
        }
        config.allocations.iter().try_fold(0u64, |sum, (address, amount)| {
            decode_public_key(address)?;
            sum.checked_add(*amount).ok_or(ChainError::ArithmeticOverflow)
        })?;
        Ok(Self { balances: config.allocations.clone(), reserves: BTreeMap::new(), collected: 0 })
    }

    pub(super) fn apply(&mut self, config: &Config, tx: &Transaction, fee: &Authorization, native_balances: &mut BTreeMap<String, Amount>) -> Result<(), ChainError> {
        let action = tx.vault.as_ref().map(|v| &v.action);
        let reserve = if matches!(action, Some(Action::Request)) { config.charge } else { 0 };
        let charge = match (&config.native_azt, &config.transfer_rates, tx.version.as_str()) {
            (Some(native), _, crate::CHAIN_ID_PROTOCOL_VERSION | crate::BATCH_VERSION) => native.charge(tx, config.charge)?,
            (_, Some(rates), crate::CHAIN_ID_PROTOCOL_VERSION | crate::BATCH_VERSION) => rates.charge(tx)?,
            _ => config.charge,
        };
        if fee.charge != charge || fee.reserve != reserve {
            return Err(ChainError::InvalidFee);
        }
        let balances = if config.native_azt.is_some() { native_balances } else { &mut self.balances };
        let veto = matches!(action, Some(Action::Cancel { .. } | Action::Freeze));
        if veto && self.reserves.contains_key(&tx.sender) {
            if fee.payer.is_some() || !fee.signature.is_empty() {
                return Err(ChainError::InvalidFee);
            }
            self.reserves.remove(&tx.sender);
        } else {
            let payer = fee.payer.as_ref().ok_or(ChainError::InvalidFee)?;
            let key = decode_public_key(payer)?;
            let sig = hex::decode(&fee.signature).map_err(|_| ChainError::InvalidSignature)?;
            let sig = Signature::from_slice(&sig).map_err(|_| ChainError::InvalidSignature)?;
            key.verify_strict(&sponsor_payload(tx)?, &sig).map_err(|_| ChainError::InvalidSignature)?;
            let total = fee.charge.checked_add(reserve).ok_or(ChainError::ArithmeticOverflow)?;
            let balance = balances.get_mut(payer).ok_or(ChainError::InvalidFee)?;
            *balance = balance.checked_sub(total).ok_or(ChainError::InvalidFee)?;
            if reserve > 0 {
                if self.reserves.contains_key(&tx.sender) { return Err(ChainError::InvalidFee); }
                self.reserves.insert(tx.sender.clone(), Reserve { payer: payer.clone(), amount: reserve });
            }
            if matches!(action, Some(Action::Release { .. } | Action::Replace { .. })) {
                if let Some(unused) = self.reserves.remove(&tx.sender) {
                    let balance = balances.entry(unused.payer).or_default();
                    *balance = balance.checked_add(unused.amount).ok_or(ChainError::ArithmeticOverflow)?;
                }
            }
        }
        self.collected = self.collected.checked_add(fee.charge).ok_or(ChainError::ArithmeticOverflow)?;
        Ok(())
    }
}
