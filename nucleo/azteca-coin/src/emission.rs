//! Proposed AZT schedule in smallest units. It does not credit any accounts.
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

#[cfg(test)]
mod tests {
    use super::*;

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
