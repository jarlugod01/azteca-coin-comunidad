# RC2 · Evidencias de laboratorio

Los informes proceden de redes distintas. Las claves públicas, los importes y la cotización de 10 MXN por AZT solo sirven para reproducir los ensayos.

| Prueba | Resultado observado |
| --- | --- |
| [Reinicio](reinicio-rc2.json) | Cuatro validadores y un observador conservaron el lote del bloque 5 y el reparto del bloque 6. |
| [Pérdida de quórum](quorum-rc2.json) | Dos validadores permanecieron en la altura 19 durante 25 segundos. Con el quórum recuperado se verificó el estado 21. |
| [Seguimiento](seguimiento.json) | Los cinco nodos coincidieron en el estado 214 publicado en el bloque 215. |
| [Observador de Mint](resultado-mint.json) | Sincronizó el historial desde el génesis y alcanzó el bloque 50 después del reinicio. |
| [Dos equipos](dos-equipos.json) | Dos validadores en Mint y dos en Ubuntu coincidieron en el pago y las comisiones. |
| [Carga breve](carga-rc2.json) | 100 remitentes, 100 lotes y 500 pagos en una máquina virtual. Los 15.602 segundos incluyen liquidación y no estiman la capacidad de producción. |

Cada uno de los cinco pagos del bloque 5 corresponde a 1,000 AZT de prueba. La tarifa sin descuento sumó 5 MXN. Tras aplicar el descuento del 30 %, se cobraron 0.35 AZT. La tesorería recibió 0.175 AZT y los firmantes compartieron otros 0.175 AZT. Cuando el total tiene un sobrante indivisible, se alterna la asignación empezando por la tesorería.

## Verificación local

Desde esta carpeta, con Node.js 22 o posterior, ejecuta `node comprobar.mjs`. El programa comprueba la huella del [génesis](genesis-ensayo-rc2.json), la continuidad declarada, las raíces de transacciones de 22 bloques, la firma del lote y la autorización del gas. También comprueba que modificar la comisión invalida la firma. Depende de las referencias guardadas y no verifica todas las firmas de consenso.

Para consultar el [explorador](explorador/) ejecuta `python3 -m http.server 8092 --bind 127.0.0.1 --directory explorador` y abre [la página local](http://127.0.0.1:8092/). Busca el bloque 5 para revisar el lote. Es un archivo estático de ensayo.

La [tesorería de dos firmas entre tres](../../BOVEDA.md#tesorería-con-dos-firmas-de-tres) se ensayó posteriormente en otra red. El génesis guardado aquí conserva la configuración original de RC2.
