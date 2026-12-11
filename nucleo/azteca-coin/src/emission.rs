//! AZT schedule and opt-in commit rewards, in the smallest AZT units.
use crate::Amount;

const UNIT: Amount = 100_000_000;
pub const SUPPLY_CAP: Amount = 101_000_000 * UNIT;
pub const FOUNDER_ALLOCATION: Amount = 1_000_000 * UNIT;
pub const TREASURY_ALLOCATION: Amount = 1_000_000 * UNIT;
pub const GENESIS_SUPPLY: Amount = FOUNDER_ALLOCATION + TREASURY_ALLOCATION;
const REWARD_POOL: Amount = SUPPLY_CAP - GENESIS_SUPPLY;

// Simulation assumption: ten seconds per block and a 365-day year.
pub const BLOCKS_PER_PERIOD: u64 = 262_800;
const PERIODS_PER_HALVING: usize = 192;
const SCALE: u128 = 1_000_000_000_000_000_000;
// round(10^18 * 2^(-1/192)). Reset the fraction at each full halving.
const RETENTION: u128 = 996_396_367_160_814_629;

const fn fractions() -> [u128; PERIODS_PER_HALVING] {
    let mut result = [SCALE; PERIODS_PER_HALVING];
    let mut i = 1;
    while i < PERIODS_PER_HALVING {
        result[i] = result[i - 1] * RETENTION / SCALE;
        i += 1;
    }
    result
}

const FRACTIONS: [u128; PERIODS_PER_HALVING] = fractions();

fn remaining_at_period(period: u64) -> Amount {
    let era = period / PERIODS_PER_HALVING as u64;
    if era >= u64::BITS as u64 {
        return 0;
    }
    let index = (period % PERIODS_PER_HALVING as u64) as usize;
    ((REWARD_POOL as u128 * FRACTIONS[index] / SCALE) >> era) as Amount
}

/// Supply after exactly `blocks` rewarded blocks, including genesis allocations.
/// Interpolating cumulative supply distributes indivisible units without losing dust.
pub fn scheduled_supply(blocks: u64) -> Amount {
    let period = blocks / BLOCKS_PER_PERIOD;
    let offset = blocks % BLOCKS_PER_PERIOD;
    let remaining = remaining_at_period(period);
    let budget = remaining - remaining_at_period(period + 1);
    let earned = budget as u128 * offset as u128 / BLOCKS_PER_PERIOD as u128;
    SUPPLY_CAP - remaining + earned as Amount
}

pub fn block_reward(height: u64) -> Amount {
    if height == 0 {
        return 0;
    }
    scheduled_supply(height) - scheduled_supply(height - 1)
}

/// Votes come from the consensus engine's decided commit for the previous block.
pub type CommitVote = (String, u64, bool);

