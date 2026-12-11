# AZT Android Keystore Probe

Prototipo de laboratorio para comprobar en un Android concreto:

- versión anunciada de `FEATURE_HARDWARE_KEYSTORE` (ML-DSA-44 requiere 600 o superior);
- disponibilidad de autenticación biométrica fuerte;
- generación de ML-DSA-44 en Android Keystore;
- firma ligada a una autenticación biométrica por operación;
- nivel de seguridad informado por Android y verificación local de la firma.

La app no solicita red, no maneja frases semilla ni fondos y no exporta la llave privada. La llave temporal se elimina y vuelve a generarse al ejecutar la prueba. El resultado no acredita interoperabilidad con Rust ni seguridad de producción. No usar con cuentas o fondos reales.

El diagnóstico del Redmi Note 14 está en [RESULTADO-PRUEBA-REDMI-NOTE-14.md](RESULTADO-PRUEBA-REDMI-NOTE-14.md). Android bloqueó la instalación de la app; solo se obtuvo el inventario ADB del dispositivo.

Para una prueba posterior de interoperabilidad habrá que pasar un vector de bytes desde el núcleo y comparar la firma pública Android con el verificador Rust. La firma experimental de AZT requiere 2,420 bytes y una clave pública cruda de 1,312 bytes; el `PublicKey.getEncoded()` del proveedor Android puede estar en envoltura X.509/SPKI y debe convertirse y verificarse antes de conectarlo a una cartera.
