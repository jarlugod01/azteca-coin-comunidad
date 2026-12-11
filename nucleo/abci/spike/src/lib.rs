//! Deterministic AZT application core for an isolated CometBFT ABCI 2.0 spike.
//! It includes an isolated ABCI socket adapter, but does not implement consensus.

use azteca_coin::{Amount, Blockchain, ChainConfig, ChainError, Ledger, Transaction};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use thiserror::Error;

pub mod wire;

const SNAPSHOT_FORMAT: u32 = 1;
pub const MAX_ADMISSION_TXS: usize = 4096;
pub const MAX_ADMISSION_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_ADMISSION_TX_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdmissionLimits {
    pub transactions: usize,
    pub bytes: usize,
    pub transaction_bytes: usize,
}

impl Default for AdmissionLimits {
    fn default() -> Self {
        Self {
            transactions: MAX_ADMISSION_TXS,
            bytes: MAX_ADMISSION_BYTES,
            transaction_bytes: MAX_ADMISSION_TX_BYTES,
        }
    }
}

impl AdmissionLimits {
    fn validate(self) -> bool {
        self.transactions > 0
            && self.bytes > 0
            && self.transaction_bytes > 0
            && self.transaction_bytes <= self.bytes
            && self.transactions <= MAX_ADMISSION_TXS
            && self.bytes <= MAX_ADMISSION_BYTES
            && self.transaction_bytes <= MAX_ADMISSION_TX_BYTES
    }
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Chain(#[from] ChainError),
    #[error("proposal height is not the next committed height")]
    InvalidHeight,
    #[error("a finalized block is already waiting for Commit")]
    PendingCommit,
    #[error("no finalized block is waiting for Commit")]
    NothingToCommit,
    #[error("snapshot belongs to a different chain configuration")]
    WrongChain,
    #[error("AZT genesis app_state is malformed")]
    InvalidGenesisConfig,
    #[error("AZT genesis app_state does not match the configured chain state")]
    GenesisConfigMismatch,
    #[error("snapshot application hash does not match its state")]
    SnapshotHashMismatch,
    #[error("conflicting snapshots exist at one height")]
    ConflictingSnapshots,
    #[error("snapshot is malformed or has an unsupported format")]
    InvalidSnapshot,
    #[error("pending transaction admission limit reached")]
    AdmissionLimit,
    #[error("invalid pending transaction admission limits")]
    InvalidAdmissionLimits,
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Serialization(#[from] serde_json::Error),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InfoResponse {
    pub last_block_height: u64,
    pub last_block_app_hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FinalizeResponse {
    pub height: u64,
    pub app_hash: String,
    pub transaction_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Snapshot {
    format_version: u32,
    config: ChainConfig,
    height: u64,
    ledger: Ledger,
    app_hash: String,
}

struct PendingCommit {
    response: FinalizeResponse,
    ledger: Ledger,
    transactions: Vec<Transaction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PersistPoint {
    TempFileSynced,
    SnapshotRenamed,
}

pub struct AztecaApp {
    chain: Blockchain,
    height: u64,
    app_hash: String,
    pending: Option<PendingCommit>,
    admission: Vec<Transaction>,
    admission_raw: Vec<Vec<u8>>,
    admission_bytes: usize,
    admission_limits: AdmissionLimits,
}

impl AztecaApp {
    pub fn new(config: ChainConfig) -> Result<Self, AppError> {
        Self::new_with_admission_limits(config, AdmissionLimits::default())
    }

    pub fn new_with_admission_limits(
        config: ChainConfig,
        admission_limits: AdmissionLimits,
    ) -> Result<Self, AppError> {
        if !admission_limits.validate() {
            return Err(AppError::InvalidAdmissionLimits);
        }
        let chain = Blockchain::new(config)?;
        if chain.config.allow_legacy_transactions || chain.config.chain_id.trim().is_empty() {
            return Err(AppError::WrongChain);
        }
        let app_hash = chain.ledger.application_hash(&chain.config.chain_id, 0)?;
        Ok(Self {
            chain,
            height: 0,
            app_hash,
            pending: None,
            admission: Vec::new(),
            admission_raw: Vec::new(),
            admission_bytes: 0,
            admission_limits,
        })
    }

    pub fn info(&self) -> InfoResponse {
        InfoResponse {
            last_block_height: self.height,
            last_block_app_hash: self.app_hash.clone(),
        }
    }

    pub fn chain_id(&self) -> &str {
        &self.chain.config.chain_id
    }

    /// Binds the external ABCI genesis payload to the exact AZT configuration used by this app.
    pub fn validate_init_chain(
        &self,
        chain_id: &str,
        app_state_bytes: &[u8],
    ) -> Result<(), AppError> {
        if chain_id != self.chain.config.chain_id {
            return Err(AppError::WrongChain);
        }
        let genesis_config: ChainConfig =
            serde_json::from_slice(app_state_bytes).map_err(|_| AppError::InvalidGenesisConfig)?;
        if serde_json::to_value(&genesis_config)? != serde_json::to_value(&self.chain.config)? {
            return Err(AppError::GenesisConfigMismatch);
        }
        Ok(())
    }

    /// ABCI ReapTxs uses a serialized-byte limit (`max_bytes`); zero means unlimited.
    pub fn reap_txs(&self, max_bytes: usize) -> Vec<Vec<u8>> {
        let mut txs = Vec::new();
        let mut used = 0usize;
        let byte_limit = if max_bytes == 0 {
            usize::MAX
        } else {
            max_bytes
        };
        for tx in &self.admission {
            let Ok(encoded) = serde_json::to_vec(tx) else {
                break;
            };
            if used.saturating_add(encoded.len()) > byte_limit {
                break;
            }
            used += encoded.len();
            txs.push(encoded);
        }
        txs
    }

    fn executable_veto(&self, tx: &Transaction) -> bool {
        let next = self.height.saturating_add(1);
        self.chain
            .config
            .vault_veto_priority_height
            .is_some_and(|h| next >= h)
            && matches!(
                tx.vault.as_ref().map(|auth| &auth.action),
                Some(azteca_coin::vault::Action::Freeze)
            )
            && self
                .chain
                .execute_at_height(std::slice::from_ref(tx), next)
                .is_ok()
    }

    /// ABCI CheckTx-style validation against committed state. Mempool overlays belong to admission,
    /// not deterministic block execution.
    pub fn check_tx(&mut self, tx: &Transaction) -> Result<(), AppError> {
        let raw = serde_json::to_vec(tx)?;
        self.check_tx_with_raw(tx, &raw)
    }

    /// Preserves the submitted transaction bytes for CometBFT proposal construction.
    pub fn check_tx_with_raw(&mut self, tx: &Transaction, raw: &[u8]) -> Result<(), AppError> {
        if self.admission.contains(tx) {
            return Ok(());
        }
        let encoded_size = raw.len();
        if encoded_size <= self.admission_limits.transaction_bytes && self.executable_veto(tx) {
            // Verify the veto before replacing any previously accepted transaction.
            let mut selected = vec![tx.clone()];
            let mut selected_raw = vec![raw.to_vec()];
            let mut bytes = encoded_size;
            for (queued, queued_raw) in self.admission.iter().zip(&self.admission_raw) {
                let mut trial = selected.clone();
                trial.push(queued.clone());
                if self.chain.execute_at_height(&trial, self.height.saturating_add(1)).is_err() {
                    continue;
                }
                bytes = bytes.checked_add(queued_raw.len()).ok_or(AppError::AdmissionLimit)?;
                selected = trial;
                selected_raw.push(queued_raw.clone());
            }
            if selected.len() > self.admission_limits.transactions
                || bytes > self.admission_limits.bytes
            {
                return Err(AppError::AdmissionLimit);
            }
            self.admission = selected;
            self.admission_raw = selected_raw;
            self.admission_bytes = bytes;
            return Ok(());
        }
        if encoded_size > self.admission_limits.transaction_bytes
            || self.admission.len() >= self.admission_limits.transactions
            || self
                .admission_bytes
                .checked_add(encoded_size)
                .is_none_or(|total| total > self.admission_limits.bytes)
        {
            return Err(AppError::AdmissionLimit);
        }
        let mut trial = self.admission.clone();
        trial.push(tx.clone());
        self.chain
            .execute_at_height(&trial, self.height.saturating_add(1))?;
        self.admission = trial;
        self.admission_raw.push(raw.to_vec());
        self.admission_bytes += encoded_size;
        Ok(())
    }

    /// Selects a stable prefix in caller-provided order within the byte budget.
    pub fn prepare_proposal(
        &self,
        transactions: &[Transaction],
        max_bytes: usize,
    ) -> Vec<Transaction> {
        let mut selected = Vec::new();
        let mut used = 0usize;
        // CometBFT's `app` mempool deliberately passes no transactions to
        // PrepareProposal; the application must select from its own pending pool.
        let candidates = if transactions.is_empty() {
            &self.admission
        } else {
            transactions
        };
        let (vetoes, ordinary): (Vec<_>, Vec<_>) =
            candidates.iter().partition(|tx| self.executable_veto(tx));
        let has_veto = !vetoes.is_empty();
        for tx in vetoes.into_iter().chain(ordinary) {
            let Ok(encoded) = serde_json::to_vec(tx) else {
                break;
            };
            if used.saturating_add(encoded.len()) > max_bytes {
                break;
            }
            let mut trial = selected.clone();
            trial.push(tx.clone());
            if self
                .chain
                .execute_at_height(&trial, self.height.saturating_add(1))
                .is_err()
            {
                if has_veto {
                    continue;
                }
                break;
            }
            used += encoded.len();
            selected.push(tx.clone());
        }
        selected
    }

    /// Selects transactions while returning their original wire bytes unchanged.
    pub fn prepare_proposal_raw(
        &self,
        transactions: &[(Transaction, Vec<u8>)],
        max_bytes: usize,
    ) -> Vec<Vec<u8>> {
        let candidates: Vec<(Transaction, Vec<u8>)> = if transactions.is_empty() {
            self.admission.iter().cloned().zip(self.admission_raw.iter().cloned()).collect()
        } else {
            transactions.to_vec()
        };
        let (vetoes, ordinary): (Vec<_>, Vec<_>) =
            candidates.iter().partition(|(tx, _)| self.executable_veto(tx));
        let has_veto = !vetoes.is_empty();
        let mut selected = Vec::new();
        let mut selected_transactions = Vec::new();
        let mut used = 0usize;
        for (tx, raw) in vetoes.into_iter().chain(ordinary) {
            if used.saturating_add(raw.len()) > max_bytes {
                break;
            }
            let mut trial = selected_transactions.clone();
            trial.push(tx.clone());
            if self.chain.execute_at_height(&trial, self.height.saturating_add(1)).is_err() {
                if has_veto {
                    continue;
                }
                break;
            }
            used += raw.len();
            selected_transactions.push(tx.clone());
            selected.push(raw.clone());
        }
        selected
    }

    pub fn process_proposal(&self, height: u64, transactions: &[Transaction]) -> bool {
        height == self.height.saturating_add(1)
            && self.pending.is_none()
            && self.chain.execute_at_height(transactions, height).is_ok()
    }

    /// Computes candidate results without making them visible to Info/CheckTx until Commit.
    pub fn finalize_block(
        &mut self,
        height: u64,
        transactions: &[Transaction],
    ) -> Result<FinalizeResponse, AppError> {
        self.finalize_with_commit(height, transactions, &[])
    }

    pub fn finalize_with_commit(&mut self, height: u64, transactions: &[Transaction],
        votes: &[azteca_coin::emission::CommitVote]) -> Result<FinalizeResponse, AppError> {
        if self.pending.is_some() {
            return Err(AppError::PendingCommit);
        }
        if height != self.height.checked_add(1).ok_or(AppError::InvalidHeight)? {
            return Err(AppError::InvalidHeight);
        }
        let mut ledger = self.chain.execute_at_height(transactions, height)?;
        let previous_fees = self.chain.ledger.gas.as_ref().map_or(0, |g| g.collected);
        ledger.credit_commit(&self.chain.config, height - 1, votes, previous_fees)?;
        let app_hash = ledger.application_hash(&self.chain.config.chain_id, height)?;
        let response = FinalizeResponse {
            height,
            app_hash,
            transaction_count: transactions.len(),
        };
        self.pending = Some(PendingCommit {
            response: response.clone(),
            ledger,
            transactions: transactions.to_vec(),
        });
        Ok(response)
    }

    /// Durably records a unique height/hash snapshot before advancing committed in-memory state.
    pub fn commit(&mut self, data_dir: &Path) -> Result<InfoResponse, AppError> {
        self.commit_with_persist_hook(data_dir, |_| Ok(()))
    }

    fn commit_with_persist_hook(
        &mut self,
        data_dir: &Path,
        hook: impl FnMut(PersistPoint) -> io::Result<()>,
    ) -> Result<InfoResponse, AppError> {
        let pending = self.pending.take().ok_or(AppError::NothingToCommit)?;
        let snapshot = Snapshot {
            format_version: SNAPSHOT_FORMAT,
            config: self.chain.config.clone(),
            height: pending.response.height,
            ledger: pending.ledger.clone(),
            app_hash: pending.response.app_hash.clone(),
        };
        if let Err(error) = persist_snapshot_with_hook(data_dir, &snapshot, hook) {
            self.pending = Some(pending);
            return Err(error);
        }
        self.chain.ledger = pending.ledger;
        self.height = pending.response.height;
        self.app_hash = pending.response.app_hash;
        let queued: Vec<_> = self.admission.drain(..)
            .zip(self.admission_raw.drain(..))
            .filter(|(tx, _)| !pending.transactions.contains(tx))
            .collect();
        self.admission_bytes = 0;
        let mut valid = Vec::new();
        let mut valid_raw = Vec::new();
        for (tx, raw) in queued {
            let encoded_size = raw.len();
            if encoded_size > self.admission_limits.transaction_bytes
                || valid.len() >= self.admission_limits.transactions
                || self
                    .admission_bytes
                    .checked_add(encoded_size)
                    .is_none_or(|total| total > self.admission_limits.bytes)
            {
                continue;
            }
            let mut trial = valid.clone();
            trial.push(tx.clone());
            if self
                .chain
                .execute_at_height(&trial, self.height.saturating_add(1))
                .is_ok()
            {
                self.admission_bytes += encoded_size;
                valid = trial;
                valid_raw.push(raw);
            }
        }
        self.admission = valid;
        self.admission_raw = valid_raw;
        Ok(self.info())
    }

    pub fn load(config: ChainConfig, data_dir: &Path) -> Result<Self, AppError> {
        Self::load_with_admission_limits(config, data_dir, AdmissionLimits::default())
    }

    pub fn load_with_admission_limits(
        config: ChainConfig,
        data_dir: &Path,
        admission_limits: AdmissionLimits,
    ) -> Result<Self, AppError> {
        let mut app = Self::new_with_admission_limits(config, admission_limits)?;
        if !data_dir.exists() {
            return Ok(app);
        }
        let mut snapshots = Vec::new();
        for entry in fs::read_dir(data_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json")
                || !path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("snapshot-"))
            {
                continue;
            }
            let snapshot: Snapshot = serde_json::from_slice(&fs::read(path)?)?;
            validate_snapshot(&snapshot, &app.chain.config)?;
            snapshots.push(snapshot);
        }
        snapshots.sort_by_key(|snapshot| snapshot.height);
        if snapshots
            .windows(2)
            .any(|pair| pair[0].height == pair[1].height && pair[0].app_hash != pair[1].app_hash)
        {
            return Err(AppError::ConflictingSnapshots);
        }
        if let Some(latest) = snapshots.last() {
            app.height = latest.height;
            app.app_hash = latest.app_hash.clone();
            app.chain.ledger = latest.ledger.clone();
        }
        Ok(app)
    }

    pub fn balance(&self, address: &str) -> Amount {
        self.chain.ledger.balance(address)
    }
    pub fn gas(&self, address: &str) -> Option<serde_json::Value> {
        let gas = self.chain.ledger.gas.as_ref()?;
        let config = self.chain.config.gas.as_ref()?;
        let mut result = serde_json::json!({"balance": gas.balances.get(address).copied().unwrap_or(0),
            "reserve": gas.reserves.get(address), "collected": gas.collected, "charge": config.charge});
        if let Some(treasury) = &self.chain.config.fee_treasury {
            result["fee_treasury"] = serde_json::json!(treasury);
            result["pending_fee_units"] = serde_json::json!(gas.collected);
        }
        if let Some(native) = &config.native_azt {
            result["asset"] = serde_json::json!("AZT");
            result["balance"] = serde_json::json!(self.balance(address));
            if let Some(t) = self.chain.ledger.treasury() {
                result["treasury_devices"] = serde_json::to_value(t).expect("serializable treasury");
            }
            result["mxn_cents_per_azt"] = serde_json::json!(native.mxn_cents_per_azt);
        }
        if let Some(rates) = &config.transfer_rates {
            result["transfer_rates"] = serde_json::json!(rates);
        }
        Some(result)
    }
    pub fn vault(&self, address: &str) -> Option<&azteca_coin::vault::Vault> {
        self.chain.ledger.vault(address)
    }
    pub fn next_nonce(&self, address: &str) -> u64 {
        self.chain.ledger.next_nonce(address)
    }
}

fn validate_snapshot(snapshot: &Snapshot, expected: &ChainConfig) -> Result<(), AppError> {
    if snapshot.format_version != SNAPSHOT_FORMAT {
        return Err(AppError::InvalidSnapshot);
    }
    if serde_json::to_value(&snapshot.config)? != serde_json::to_value(expected)? {
        return Err(AppError::WrongChain);
    }
    match (snapshot.ledger.treasury(), &expected.treasury_devices) {
        (None, None) => {}
        (Some(t), Some(keys)) if expected.fee_treasury.as_deref().is_some_and(|a| t.consistent(a, keys)) => {}
        _ => return Err(AppError::InvalidSnapshot),
    }
    let expected_hash = snapshot
        .ledger
        .application_hash(&snapshot.config.chain_id, snapshot.height)?;
    if expected_hash != snapshot.app_hash {
        return Err(AppError::SnapshotHashMismatch);
    }
    let mut calculated_supply = snapshot
        .ledger
        .balances()
        .values()
        .try_fold(0u64, |sum, amount| sum.checked_add(*amount))
        .ok_or(AppError::InvalidSnapshot)?;
    match (&snapshot.ledger.gas, &expected.gas) {
        (Some(gas), Some(config)) => {
            let issued = config.allocations.values().try_fold(0u64, |s, n| s.checked_add(*n));
            let accounted = gas.balances.values().copied()
                .chain(gas.reserves.values().map(|r| r.amount))
                .try_fold(gas.collected, |s, n| s.checked_add(n));
            if config.native_azt.is_some() {
                if !gas.balances.is_empty() { return Err(AppError::InvalidSnapshot); }
                calculated_supply = calculated_supply.checked_add(accounted.ok_or(AppError::InvalidSnapshot)?)
                    .ok_or(AppError::InvalidSnapshot)?;
            }
            if (config.native_azt.is_none() && (issued.is_none() || issued != accounted)) ||
                gas.reserves.values().any(|r| r.amount != config.charge) {
                return Err(AppError::InvalidSnapshot);
            }
        }
        (None, None) => {}
        _ => return Err(AppError::InvalidSnapshot),
    }
    if (!expected.reward_accounts.is_empty()
        && calculated_supply != azteca_coin::emission::scheduled_supply(snapshot.height.saturating_sub(1)))
        || calculated_supply != snapshot.ledger.total_supply()
        || expected
            .max_supply
            .is_some_and(|cap| calculated_supply > cap)
    {
        return Err(AppError::InvalidSnapshot);
    }
    Ok(())
}

fn persist_snapshot_with_hook(
    data_dir: &Path,
    snapshot: &Snapshot,
    mut hook: impl FnMut(PersistPoint) -> io::Result<()>,
) -> Result<(), AppError> {
    fs::create_dir_all(data_dir)?;
    let bytes = serde_json::to_vec(snapshot)?;
    let target = data_dir.join(format!(
        "snapshot-{:020}-{}.json",
        snapshot.height, snapshot.app_hash
    ));
    if target.exists() {
        return if fs::read(&target)? == bytes {
            Ok(())
        } else {
            Err(AppError::ConflictingSnapshots)
        };
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = data_dir.join(format!("snapshot-{}-{nanos}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    hook(PersistPoint::TempFileSynced)?;
    if let Err(error) = fs::rename(&temp, &target) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::Io(error));
    }
    hook(PersistPoint::SnapshotRenamed)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use std::{
        collections::{BTreeMap, BTreeSet},
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);
    fn keys() -> (SigningKey, SigningKey, SigningKey) {
        (
            SigningKey::from_bytes(&[11; 32]),
            SigningKey::from_bytes(&[12; 32]),
            SigningKey::from_bytes(&[13; 32]),
        )
    }
    fn address(key: &SigningKey) -> String {
        hex::encode(key.verifying_key().as_bytes())
    }
    fn config() -> ChainConfig {
        let (owner, validator, _) = keys();
        ChainConfig::for_chain(
            "abci-spike-test",
            [address(&validator)].into_iter().collect::<BTreeSet<_>>(),
            Some(500),
            [(address(&owner), 400)]
                .into_iter()
                .collect::<BTreeMap<_, _>>(),
            1,
        )
    }
    fn transfer(nonce: u64, amount: u64) -> Transaction {
        let (owner, _, recipient) = keys();
        Transaction::sign_for_chain(
            "abci-spike-test",
            &owner,
            &recipient.verifying_key(),
            amount,
            nonce,
        )
        .unwrap()
    }
    fn temp_dir() -> PathBuf {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("azt-abci-spike-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        path
    }
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn vault_rules_apply_to_admission_proposals_and_commits() {
        use azteca_coin::vault::{Action, Authorization, Policy, VERSION};
        use ed25519_dalek::Signer as _;
        use fips204::{
            ml_dsa_44,
            traits::{KeyGen, SerDes as _, Signer as _},
        };
        use fips205::{
            slh_dsa_sha2_128s,
            traits::{SerDes as _, Signer as _},
        };

        let (owner, other, recipient) = keys();
        let sender = address(&owner);
        let beneficiary = address(&recipient);
        let other_address = address(&other);
        let (operator_pk, operator) = ml_dsa_44::KG::try_keygen().unwrap();
        let (veto_pk, veto) = ml_dsa_44::KG::try_keygen().unwrap();
        let (recovery_pk, recovery) = ml_dsa_44::KG::try_keygen().unwrap();
        let (approver_pk, approver) = slh_dsa_sha2_128s::try_keygen().unwrap();
        let (recovery_offline_pk, recovery_offline) = slh_dsa_sha2_128s::try_keygen().unwrap();
        let policy = Policy {
            spending_key: sender.clone(),
            operator: hex::encode(operator_pk.into_bytes()),
            approver: hex::encode(approver_pk.into_bytes()),
            veto: hex::encode(veto_pk.into_bytes()),
            recovery: [
                hex::encode(recovery_pk.into_bytes()),
                hex::encode(recovery_offline_pk.into_bytes()),
            ],
            beneficiaries: [beneficiary.clone()].into_iter().collect(),
            window_blocks: 10,
            budget: 20,
            delay_blocks: 2,
        };
        let sign = |action: Action, recipient: &str, amount, nonce| {
            let mut tx = Transaction {
                version: VERSION.into(),
                chain_id: "abci-spike-test".into(),
                sender: sender.clone(),
                recipient: recipient.into(),
                amount,
                nonce,
                signature: String::new(),
                fee: None,
                additional_payments: Vec::new(),
                vault: Some(Authorization {
                    action: action.clone(),
                    signatures: vec![],
                }),
            };
            let bytes = tx.signing_payload().unwrap();
            let context = b"AZT vault v1";
            let signer = match action {
                Action::Freeze | Action::Cancel { .. } => &veto,
                Action::Replace { .. } => &recovery,
                _ => {
                    tx.signature = hex::encode(owner.sign(&bytes).to_bytes());
                    &operator
                }
            };
            let signatures = &mut tx.vault.as_mut().unwrap().signatures;
            signatures.push(hex::encode(signer.try_sign(&bytes, context).unwrap()));
            match action {
                Action::Request => signatures.push(hex::encode(
                    approver.try_sign(&bytes, context, true).unwrap(),
                )),
                Action::Replace { .. } => signatures.push(hex::encode(
                    recovery_offline.try_sign(&bytes, context, true).unwrap(),
                )),
                _ => {}
            }
            tx
        };

        let mut app = AztecaApp::new(config()).unwrap();
        let dir = Cleanup(temp_dir());
        let commit = |app: &mut AztecaApp, height, txs: &[Transaction]| {
            assert!(app.process_proposal(height, txs));
            app.finalize_block(height, txs).unwrap();
            app.commit(&dir.0).unwrap();
        };
        let open = sign(
            Action::Open {
                policy: policy.clone(),
            },
            &sender,
            0,
            0,
        );
        app.check_tx(&open).unwrap();
        commit(&mut app, 1, &[open]);
        let old = transfer(1, 1);
        assert!(app.check_tx(&old).is_err());
        assert!(!app.process_proposal(2, &[old]));
        let payment = sign(Action::Pay, &beneficiary, 12, 1);
        let split = sign(Action::Pay, &beneficiary, 9, 2);
        let unlisted = sign(Action::Pay, &other_address, 1, 1);
        let mut modified = payment.clone();
        modified.amount = 11;
        assert!(app.check_tx(&modified).is_err());
        assert!(app.check_tx(&unlisted).is_err());
        app.check_tx(&payment).unwrap();
        assert!(app.check_tx(&split).is_err());
        assert!(!app.process_proposal(2, &[payment.clone(), split]));
        commit(&mut app, 2, &[payment]);

        let request = sign(Action::Request, &other_address, 100, 2);
        let mut missing_approval = request.clone();
        missing_approval.vault.as_mut().unwrap().signatures.pop();
        assert!(app.check_tx(&missing_approval).is_err());
        commit(&mut app, 3, &[request]);
        let release = sign(Action::Release { request_nonce: 2 }, &other_address, 100, 3);
        assert!(!app.process_proposal(4, &[release.clone()]));
        let freeze = sign(Action::Freeze, &sender, 0, 0);
        commit(&mut app, 4, &[freeze.clone()]);
        assert!(!app.process_proposal(5, &[freeze]));
        assert!(!app.process_proposal(5, &[release]));
        let replace = sign(Action::Replace { policy }, &sender, 0, 1);
        commit(&mut app, 5, &[replace]);
        let over_budget = sign(Action::Pay, &beneficiary, 9, 3);
        assert!(app.check_tx(&over_budget).is_err());
        commit(
            &mut app,
            6,
            &[sign(Action::Request, &other_address, 100, 3)],
        );
        commit(&mut app, 7, &[]);
        let mature = sign(Action::Release { request_nonce: 3 }, &other_address, 100, 4);
        let veto_now = sign(Action::Freeze, &sender, 0, 2);
        let both = [mature.clone(), veto_now.clone()];
        let mut validator = AztecaApp::load(config(), &dir.0).unwrap();
        validator.chain.config.vault_veto_priority_height = Some(9);
        assert!(validator.process_proposal(8, &both));
        validator.chain.config.vault_veto_priority_height = Some(8);
        assert!(validator.process_proposal(8, std::slice::from_ref(&mature)));
        assert!(!validator.process_proposal(8, &both));
        assert!(validator.finalize_block(8, &both).is_err());
        assert!(!validator.process_proposal(8, &[veto_now.clone(), mature.clone()]));
        let veto_only = vec![veto_now.clone()];
        assert_eq!(validator.prepare_proposal(&both, usize::MAX), veto_only);
        validator.check_tx(&mature).unwrap();
        let mut bad = veto_now.clone();
        bad.vault.as_mut().unwrap().signatures.clear();
        assert!(validator.check_tx(&bad).is_err());
        assert_eq!(
            validator.prepare_proposal(&[], usize::MAX),
            vec![mature.clone()]
        );
        validator.check_tx(&veto_now).unwrap();
        assert!(validator.check_tx(&mature).is_err());
        assert_eq!(validator.prepare_proposal(&[], usize::MAX), veto_only);
        commit(
            &mut app,
            8,
            &[sign(
                Action::Release { request_nonce: 3 },
                &other_address,
                100,
                4,
            )],
        );
        assert_eq!(app.balance(&sender), 288);
        assert_eq!(app.balance(&beneficiary), 12);
        assert_eq!(app.balance(&other_address), 100);
        let restored = AztecaApp::load(config(), &dir.0).unwrap();
        assert_eq!(
            restored.info().last_block_app_hash,
            app.info().last_block_app_hash
        );
        assert_eq!(restored.vault(&sender), app.vault(&sender));
    }

    #[test]
    fn finalize_is_invisible_until_commit_and_identical_inputs_hash_identically() {
        let mut left = AztecaApp::new(config()).unwrap();
        let mut right = AztecaApp::new(config()).unwrap();
        let txs = vec![transfer(0, 75)];
        assert!(left.process_proposal(1, &txs));
        let result_left = left.finalize_block(1, &txs).unwrap();
        let result_right = right.finalize_block(1, &txs).unwrap();
        assert_eq!(result_left, result_right);
        assert_eq!(left.info().last_block_height, 0);
        assert_eq!(left.balance(&address(&keys().0)), 400);
    }

    #[test]
    fn invalid_or_wrong_height_proposal_does_not_change_committed_state() {
        let app = AztecaApp::new(config()).unwrap();
        let before = app.info();
        assert!(!app.process_proposal(2, &[transfer(0, 50)]));
        assert!(!app.process_proposal(1, &[transfer(0, 999)]));
        assert_eq!(app.info(), before);
    }

    #[test]
    fn init_chain_requires_the_exact_azt_genesis_configuration() {
        let app = AztecaApp::new(config()).unwrap();
        let configured = config();
        app.validate_init_chain(
            &configured.chain_id,
            &serde_json::to_vec(&configured).unwrap(),
        )
        .unwrap();

        let mut different_allocations = configured.clone();
        let owner = address(&keys().0);
        different_allocations.initial_allocations.insert(owner, 399);
        assert!(matches!(
            app.validate_init_chain(
                &different_allocations.chain_id,
                &serde_json::to_vec(&different_allocations).unwrap()
            ),
            Err(AppError::GenesisConfigMismatch)
        ));
    }

    #[test]
    fn init_chain_rejects_wrong_chain_id_and_malformed_app_state() {
        let app = AztecaApp::new(config()).unwrap();
        let configured = config();
        let bytes = serde_json::to_vec(&configured).unwrap();
        assert!(matches!(
            app.validate_init_chain("other-chain", &bytes),
            Err(AppError::WrongChain)
        ));
        assert!(matches!(
            app.validate_init_chain(&configured.chain_id, b"not-json"),
            Err(AppError::InvalidGenesisConfig)
        ));
    }

    #[test]
    fn commit_persists_and_load_recovers_same_height_hash_and_ledger() {
        let dir = temp_dir();
        let _cleanup = Cleanup(dir.clone());
        let (owner, _, recipient) = keys();
        let mut app = AztecaApp::new(config()).unwrap();
        let txs = [Transaction::sign_for_chain(
            "abci-spike-test",
            &owner,
            &recipient.verifying_key(),
            123,
            0,
        )
        .unwrap()];
        let finalized = app.finalize_block(1, &txs).unwrap();
        let committed = app.commit(&dir).unwrap();
        assert_eq!(committed.last_block_height, 1);
        assert_eq!(committed.last_block_app_hash, finalized.app_hash);
        let recovered = AztecaApp::load(config(), &dir).unwrap();
        assert_eq!(recovered.info(), committed);
        assert_eq!(recovered.balance(&address(&recipient)), 123);
        assert_eq!(recovered.next_nonce(&address(&owner)), 1);
    }

    #[test]
    fn prepare_proposal_is_stable_and_respects_byte_budget() {
        let app = AztecaApp::new(config()).unwrap();
        let txs = [transfer(0, 1), transfer(0, 2)];
        let selected = app.prepare_proposal(&txs, 16 * 1024);
        assert_eq!(selected, vec![txs[0].clone()]);
        let zero = app.prepare_proposal(&txs, 1);
        assert!(zero.is_empty());
    }

    #[test]
    fn prepare_proposal_uses_application_pool_when_comet_app_mempool_passes_empty_list() {
        let mut app = AztecaApp::new(config()).unwrap();
        let tx = transfer(0, 31);
        app.check_tx(&tx).unwrap();
        assert_eq!(app.prepare_proposal(&[], 16 * 1024), vec![tx]);
    }

    #[test]
    fn check_tx_supports_pending_nonce_sequence_without_mutating_committed_state() {
        let (owner, _, recipient) = keys();
        let mut app = AztecaApp::new(config()).unwrap();
        let first = Transaction::sign_for_chain(
            "abci-spike-test",
            &owner,
            &recipient.verifying_key(),
            50,
            0,
        )
        .unwrap();
        let second = Transaction::sign_for_chain(
            "abci-spike-test",
            &owner,
            &recipient.verifying_key(),
            75,
            1,
        )
        .unwrap();
        app.check_tx(&first).unwrap();
        app.check_tx(&first).unwrap(); // idempotent CheckTx recheck
        app.check_tx(&second).unwrap();
        assert_eq!(app.info().last_block_height, 0);
        assert_eq!(app.balance(&address(&owner)), 400);
        assert_eq!(app.next_nonce(&address(&owner)), 0);
    }

    #[test]
    fn admission_limits_bound_pending_transaction_count_and_bytes() {
        let limits = AdmissionLimits {
            transactions: 1,
            bytes: 4096,
            transaction_bytes: 4096,
        };
        let mut app = AztecaApp::new_with_admission_limits(config(), limits).unwrap();
        let first = transfer(0, 10);
        let second = transfer(1, 10);
        app.check_tx(&first).unwrap();
        app.check_tx(&first).unwrap(); // idempotent recheck remains allowed at capacity
        assert!(matches!(
            app.check_tx(&second),
            Err(AppError::AdmissionLimit)
        ));

        let byte_limited = AdmissionLimits {
            transactions: 10,
            bytes: 64,
            transaction_bytes: 64,
        };
        let mut byte_app = AztecaApp::new_with_admission_limits(config(), byte_limited).unwrap();
        assert!(matches!(
            byte_app.check_tx(&first),
            Err(AppError::AdmissionLimit)
        ));
    }

    #[test]
    fn failed_persist_before_rename_keeps_old_state_and_retry_recovers() {
        let dir = temp_dir();
        let _cleanup = Cleanup(dir.clone());
        let (owner, _, recipient) = keys();
        let mut app = AztecaApp::new(config()).unwrap();
        let tx = Transaction::sign_for_chain(
            "abci-spike-test",
            &owner,
            &recipient.verifying_key(),
            123,
            0,
        )
        .unwrap();
        let finalized = app.finalize_block(1, &[tx]).unwrap();
        let failed = app.commit_with_persist_hook(&dir, |point| {
            if point == PersistPoint::TempFileSynced {
                Err(io::Error::other("injected interruption before rename"))
            } else {
                Ok(())
            }
        });
        assert!(failed.is_err());
        assert_eq!(app.info().last_block_height, 0);
        assert_eq!(
            AztecaApp::load(config(), &dir)
                .unwrap()
                .info()
                .last_block_height,
            0
        );
        assert!(fs::read_dir(&dir).unwrap().any(|entry| entry
            .unwrap()
            .path()
            .extension()
            .is_some_and(|ext| ext == "tmp")));

        let committed = app.commit(&dir).unwrap();
        let recovered = AztecaApp::load(config(), &dir).unwrap();
        assert_eq!(committed.last_block_app_hash, finalized.app_hash);
        assert_eq!(recovered.info(), committed);
        assert_eq!(recovered.balance(&address(&recipient)), 123);
    }

    #[test]
    fn abrupt_stop_after_snapshot_rename_recovers_committed_state() {
        let dir = temp_dir();
        let _cleanup = Cleanup(dir.clone());
        let (owner, _, recipient) = keys();
        let mut app = AztecaApp::new(config()).unwrap();
        let tx = Transaction::sign_for_chain(
            "abci-spike-test",
            &owner,
            &recipient.verifying_key(),
            77,
            0,
        )
        .unwrap();
        let finalized = app.finalize_block(1, &[tx]).unwrap();
        let simulated_process_crash =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = app.commit_with_persist_hook(&dir, |point| {
                    if point == PersistPoint::SnapshotRenamed {
                        panic!("injected process stop after durable snapshot rename");
                    }
                    Ok(())
                });
            }));
        assert!(simulated_process_crash.is_err());
        drop(app);

        let recovered = AztecaApp::load(config(), &dir).unwrap();
        assert_eq!(recovered.info().last_block_height, 1);
        assert_eq!(recovered.info().last_block_app_hash, finalized.app_hash);
        assert_eq!(recovered.balance(&address(&recipient)), 77);
        assert_eq!(recovered.next_nonce(&address(&owner)), 1);
    }

    #[test]
    fn prepared_decided_committed_and_recovered_state_match() {
        let dir_left = temp_dir();
        let dir_right = temp_dir();
        let _cleanup_left = Cleanup(dir_left.clone());
        let _cleanup_right = Cleanup(dir_right.clone());
        let (owner, _, recipient) = keys();
        let tx = Transaction::sign_for_chain(
            "abci-spike-test",
            &owner,
            &recipient.verifying_key(),
            99,
            0,
        )
        .unwrap();
        let mut left = AztecaApp::new(config()).unwrap();
        let mut right = AztecaApp::new(config()).unwrap();
        left.check_tx(&tx).unwrap();
        let prepared = left.prepare_proposal(&[], 32 * 1024);
        assert_eq!(prepared, vec![tx.clone()]);
        assert!(left.process_proposal(1, &prepared));
        assert!(right.process_proposal(1, &prepared));
        let finalized_left = left.finalize_block(1, &prepared).unwrap();
        let finalized_right = right.finalize_block(1, &prepared).unwrap();
        assert_eq!(finalized_left, finalized_right);
        let committed_left = left.commit(&dir_left).unwrap();
        let committed_right = right.commit(&dir_right).unwrap();
        assert_eq!(committed_left, committed_right);
        let recovered_left = AztecaApp::load(config(), &dir_left).unwrap();
        let recovered_right = AztecaApp::load(config(), &dir_right).unwrap();
        assert_eq!(recovered_left.info(), recovered_right.info());
        assert_eq!(
            recovered_left.info().last_block_app_hash,
            finalized_left.app_hash
        );
        assert_eq!(recovered_left.balance(&address(&recipient)), 99);
    }

    #[test]
    fn recovery_refuses_conflicting_snapshots_at_same_height() {
        let dir = temp_dir();
        let _cleanup = Cleanup(dir.clone());
        let (owner, _, recipient) = keys();
        let tx_one = Transaction::sign_for_chain(
            "abci-spike-test",
            &owner,
            &recipient.verifying_key(),
            25,
            0,
        )
        .unwrap();
        let tx_two = Transaction::sign_for_chain(
            "abci-spike-test",
            &owner,
            &recipient.verifying_key(),
            30,
            0,
        )
        .unwrap();
        let mut one = AztecaApp::new(config()).unwrap();
        one.finalize_block(1, &[tx_one]).unwrap();
        one.commit(&dir).unwrap();
        let mut two = AztecaApp::new(config()).unwrap();
        two.finalize_block(1, &[tx_two]).unwrap();
        two.commit(&dir).unwrap();
        assert!(matches!(
            AztecaApp::load(config(), &dir),
            Err(AppError::ConflictingSnapshots)
        ));
    }

    #[test]
    fn recovery_rejects_corrupted_snapshot_contents() {
        let dir = temp_dir();
        let _cleanup = Cleanup(dir.clone());
        let (owner, _, recipient) = keys();
        let tx = Transaction::sign_for_chain(
            "abci-spike-test",
            &owner,
            &recipient.verifying_key(),
            25,
            0,
        )
        .unwrap();
        let mut app = AztecaApp::new(config()).unwrap();
        app.finalize_block(1, &[tx]).unwrap();
        app.commit(&dir).unwrap();
        let snapshot = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        fs::write(snapshot, b"{}").unwrap();
        assert!(AztecaApp::load(config(), &dir).is_err());
    }
}
