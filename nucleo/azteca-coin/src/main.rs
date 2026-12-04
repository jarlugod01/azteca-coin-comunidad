use azteca_coin::{Blockchain, ChainConfig, DECIMALS, PROTOCOL_VERSION};

fn main() {
    println!("==================================");
    println!("       AZTECA COIN (AZT)");
    println!("==================================");
    println!("Protocol version: {PROTOCOL_VERSION}");
    println!("Smallest-unit decimals: {DECIMALS}");
    println!("Blockchain: Independent network");
    println!("Status: Development scaffold");
    println!();

    println!("Blockchain type: {}", std::any::type_name::<Blockchain>());
    println!(
        "Configuration type: {}",
        std::any::type_name::<ChainConfig>()
    );

    println!();
    println!("AZTECA COIN protocol initialized.");
    println!("This is not yet a production network.");
}
