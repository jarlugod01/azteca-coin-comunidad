use azteca_coin::vault::VERSION;
use azteca_coin::Transaction;
use ed25519_dalek::{Signer as _, SigningKey};
use fips204::{
    ml_dsa_44,
    traits::{KeyGen, SerDes as _, Signer as _},
};
use fips205::{
    slh_dsa_sha2_128s,
    traits::{SerDes as _, Signer as _},
};
use std::{env, error::Error, fs, io::Write, path::Path};

const CONTEXT: &[u8] = b"AZT vault v1";

fn keygen(algorithm: &str, output: &Path) -> Result<(), Box<dyn Error>> {
    let (public, secret) = match algorithm {
        "ed25519" => {
            let key = SigningKey::from_bytes(&rand::random());
            (
                hex::encode(key.verifying_key().as_bytes()),
                hex::encode(key.to_bytes()),
            )
        }
        "ml-dsa" => {
            let (pk, sk) = ml_dsa_44::KG::try_keygen()?;
            (hex::encode(pk.into_bytes()), hex::encode(sk.into_bytes()))
        }
        "mldsa44" => {
            let (pk, sk) = ml_dsa_44::KG::try_keygen()?;
            let public_hex = hex::encode(pk.into_bytes());
            (azteca_coin::ml_dsa_44_address_from_public_key_hex(&public_hex)?, hex::encode(sk.into_bytes()))
        }
        "slh-dsa" => {
            let (pk, sk) = slh_dsa_sha2_128s::try_keygen()?;
            (hex::encode(pk.into_bytes()), hex::encode(sk.into_bytes()))
        }
        _ => return Err("algoritmo desconocido".into()),
    };
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(output)?;
    file.write_all(secret.as_bytes())?;
    println!("{public}");
    Ok(())
}

