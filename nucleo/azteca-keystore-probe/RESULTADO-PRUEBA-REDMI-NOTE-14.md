# Diagnóstico del Redmi Note 14

**Fecha:** 8 de diciembre de 2026  
**Alcance:** lectura de capacidades Android por ADB y compilación local de la app diagnóstica. No es una auditoría ni una prueba de custodia de producción.

## Resultado

- El equipo identificado fue Xiaomi Redmi Note 14, modelo `24117RN76L`, Android 14 (API 34), parche de seguridad `2024-11-01`.
- Android informó `FEATURE_HARDWARE_KEYSTORE=100`. La documentación de Android establece `600` o superior para generar ML-DSA-44 respaldado por hardware; por ese criterio, este equipo no sirve como custodio de una llave ML-DSA-44 respaldada por hardware.
- El sensor de huella informa fuerza `15`, correspondiente a `BIOMETRIC_STRONG`. El sensor facial informa `4095`; esto no acredita que el rostro cumpla el mismo nivel. No se verificó si había huellas o rostro inscritos.
- La app de diagnóstico se compiló, pero Android rechazó su instalación con `INSTALL_FAILED_USER_RESTRICTED`. Por tanto, no se generó ninguna llave, no se hizo una firma, y no se creó ni transmitió una transacción.

## Qué concluye y qué queda pendiente

La medición de Keystore basta para descartar este Redmi como dispositivo de custodia poscuántica respaldada por hardware bajo el requisito documentado. No permite concluir qué capacidades tendrá el siguiente celular. La prueba de biometría por operación tampoco llegó a ejecutarse.

Cuando haya otro Android, se puede repetir el inventario de Keystore y, si el sistema permite instalar la app, comprobar inscripción biométrica y generación/firma local de prueba. La app es solo un diagnóstico; todavía no es una cartera AZT ni una integración del núcleo Rust.

## Referencias técnicas

- [Android `KeyGenParameterSpec`: nivel de seguridad de hardware para ML-DSA-44](https://developer.android.com/reference/kotlin/android/security/keystore/KeyGenParameterSpec.html)
- [AndroidX `BiometricManager.Authenticators`: clases de fuerza biométrica](https://developer.android.com/reference/androidx/biometric/BiometricManager.Authenticators)
