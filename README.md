# Comunidad de Azteca Coin

<img src="imagenes/azteca-coin.png" alt="Logotipo dorado de Azteca Coin (AZT)" width="320">

Este espacio reúne preguntas, propuestas editoriales y documentación pública en español sobre Azteca Coin, un proyecto de criptomoneda en fase de pruebas.

El [núcleo blockchain en Rust](nucleo/) incluye las reglas de ejecución, el adaptador de consenso y las instrucciones para compilar y arrancar cuatro validadores locales. La red principal sigue en preparación.

- [Glosario](GLOSARIO.md) para entender la bitácora del proyecto.
- [Bóveda poscuántica](BOVEDA.md) para conocer cómo funciona el veto y consultar los resultados de laboratorio.
- [Guía de contribución](CONTRIBUTING.md) para proponer aclaraciones o corregir textos.
- [Acuerdos de convivencia](CONVIVENCIA.md) para participar en las conversaciones.

Sitio oficial del proyecto: [criptoaztecacoin.com](https://www.criptoaztecacoin.com/).

## Pruebas de RC2

El [informe de RC2](nucleo/RC2-ensayo/) incluye 22 bloques para el explorador y los resultados de recuperación, consenso entre dos equipos y 500 pagos en 100 lotes. También se ensayó por separado la [tesorería con dos firmas de tres](BOVEDA.md#tesorería-con-dos-firmas-de-tres). Las redes usaron fondos ficticios. La red principal aún no está activa.

## Estado documentado

El 21 de noviembre de 2026 se verificó el consenso de cuatro validadores repartidos entre dos entornos Linux en red local. Los nodos coincidieron en el bloque y el estado de la aplicación a la altura 3. El bloque observado reunió tres votos. Esta prueba cubre un escenario de laboratorio.

Actualización del 4 de diciembre de 2026:

- Los nodos de ensayo cobran comisiones en AZT. La cartera muestra destinos, importe, comisión y total antes de firmar. Los lotes con cinco o más destinos distintos reciben un descuento del 30 % sobre la suma de comisiones individuales. Con referencia en pesos, la tarifa es del 0.01 % por destino, con mínimo de 0.10 MXN y máximo de 5 MXN antes del descuento. La tesorería recibe el 50 % del gas cobrado y los firmantes del bloque comparten el otro 50 % según su poder de voto. Cuatro validadores comprobaron los saldos en modo de arranque y con una referencia fija de laboratorio.
- El diseño monetario contempla un máximo de 101 millones de AZT, con un millón para el fundador y un millón para tesorería en el génesis previsto. El candidato de ensayo [abona recompensas](nucleo/azteca-coin/src/emission.rs) según los votos del bloque anterior. En [dos ensayos con caída y reinicio](nucleo/evidencia/) los cuatro nodos coincidieron en los saldos y el suministro. El [simulador](nucleo/azteca-coin/examples/simular_emision.rs) permite consultar el calendario por separado.
- El [mercado local de ensayo](nucleo/mercado_ensayo.py) cruza ofertas de compra y venta con saldos ficticios. La cartera puede mostrar el último cruce AZT/MXN y una conversión indicativa a AZT/USDT cuando hay datos recientes. La liquidación en pesos reales y la referencia de precios de producción siguen pendientes.


## Actualización del 11 de diciembre de 2026

- El núcleo Rust incluye una ruta experimental de transacciones ML-DSA-44 para pagos, lotes y patrocinio de gas. Sigue siendo opcional; no está conectada a una cartera Android ni activada en un génesis de mainnet.
- En una testnet nueva y aislada de cuatro validadores con CometBFT 0.40.1, una transferencia ML-DSA-44 se confirmó con el mismo hash y bytes enviados, y se recuperó después de reiniciar los nodos. El ensayo encontró y corrigió una reserialización del adaptador que podía alterar el hash. Consulta el [informe](nucleo/evidencia/VALIDACION-COMETBFT-0401-ML-DSA-20261211.md). Fue una sola VM con fondos de prueba y un binario de CometBFT compilado localmente; no prueba firmas de consenso ML-DSA-65, actualización desde RC3 ni operación entre hosts independientes.
- CometBFT 0.40.1 continúa como candidata para ensayos, no como versión elegida para mainnet. La cartera Android, el génesis de producción y la auditoría independiente siguen pendientes.
- El [análisis ABCI/consenso](nucleo/ANALISIS-BRECHA-CONSENSO-ABCI.md) y el [diagnóstico Android del Redmi Note 14](nucleo/azteca-keystore-probe/RESULTADO-PRUEBA-REDMI-NOTE-14.md) registran los límites actuales. En ese teléfono no se generó ninguna llave ni firma.
