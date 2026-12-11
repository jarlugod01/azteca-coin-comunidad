# Análisis de la brecha entre ABCI y mainnet

**Revisión de fuentes:** 8 de diciembre de 2026  
**Estado:** análisis documental del prototipo; no es una revisión de seguridad ni una certificación.

## Qué hay en el árbol actual

- `abci/spike` se identifica en sus propios comentarios como un prototipo ABCI 2.0 aislado. Su códec protobuf manual declara compatibilidad con el esquema ABCI de CometBFT 0.40.0; el paquete no depende de una biblioteca ABCI oficial ni integra el motor CometBFT.
- El proceso Rust abre un socket ABCI en `127.0.0.1:26658` de forma predeterminada, rechaza direcciones que no sean loopback, limita conexiones y serializa el acceso al estado de aplicación con un mutex. Recibe una configuración de cadena y una carpeta de datos por variables de entorno.
- La aplicación Rust maneja validación de transacciones, preparación y evaluación de propuestas, ejecución determinista del bloque, `FinalizeBlock`, `Commit`, consultas y cálculo del hash del estado. El motor externo es quien debe proponer y decidir bloques, formar quórum y firmar votos de consenso.
- El estado de aplicación se guarda como archivos JSON por altura. El archivo temporal se sincroniza y renombra antes de avanzar el estado en memoria; al recuperar, se verifica la configuración, el hash y la contabilidad de suministro.
- El protocolo de instantáneas ABCI no está implementado para sincronización: `ListSnapshots` devuelve vacío, `OfferSnapshot` rechaza, `LoadSnapshotChunk` devuelve vacío y `ApplySnapshotChunk` aborta. La carpeta conserva snapshots por altura y no se observa una política de poda o compactación.
- `Info` anuncia la cadena `azteca-abci-spike-v0.40.0`. No se encontró en ese paquete una configuración de producción que fije artefactos, parámetros de consenso, claves, conjunto inicial y política de actualizaciones.

## Investigación de versión y firmas de consenso

La página oficial de lanzamientos de CometBFT muestra `v0.40.1` como el parche publicado más reciente consultado el 8 de diciembre de 2026. El proyecto lo recomienda por correcciones importantes de seguridad, pero también lo marca como incompatible en estado; la corrección exige coordinar las versiones durante una actualización. La nota oficial de `v0.40.0` anuncia el tipo de llave de validador `mldsa65`. En el ecosistema Cosmos se documentan tamaños de 1,952 bytes para la llave pública y 3,309 bytes por firma, frente a 32 y 64 bytes de Ed25519; Azteca debe medir su efecto en commits, límites de bloque y tráfico antes de activarlo.

**Propuesta de trabajo:** evaluar `CometBFT v0.40.1` en una testnet nueva desechable y probar validadores ML-DSA-65 desde el génesis, manteniendo las firmas ML-DSA-44 de usuarios como una capa distinta. No es una selección para mainnet: antes hay que verificar generación y almacenamiento de claves de consenso, verificación de firmas por todos los nodos, compatibilidad con el decodificador ABCI Rust, límites de bloques y respaldos/recuperación. No mezclar 0.40.0 y 0.40.1 en la misma red de ensayo.

