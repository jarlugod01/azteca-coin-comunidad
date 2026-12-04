# Núcleo blockchain de Azteca Coin en Rust

Este código permite ejecutar y verificar una red de laboratorio. [azteca-coin](azteca-coin/src/lib.rs) aplica las reglas de saldos, firmas, bóvedas, comisiones y lotes. El [adaptador ABCI](abci/spike/src/main.rs) usa esa biblioteca para validar propuestas, ejecutar bloques y guardar el estado. CometBFT conecta a los validadores y coordina el consenso. El ejecutable `azteca-coin` imprime información del prototipo; para correr un nodo se usa `azteca-abci-spike` junto con CometBFT.

## Compilar y probar

Desde esta carpeta, en Linux, con Cargo y Rust instalados:

```sh
cargo test --release --locked --manifest-path azteca-coin/Cargo.toml
cargo test --release --locked --manifest-path abci/spike/Cargo.toml
cargo build --release --locked --manifest-path abci/spike/Cargo.toml --bins --example vault_sign
```

## Ejecutar cuatro validadores locales

Se requiere Python 3.12 y el ejecutable `cometbft` versión 0.39.0 en el PATH. En una carpeta nueva, el preparador genera las cuatro identidades y un génesis de laboratorio. Desde esta carpeta:

```sh
python3 red.py preparar --local --salida ./red-local
```

En cuatro terminales, ejecuta el comando siguiente con `node0`, `node1`, `node2` y `node3`, respectivamente. La ruta del adaptador supone el directorio de compilación predeterminado de Cargo.

```sh
python3 red.py iniciar --nodo ./red-local/node0 --adaptador "$PWD/abci/spike/target/release/azteca-abci-spike"
```

Desde otra terminal, comprueba que los cuatro nodos ven el mismo bloque y el mismo estado:

```sh
python3 red.py verificar --red ./red-local/red.json
```

Para reproducir el ensayo de pagos y comisiones con cuentas efímeras, usa Python con el paquete `cryptography` 41 o posterior y ejecuta:

```sh
python3 ensayo_lotes.py --comet "$(command -v cometbft)" \
  --adapter "$PWD/abci/spike/target/release/azteca-abci-spike" \
  --firmador "$PWD/abci/spike/target/release/examples/vault_sign" --moneda azt
```

El ensayo usa una cotización fija ficticia. La opción `--moneda azt-arranque` prueba el cobro en AZT antes de disponer de una referencia de mercado. El firmador de ejemplo trabaja con claves locales de laboratorio. El directorio de vectores contiene una frase BIP-39 pública de prueba.
