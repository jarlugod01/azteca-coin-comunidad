# Validación experimental del adaptador ABCI

- **Fecha:** 11 de diciembre de 2026
- **Estado:** ensayo local; no es auditoría ni aprobación para mainnet.

## Entorno

- Cadena desechable: `azt-linux-prueba-088a9277ce`.
- Cuatro validadores en una sola VM Linux.
- CometBFT `0.40.1`, compilado localmente desde su fuente; el texto de versión se ajustó para identificar la compilación. No se usó el binario oficial precompilado.
- Adaptador ABCI Rust con el cambio de preservación de bytes.
- Génesis SHA-256: `da135a2b585f46b8385324cfd1f672528788b1ed5b579ec033a1fd6f391ba103`.
- Ambas llaves de usuario y los fondos fueron de ensayo; no hubo saldo ni clave de producción.

## Resultado

- Transferencia `azteca-0.3-ml-dsa-44` incluida en el bloque 42; código de aplicación `0`.
- Hash de transacción: `8EEBD8BDB31B3EAB180DCB8EF2067C442A01E54FF2BC5891B21C84DF7F4104A3`.
- Los bytes de la transacción en el bloque coincidieron exactamente con los enviados.
- En los cuatro nodos se observó el mismo estado: remitente `90,000,000` unidades, nonce `1`; receptor `10,000,000` unidades, nonce `0`.
- Después de apagar y reiniciar ordenadamente los cuatro procesos, se recuperaron los saldos y la transacción. La comprobación de consenso mostró altura común `220` y `3` votos; una consulta posterior encontró a los cuatro nodos en altura `256`.
- Prueba unitaria de regresión: `wire::tests::prepare_proposal_preserves_original_transaction_bytes` — `PASS` en Linux.

## Identificadores de compilación

- SHA-256 de CometBFT local: `f07adcb4b5bc081882d32ea2c56a17cdadeee72f2e3b2ef4b6c8a3f1735c2edd`.
- SHA-256 del adaptador ABCI: `ccc8437e02490553a9780e31d86e52337a6d7f2613f2850bfd772eff043ebd1e`.
- SHA-256 del registro JSON: `43c931e1c6da2845b7ddf044f1cec9792310c80d94bf7e62956fd581cc38a0c5`.

## Límites

La prueba usa un solo host y una cadena con génesis nuevo; no valida migración o compatibilidad del estado RC3. No prueba las firmas de consenso ML-DSA-65, hardware independiente, una cartera Android ni operación pública. El cambio reduce un defecto de interoperabilidad de bytes, pero no sustituye una revisión del códec ABCI manual, pruebas externas prolongadas ni una auditoría independiente. La mainnet permanece pendiente.