impl crate::Ledger {
    pub fn credit_commit(&mut self, config: &crate::ChainConfig, voted_height: u64, votes: &[CommitVote], previous_fees: Amount)
        -> Result<(), crate::ChainError>
    {
        use crate::ChainError::InvalidReward;
        use std::collections::{BTreeMap, BTreeSet};
        if config.reward_accounts.is_empty() { return Ok(()); }
        if voted_height == 0 {
            return if votes.is_empty() && self.total_supply == GENESIS_SUPPLY { Ok(()) } else { Err(InvalidReward) };
        }
        if self.total_supply != scheduled_supply(voted_height - 1) || votes.len() != config.reward_accounts.len() {
            return Err(InvalidReward);
        }
        let mut seen = BTreeSet::new();
        let mut signed = Vec::new();
        let mut total_power = 0u128;
        let mut signed_power = 0u128;
        for (address, power, committed) in votes {
            let account = config.reward_accounts.get(address).ok_or(InvalidReward)?;
            if *power == 0 || *power > i64::MAX as u64 || !seen.insert(address) { return Err(InvalidReward); }
            let weight = u128::from(*power);
            total_power += weight;
            if *committed {
                signed.push((address, account, weight));
                signed_power += weight;
            }
        }
        if signed_power * 3 <= total_power * 2 { return Err(InvalidReward); }
        let reward = block_reward(voted_height);
        let mut updates = BTreeMap::new();
        let mut pools = vec![reward];
        let mut next_gas = None;
        if let Some(treasury) = &config.fee_treasury {
            let gas = self.gas.as_ref().ok_or(InvalidReward)?;
            let outstanding = gas.collected.checked_sub(previous_fees).ok_or(InvalidReward)?;
            let odd = previous_fees % 2 == 1;
            let validator_share = previous_fees / 2 + u64::from(odd && gas.validator_gets_next_odd);
            let treasury_share = previous_fees - validator_share;
            let balance = self.balance(treasury).checked_add(treasury_share).ok_or(InvalidReward)?;
            updates.insert(treasury.clone(), balance);
            pools.push(validator_share);
            next_gas = Some((outstanding, gas.validator_gets_next_odd ^ odd));
        }
        for pool in pools {
            if pool == 0 { continue; }
            let mut left = pool;
            let mut shares = Vec::new();
            for &(address, account, weight) in &signed {
                let product = u128::from(pool) * weight;
                let share = (product / signed_power) as u64;
                left -= share;
                shares.push((std::cmp::Reverse(product % signed_power), address, account, share));
            }
            shares.sort_unstable();
            for (index, (_, _, account, share)) in shares.into_iter().enumerate() {
                let balance = updates.entry(account.clone()).or_insert_with(|| self.balance(account));
                *balance = balance.checked_add(share + u64::from((index as u64) < left)).ok_or(InvalidReward)?;
            }
        }
        if let Some((outstanding, next_odd)) = next_gas {
            let gas = self.gas.as_mut().ok_or(InvalidReward)?;
            gas.collected = outstanding;
            gas.validator_gets_next_odd = next_odd;
        }
        self.balances.extend(updates);
        self.total_supply = scheduled_supply(voted_height);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_rewards_reject_duplicates_missing_quorum_and_repeat_payment() {
        use crate::{ChainConfig, ChainError, Ledger};
        use std::collections::{BTreeMap, BTreeSet};
        let mut config = ChainConfig::new(BTreeSet::new(), Some(SUPPLY_CAP), BTreeMap::new(), 1);
        let mut votes = Vec::new();
        for id in ["a", "b", "c"] {
            config.reward_accounts.insert(id.into(), id.into());
            votes.push((id.into(), 1, true));
        }
        let mut state = Ledger { total_supply: GENESIS_SUPPLY, ..Ledger::default() };
        let mut duplicate = votes.clone();
        duplicate[1] = duplicate[0].clone();
        assert_eq!(state.credit_commit(&config, 1, &duplicate, 0), Err(ChainError::InvalidReward));
        let mut insufficient = votes.clone();
        insufficient[0].2 = false;
        assert_eq!(state.credit_commit(&config, 1, &insufficient, 0), Err(ChainError::InvalidReward));
        assert!(state.balances.is_empty());
        let mut reversed = state.clone();
        state.credit_commit(&config, 1, &votes, 0).unwrap();
        votes.reverse();
        reversed.credit_commit(&config, 1, &votes, 0).unwrap();
        assert_eq!(state, reversed);
        assert_eq!(state.balances.values().sum::<u64>(), block_reward(1));
        assert_eq!(state.credit_commit(&config, 1, &votes, 0), Err(ChainError::InvalidReward));
        assert_eq!(state, reversed);
    }

    #[test]
    fn fees_wait_for_their_signers_and_only_rewards_increase_supply() {
        use crate::{fees, ChainConfig, Ledger};
        use std::collections::{BTreeMap, BTreeSet};
        let mut config = ChainConfig::new(BTreeSet::new(), Some(SUPPLY_CAP), BTreeMap::new(), 1);
        config.reward_accounts.insert("v".into(), "shared".into());
        config.fee_treasury = Some("shared".into());
        let mut ledger = Ledger { total_supply: GENESIS_SUPPLY, gas: Some(fees::State {
            balances: BTreeMap::new(), reserves: BTreeMap::new(), collected: 10, validator_gets_next_odd: false,
        }), ..Ledger::default() };
        let votes = vec![("v".into(), 1, true)];
        ledger.credit_commit(&config, 1, &votes, 4).unwrap();
        assert_eq!(ledger.balance("shared"), block_reward(1) + 4);
        assert_eq!(ledger.total_supply(), scheduled_supply(1));
        assert_eq!(ledger.gas.as_ref().unwrap().collected, 6);
        ledger.credit_commit(&config, 2, &votes, 6).unwrap();
        assert_eq!(ledger.gas.as_ref().unwrap().collected, 0);
        assert_eq!(ledger.balance("shared"), block_reward(1) + block_reward(2) + 10);
    }

    #[test]
    fn genesis_halvings_and_cap() {
        assert_eq!(block_reward(0), 0);
        assert_eq!(scheduled_supply(0), GENESIS_SUPPLY);
        let era = BLOCKS_PER_PERIOD * PERIODS_PER_HALVING as u64;
        for n in 0..64 {
            assert_eq!(scheduled_supply(era * n), SUPPLY_CAP - (REWARD_POOL >> n));
        }
        assert_eq!(scheduled_supply(u64::MAX), SUPPLY_CAP);
        assert_eq!(block_reward(u64::MAX), 0);
    }

    #[test]
    fn every_period_conserves_its_budget_until_exhaustion() {
        for period in 0..(64 * PERIODS_PER_HALVING as u64) {
            let start = period * BLOCKS_PER_PERIOD;
            let end = start + BLOCKS_PER_PERIOD;
            let budget = scheduled_supply(end) - scheduled_supply(start);
            let low = budget / BLOCKS_PER_PERIOD;
            for height in [start + 1, start + BLOCKS_PER_PERIOD / 2, end] {
                let reward = block_reward(height);
                assert!(reward == low || reward == low + 1);
            }
            if period != 0 {
                assert!(block_reward(start + 1) <= block_reward(start) + 1);
            }
        }
    }
}