fn sign(algorithm: &str, key: &Path, input: &Path) -> Result<(), Box<dyn Error>> {
    let mut tx: Transaction = serde_json::from_slice(&fs::read(input)?)?;
    if let Some(fee) = &tx.fee {
        eprintln!("Red {} | destino {} | importe: {} unidades AZT | gas: {} | reserva: {} | pagador: {}",
            tx.chain_id, tx.recipient, tx.amount, fee.charge, fee.reserve, fee.payer.as_deref().unwrap_or("reserva del retiro"));
    }
    if matches!(algorithm, "mldsa44" | "gas-mldsa44") {
        let private = hex::decode(fs::read_to_string(key)?.trim())?;
        let sk = ml_dsa_44::PrivateKey::try_from_bytes(private.try_into().map_err(|_| "longitud de clave ML-DSA-44 incorrecta")?)?;
        let public_hex = hex::encode(sk.get_public_key().into_bytes());
        let address = azteca_coin::ml_dsa_44_address_from_public_key_hex(&public_hex)?;
        if algorithm == "gas-mldsa44" {
            let payload = azteca_coin::fees::sponsor_payload(&tx)?;
            let fee = tx.fee.as_mut().ok_or("falta comisión")?;
            if fee.payer.as_ref() != Some(&address) || !fee.signature.is_empty() {
                return Err("pagador ML-DSA-44 incorrecto o autorización duplicada".into());
            }
            fee.signature = hex::encode(sk.try_sign(&payload, &[])?);
        } else {
            if tx.version != azteca_coin::ML_DSA_44_TRANSACTION_VERSION
                || tx.sender != address || !tx.signature.is_empty() {
                return Err("se esperaba una transacción ML-DSA-44 sin firmar del titular".into());
            }
            tx.signature = hex::encode(sk.try_sign(&tx.signing_payload()?, &[])?);
        }
        print!("{}", serde_json::to_string(&tx)?);
        return Ok(());
    }
    if algorithm == "gas" || (algorithm == "ed25519" && matches!(tx.version.as_str(), azteca_coin::CHAIN_ID_PROTOCOL_VERSION | azteca_coin::BATCH_VERSION)) {
        let secret = hex::decode(fs::read_to_string(key)?.trim())?;
        let sk = SigningKey::from_bytes(&secret.try_into().map_err(|_| "longitud de clave incorrecta")?);
        let address = hex::encode(sk.verifying_key().as_bytes());
        if algorithm == "gas" {
            let payload = azteca_coin::fees::sponsor_payload(&tx)?;
            let fee = tx.fee.as_mut().ok_or("falta comisión")?;
            if fee.payer.as_ref() != Some(&address) || !fee.signature.is_empty() {
                return Err("pagador incorrecto o autorización duplicada".into());
            }
            fee.signature = hex::encode(sk.sign(&payload).to_bytes());
        } else {
            if tx.sender != address || !tx.signature.is_empty() { return Err("titular incorrecto".into()); }
            tx.signature = hex::encode(sk.sign(&tx.signing_payload()?).to_bytes());
        }
        print!("{}", serde_json::to_string(&tx)?);
        return Ok(());
    }
    if tx.version != VERSION {
        return Err("se esperaba una transacción azt-vault-1".into());
    }
    let payload = tx.signing_payload()?;
    let private = hex::decode(fs::read_to_string(key)?.trim())?;
    let bad_length = |_| "longitud incorrecta de clave privada";
    let auth = tx.vault.as_mut().ok_or("falta vault")?;
    let treasury_count = match &auth.action {
        azteca_coin::vault::Action::TreasuryPay { epoch, signers } => {
            eprintln!("Tesorería: pago, época {epoch}, dispositivos {signers:?}");
            2
        }
        azteca_coin::vault::Action::TreasuryRotate { epoch, signers, slot, new_key } => {
            use sha2::{Digest, Sha256};
            eprintln!("Tesorería: relevo, época {epoch}, dispositivos {signers:?}, posición {slot}, SHA256 de clave hex {}",hex::encode(Sha256::digest(new_key.as_bytes())));
            3
        }
        _ => 0,
    };
    match algorithm {
        "treasury" if auth.signatures.len() < treasury_count => {
            let sk = ml_dsa_44::PrivateKey::try_from_bytes(private.try_into().map_err(bad_length)?)?;
            auth.signatures.push(hex::encode(sk.try_sign(&payload, azteca_coin::treasury::CONTEXT)?));
        }
        "ed25519" if tx.signature.is_empty() => {
            let sk = SigningKey::from_bytes(&private.try_into().map_err(bad_length)?);
            tx.signature = hex::encode(sk.sign(&payload).to_bytes());
        }
        "ml-dsa" if auth.signatures.is_empty() => {
            let sk =
                ml_dsa_44::PrivateKey::try_from_bytes(private.try_into().map_err(bad_length)?)?;
            auth.signatures
                .push(hex::encode(sk.try_sign(&payload, CONTEXT)?));
        }
        "slh-dsa" if auth.signatures.len() == 1 => {
            let sk = slh_dsa_sha2_128s::PrivateKey::try_from_bytes(
                private.try_into().map_err(bad_length)?,
            )?;
            auth.signatures
                .push(hex::encode(sk.try_sign(&payload, CONTEXT, true)?));
        }
        _ => {
            return Err(
                "algoritmo desconocido, firma duplicada o falta la firma ML-DSA previa".into(),
            )
        }
    }
    print!("{}", serde_json::to_string(&tx)?);
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, base, price, input] if cmd == "quote-azt" => {
            let tx: Transaction = serde_json::from_slice(&fs::read(input)?)?;
            if !azteca_coin::supports_chain_bound_fees(&tx.version) {
                return Err("Se requiere una transferencia directa".into());
            }
            let rates = azteca_coin::fees::NativeFees {
                mxn_cents_per_azt: if price == "arranque" { None } else { Some(price.parse()?) },
            };
            println!("{}", rates.charge(&tx, base.parse()?)?);
            Ok(())
        }
        [cmd, algorithm, key] if cmd == "keygen" => keygen(algorithm, Path::new(key)),
        [cmd, algorithm, key, input] if cmd == "sign" => {
            sign(algorithm, Path::new(key), Path::new(input))
        }
        _ => Err("Uso de laboratorio solamente: vault_sign keygen <ed25519|ml-dsa|mldsa44|slh-dsa> <archivo-clave> | vault_sign sign <ed25519|gas|mldsa44|gas-mldsa44|treasury|ml-dsa|slh-dsa> <archivo-clave> <orden.json>".into()),
    }
}
