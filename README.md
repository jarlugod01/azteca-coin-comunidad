# Comunidad de Azteca Coin

<img src="imagenes/azteca-coin.png" alt="Logotipo dorado de Azteca Coin (AZT)" width="320">

Este espacio reúne preguntas, propuestas editoriales y documentación pública en español sobre Azteca Coin, un proyecto de criptomoneda en fase de pruebas.

El [núcleo blockchain en Rust](nucleo/) incluye las reglas de ejecución, el adaptador de consenso y las instrucciones para compilar y arrancar cuatro validadores locales. La red principal sigue en preparación.

- [Glosario](GLOSARIO.md) para entender la bitácora del proyecto.
- [Bóveda poscuántica](BOVEDA.md) para conocer cómo funciona el veto y consultar los resultados de laboratorio.
- [Guía de contribución](CONTRIBUTING.md) para proponer aclaraciones o corregir textos.
- [Acuerdos de convivencia](CONVIVENCIA.md) para participar en las conversaciones.

Sitio oficial del proyecto: [criptoaztecacoin.com](https://www.criptoaztecacoin.com/).

## Estado documentado

El 21 de noviembre de 2026 se verificó el consenso de cuatro validadores repartidos entre dos entornos Linux en red local. Los nodos coincidieron en el bloque y el estado de la aplicación a la altura 3. El bloque observado reunió tres votos. Esta prueba cubre un escenario de laboratorio.

Actualización del 4 de diciembre de 2026:

- Los nodos de ensayo cobran comisiones en AZT. La cartera muestra destinos, importe, comisión y total antes de firmar. Los lotes con cinco o más destinos distintos reciben un descuento del 50 % sobre las comisiones individuales. Cuatro validadores comprobaron los saldos en modo de arranque y con una referencia fija de laboratorio.
- El diseño monetario contempla un máximo de 101 millones de AZT, con un millón para el fundador y un millón para tesorería en el génesis previsto. El candidato de ensayo [abona recompensas](nucleo/azteca-coin/src/emission.rs) según los votos del bloque anterior. En [dos ensayos con caída y reinicio](nucleo/evidencia/) los cuatro nodos coincidieron en los saldos y el suministro. El [simulador](nucleo/azteca-coin/examples/simular_emision.rs) permite consultar el calendario por separado.
- El [mercado local de ensayo](nucleo/mercado_ensayo.py) cruza ofertas de compra y venta con saldos ficticios. La cartera puede mostrar el último cruce AZT/MXN y una conversión indicativa a AZT/USDT cuando hay datos recientes. La liquidación en pesos reales y la referencia de precios de producción siguen pendientes.
