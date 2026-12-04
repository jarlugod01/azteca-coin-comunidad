use azteca_coin::emission::{block_reward, scheduled_supply, BLOCKS_PER_PERIOD, GENESIS_SUPPLY, SUPPLY_CAP};

fn main() {
    let blocks_per_year = 12 * BLOCKS_PER_PERIOD;
    let mut accumulated = GENESIS_SUPPLY;
    println!("year,blocks,supply_units,remaining_units");
    println!("0,0,{accumulated},{}", SUPPLY_CAP - accumulated);
    for height in 1..=200 * blocks_per_year {
        let reward = block_reward(height);
        accumulated = accumulated.checked_add(reward).expect("supply overflow");
        assert!(accumulated <= SUPPLY_CAP);
        if height % blocks_per_year == 0 {
            assert_eq!(accumulated, scheduled_supply(height));
            println!("{},{height},{accumulated},{}", height / blocks_per_year, SUPPLY_CAP - accumulated);
        }
    }
}