Fuentes consultadas: [lanzamientos oficiales de CometBFT](https://github.com/cometbft/cometbft/releases), [registro oficial de cambios](https://github.com/cometbft/cometbft/blob/main/CHANGELOG.md) y [guía de Cosmos SDK sobre llaves ML-DSA-65](https://github.com/cosmos/cosmos-sdk/blob/main/UPGRADING.md#ml-dsa-65-validator-consensus-keys). La guía del SDK aporta la advertencia operativa de tamaños y no significa que Azteca use Cosmos SDK.

## Brechas que impiden llamarlo integración de producción

1. **Compatibilidad del protocolo:** el parser y el codificador protobuf son hechos a mano. Falta comparar cada mensaje y respuesta usada contra la versión exacta del motor fijado y mantener vectores de interoperabilidad con ese binario.
2. **Ciclo de vida y recuperación:** falta cerrar el arranque conjunto del motor y la aplicación, el reinicio coordinado, backups, restauración, migraciones de estado y política de poda. La ausencia de snapshots ABCI dificulta que un nodo nuevo se sincronice sin reproducir toda la historia.
3. **Determinismo replicado:** falta demostrar en infraestructura independiente que nodos con la misma configuración calculan el mismo `app_hash` para propuestas, votos y entradas límite, también después de reinicios y actualizaciones.
4. **Seguridad de consenso:** faltan decisiones documentadas y revisadas para conjunto y altas/bajas de validadores, pesos, quórum, protección de claves de voto, tiempos de bloque, parámetros de evidencia, particiones y recuperación de una cadena detenida.
5. **Criptografía de consenso:** las transacciones ML-DSA del núcleo no cambian por sí solas las firmas de voto ni la identidad de los validadores del motor. La afirmación de poscuántica integral requiere una estrategia aparte para esa frontera.
6. **Operación y publicación:** el proceso solo acepta ABCI local; todavía hay que definir cómo se despliega cada nodo, se restringe su RPC público, se supervisan procesos y disco, se publica un release reproducible y se aplica una actualización compatible.

## Ruta de cierre propuesta

1. Elegir y congelar una versión concreta de CometBFT y su configuración de consenso para la testnet candidata.
2. Comparar la implementación ABCI con esa versión usando el esquema oficial y pruebas de interoperabilidad; reemplazar el códec manual si la revisión determina que reduce riesgo.
3. Especificar el formato de génesis, el gobierno del conjunto de validadores, firmas de consenso, política de actualizaciones y procedimiento de recuperación.
4. Diseñar instantáneas verificables, restauración y poda, preservando hashes reproducibles y un camino de sincronización para nodos nuevos.
5. Publicar una versión candidata reproducible y operar una testnet con nodos, administradores, redes y regiones independientes antes de auditoría formal.

No se eligió una versión de consenso para mainnet ni se cambió el protocolo en esta revisión. `v0.40.1` queda como candidata para una testnet nueva; cualquier decisión debe quedar anclada a un binario, configuración y revisión verificables, no a un nombre de versión escrito en el códec.

## Archivos revisados

- `azteca-coin/src/lib.rs`
- `azteca-coin/Cargo.toml`
- `abci/spike/src/main.rs`
- `abci/spike/src/lib.rs`
- `abci/spike/src/wire.rs`
- `abci/spike/Cargo.toml`

## Resultado posterior de la candidata CometBFT 0.40.1 (11 de diciembre de 2026)

En una red desechable con génesis nuevo (`azt-linux-prueba-088a9277ce`), cuatro validadores locales ejecutaron una transferencia `azteca-0.3-ml-dsa-44`. La transacción se incluyó en el bloque 42, su resultado de aplicación fue `0` y el SHA-256 de los bytes incluidos coincidió con el hash reportado al enviar. Los cuatro nodos mostraron remitente con 90,000,000 unidades y nonce 1, receptor con 10,000,000 unidades y nonce 0. Después de detener ordenadamente y reiniciar los cuatro procesos, se verificó la recuperación de esos saldos; la verificación de consenso reportó altura común 220 y tres votos, y una consulta posterior encontró a los cuatro en altura 256.

El ensayo anterior a esta corrección expuso un defecto real: después de decodificar la transacción, el adaptador serializaba de nuevo el objeto Rust y alteraba los bytes, por lo que el hash de CometBFT no coincidía con el enviado. La candidata ahora conserva los bytes originales durante `CheckTx`, `PrepareProposal` y el reingreso de transacciones aún pendientes tras `Commit`. La prueba unitaria `wire::tests::prepare_proposal_preserves_original_transaction_bytes` pasó en Linux y cubre la ruta de cola local y la lista de transacciones recibida para una propuesta.

El [registro de resultados](evidencia/resultado-ml-dsa-rawtx-cometbft-0401-20261211.json) y el [informe de la ejecución](evidencia/VALIDACION-COMETBFT-0401-ML-DSA-20261211.md) documentan esta prueba. Fue una sola VM Linux con claves y fondos de ensayo; no demuestra determinismo entre operadores o regiones independientes. El ejecutable CometBFT se compiló localmente desde la fuente de v0.40.1 con un ajuste local del texto de versión, no fue el binario oficial precompilado. No se probaron llaves de validador ML-DSA-65 ni migración desde el estado RC3; la versión sigue como candidata de laboratorio y no se fija para mainnet.
