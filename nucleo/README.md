# Núcleo blockchain de Azteca Coin en Rust

Este código permite ejecutar y verificar una red de laboratorio. [azteca-coin](azteca-coin/src/lib.rs) aplica las reglas de saldos, firmas, bóvedas, comisiones y lotes. El [adaptador ABCI](abci/spike/src/main.rs) usa esa biblioteca para validar propuestas, ejecutar bloques y guardar el estado. CometBFT conecta a los validadores y coordina el consenso. El ejecutable `azteca-coin` imprime información del prototipo; para correr un nodo se usa `azteca-abci-spike` junto con CometBFT.


## Estado experimental poscuántico y de consenso (11 de diciembre de 2026)

El núcleo Rust incluye el formato experimental `azteca-0.3-ml-dsa-44` para transferencias, lotes y patrocinio de gas. En una red de ensayo nueva de cuatro validadores se confirmó una transferencia ML-DSA-44 en CometBFT 0.40.1: la transacción llegó al bloque 42 con código de aplicación 0 y el hash coincidió con los bytes enviados. Tras detener y reiniciar los procesos, los cuatro nodos conservaron los saldos y el nonce; la verificación de consenso llegó a una altura común de 220 con tres votos. En una consulta posterior los cuatro nodos reportaron altura 256. El [informe de prueba](evidencia/VALIDACION-COMETBFT-0401-ML-DSA-20261211.md) y el [registro JSON](evidencia/resultado-ml-dsa-rawtx-cometbft-0401-20261211.json) guardan los detalles.

La prueba reveló que el adaptador ABCI volvía a serializar el JSON de la transacción durante `PrepareProposal`, lo que podía cambiar el hash. El cambio actual conserva los bytes originales desde `CheckTx` hasta la propuesta; una prueba de regresión cubre los bytes recibidos desde CometBFT y desde la cola local.

**Alcance:** fue una red local de laboratorio con fondos y claves efímeros, operada en una sola VM. El binario de CometBFT fue compilado localmente desde la fuente de la versión 0.40.1 y se ajustó su texto de versión; no es el binario oficial precompilado. No se probaron llaves de consenso ML-DSA-65, actualización de estado desde RC3, operación en hosts independientes ni cartera Android. El cambio no está auditado y no declara lista la mainnet. Consulta el [análisis de brecha ABCI/consenso](ANALISIS-BRECHA-CONSENSO-ABCI.md) y el [diagnóstico Android](azteca-keystore-probe/RESULTADO-PRUEBA-REDMI-NOTE-14.md).

## Compilar y probar

Desde esta carpeta, en Linux, con Cargo y Rust instalados:

```sh
cargo test --release --locked --manifest-path azteca-coin/Cargo.toml
cargo test --release --locked --manifest-path abci/spike/Cargo.toml
cargo build --release --locked --manifest-path abci/spike/Cargo.toml --bins --example vault_sign
```

## Reproducir las pruebas de RC2 y tesorería

Consulta las [evidencias y el explorador](RC2-ensayo/). Usa los binarios compilados arriba con Python 3.12, `cryptography` 41 o posterior y CometBFT 0.39.0 en el PATH. Ejecuta los ensayos en un directorio de trabajo de laboratorio desde esta carpeta. Se generan claves efímeras. El firmador de ejemplo guarda las claves de ensayo sin cifrar y no está preparado para dinero real.

```sh
python3 pruebas_genesis_rc2.py
python3 ensayo_recompensas.py --comet "$(command -v cometbft)" --adapter "$PWD/abci/spike/target/release/azteca-abci-spike" --reparto --output reparto-local.json
python3 carga_rc2.py
python3 ensayo_tesoreria.py
```

Las dos últimas pruebas aceptan las variables de entorno `COMETBFT`, `AZT_ADAPTER` y, para tesorería, `AZT_SIGNER`. Los informes locales se escriben en `carga-rc2.json` y `resultado-tesoreria.json`. El control de génesis comprueba estructura y huellas públicas. No certifica el control físico de dispositivos.

Las reglas de tarifas cambian la ejecución de los bloques. Para reproducir RC1 con sus reglas originales usa la revisión `44125b3`. No mezcles versiones de los validadores ni sustituyas el génesis de una red en marcha.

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

## Candidato de ensayo con recompensas

El [génesis del ensayo persistente](evidencia/genesis-ensayo-rc1.json) identifica la cadena `azt-linux-prueba-c2e49026db`. Su SHA-256 es `4e62379830b0c335366d186e20fa1217a308446f48517910c60ac0b58bf7e3a0`. Todos los saldos y claves públicas de ese génesis son de laboratorio. La recompensa de cada bloque se abona en el siguiente según el poder de voto de quienes lo firmaron. El gas se paga con AZT. RC1 conservaba las comisiones sin repartir. RC2 ensaya el reparto a partes iguales entre tesorería y firmantes.

Para repetir la prueba con una red nueva y claves efímeras:

```sh
python3 ensayo_recompensas.py --comet "$(command -v cometbft)" \
  --adapter "$PWD/abci/spike/target/release/azteca-abci-spike" --output resultado.json
```

En el ensayo persistente se gastó parte de una recompensa en el bloque 7 y se detuvieron los cuatro validadores a la altura 15. Al volver a arrancar se reconstruyeron los saldos esperados a partir de las firmas, el pago y la comisión. Un quinto nodo con identidad nueva sincronizó el historial y confirmó el pago con poder de voto cero. Los cinco procesos se probaron en una sola VM Ubuntu. [Registro de recuperación y sincronización](evidencia/reinicio-observador-rc1.json)

### Conectar un observador

El operador del ensayo debe facilitar un par alcanzable por una red autorizada. Los servicios de esta prueba escuchan en la interfaz local. Con una ruta al par, desde esta carpeta en Linux:

```sh
python3 observador.py --salida ./observador-local --par "$PAR_AZTECA"
python3 red.py iniciar --nodo ./observador-local \
  --adaptador "$PWD/abci/spike/target/release/azteca-abci-spike"
```

`PAR_AZTECA` tiene el formato `id-del-par@host:puerto`. El preparador verifica la huella del génesis y genera la identidad del observador en el equipo del operador. Su RPC local queda en `http://127.0.0.1:55221`. El ingreso de este nodo conserva el conjunto de cuatro validadores.
