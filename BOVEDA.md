# Bóveda poscuántica de Azteca Coin

La bóveda es una opción de custodia que se ensaya con fondos ficticios. Combina una firma clásica (Ed25519) con una firma poscuántica (ML-DSA-44) para autorizar gastos. El diseño también contempla una autorización separada para operaciones sensibles mediante SLH-DSA-SHA2-128s. Su activación en la red principal sigue pendiente.

## Cómo funciona el veto

Una solicitud sujeta a demora debe esperar un número de bloques antes de poder ejecutarse. Durante ese plazo, el titular de una clave de veto separada puede cancelarla. El tiempo disponible depende de cuánto tardan los validadores en producir bloques y de cuándo recibe la alerta el titular.

## Resultados del ensayo

Se probaron seis solicitudes con una demora de 16 bloques, cuatro validadores en una máquina virtual Ubuntu y 20 pagos adicionales por caso. Se simuló una decisión humana de 10 segundos y se varió la duración del corte tras recibir la solicitud. Cada altura identifica un bloque. El margen se obtiene restando la altura del veto a la primera altura de ejecución permitida.

| Corte simulado | Altura de solicitud | Primera ejecución permitida | Altura del veto confirmado | Margen en bloques |
| ---: | ---: | ---: | ---: | ---: |
| 0 s | 19 | 35 | 27 | 8 |
| 3 s | 29 | 45 | 40 | 5 |
| 6 s | 42 | 58 | 55 | 3 |
| 0 s | 57 | 73 | 66 | 7 |
| 3 s | 68 | 84 | 79 | 5 |
| 6 s | 81 | 97 | 94 | 3 |

El veto llegó a tiempo en los seis casos. Con un corte de seis segundos quedaron tres bloques de margen en ambas repeticiones. El ensayo mide la oportunidad de cancelar una solicitud bajo esas condiciones. La resistencia criptográfica y el comportamiento en una red pública requieren evaluaciones distintas.
