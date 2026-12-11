package com.aztecacoin.keystoreprobe;

import android.app.KeyguardManager;
import android.content.pm.FeatureInfo;
import android.os.Build;
import android.os.Bundle;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyInfo;
import android.security.keystore.KeyProperties;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import androidx.annotation.NonNull;
import androidx.biometric.BiometricManager;
import androidx.biometric.BiometricPrompt;
import androidx.core.content.ContextCompat;
import androidx.fragment.app.FragmentActivity;

import java.nio.charset.StandardCharsets;
import java.security.KeyFactory;
import java.security.KeyPair;
import java.security.KeyPairGenerator;
import java.security.KeyStore;
import java.security.Signature;
import java.util.concurrent.Executor;

public final class MainActivity extends FragmentActivity {
    private static final String ALGORITHM = "ML-DSA-44";
    private static final String KEY_ALIAS = "azt-ml-dsa-44-lab-only";
    private static final byte[] CHALLENGE = (
            "AZT-KeystoreProbe-v1\\n" +
            "Prueba local sin fondos ni datos personales."
    ).getBytes(StandardCharsets.UTF_8);

    private TextView output;
    private KeyPair testKeyPair;
    private Signature authenticatedSignature;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        int padding = (int) (20 * getResources().getDisplayMetrics().density);
        layout.setPadding(padding, padding, padding, padding);

        TextView title = new TextView(this);
        title.setText("AZT · Diagnóstico local de Android Keystore");
        title.setTextSize(20);
        layout.addView(title);

        TextView notice = new TextView(this);
        notice.setText("Solo crea una llave desechable de laboratorio. No usa cuentas, frases semilla, fondos, red ni datos biométricos exportados. La llave privada permanece en Android Keystore.");
        notice.setPadding(0, padding / 2, 0, padding / 2);
        layout.addView(notice);

        Button inspect = new Button(this);
        inspect.setText("Revisar capacidades");
        inspect.setOnClickListener(v -> inspectCapabilities());
        layout.addView(inspect);

        Button sign = new Button(this);
        sign.setText("Probar firma ML-DSA-44 con biometría");
        sign.setOnClickListener(v -> createKeyAndSign());
        layout.addView(sign);

        output = new TextView(this);
        output.setTextIsSelectable(true);
        output.setTextSize(14);
        output.setPadding(0, padding, 0, 0);
        ScrollView scroll = new ScrollView(this);
        scroll.addView(output);
        layout.addView(scroll, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));

        setContentView(layout);
        inspectCapabilities();
    }

    private void inspectCapabilities() {
        StringBuilder report = new StringBuilder();
        report.append("Modelo: ").append(Build.MANUFACTURER).append(' ').append(Build.MODEL).append('\n');
        report.append("Android: ").append(Build.VERSION.RELEASE)
                .append(" (API ").append(Build.VERSION.SDK_INT).append(")\n");
        report.append("Parche: ").append(Build.VERSION.SECURITY_PATCH).append('\n');

        int keyMintVersion = getHardwareKeyStoreVersion();
        report.append("FEATURE_HARDWARE_KEYSTORE: ")
                .append(keyMintVersion < 0 ? "no anunciado" : keyMintVersion)
                .append(" (ML-DSA-44 requiere 600 o superior según Android)\n");

        int biometricStatus = BiometricManager.from(this)
                .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG);
        report.append("Biometría fuerte: ").append(biometricStatusName(biometricStatus)).append('\n');

        KeyguardManager keyguard = getSystemService(KeyguardManager.class);
        report.append("Bloqueo seguro configurado: ")
                .append(keyguard != null && keyguard.isDeviceSecure() ? "sí" : "no")
                .append('\n');
        report.append("Algoritmo ML-DSA-44 en JCA: ");
        try {
            KeyPairGenerator.getInstance(ALGORITHM, "AndroidKeyStore");
            report.append("proveedor disponible\n");
        } catch (Exception e) {
            report.append("no disponible (").append(e.getClass().getSimpleName())
                    .append(": ").append(safeMessage(e)).append(")\n");
        }

        output.setText(report.toString());
    }

    private void createKeyAndSign() {
        int keyMintVersion = getHardwareKeyStoreVersion();
        if (keyMintVersion < 600) {
            append("\nPrueba de firma bloqueada: este dispositivo informa KeyMint "
                    + (keyMintVersion < 0 ? "desconocido" : keyMintVersion)
                    + "; Android exige 600 o superior para ML-DSA-44 en hardware.");
            return;
        }

        int status = BiometricManager.from(this)
                .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG);
        if (status != BiometricManager.BIOMETRIC_SUCCESS) {
            append("\nNo se inicia la firma: se requiere biometría fuerte disponible. Estado: "
                    + biometricStatusName(status));
            return;
        }

        append("\nGenerando llave temporal en Android Keystore…");
        Executor executor = ContextCompat.getMainExecutor(this);
        new Thread(() -> {
            try {
                KeyStore store = KeyStore.getInstance("AndroidKeyStore");
                store.load(null);
                if (store.containsAlias(KEY_ALIAS)) {
                    store.deleteEntry(KEY_ALIAS);
                }

                KeyPairGenerator generator = KeyPairGenerator.getInstance(ALGORITHM, "AndroidKeyStore");
                KeyGenParameterSpec spec = new KeyGenParameterSpec.Builder(
                        KEY_ALIAS, KeyProperties.PURPOSE_SIGN)
                        .setUserAuthenticationRequired(true)
                        .setUserAuthenticationParameters(
                                0, KeyProperties.AUTH_BIOMETRIC_STRONG)
                        .build();
                generator.initialize(spec);
                KeyPair generated = generator.generateKeyPair();

                KeyInfo keyInfo = KeyFactory.getInstance(ALGORITHM, "AndroidKeyStore")
                        .getKeySpec(generated.getPrivate(), KeyInfo.class);
                testKeyPair = generated;

                executor.execute(() -> {
                    append("Llave generada. Seguridad declarada por Android: "
                            + securityLevelName(keyInfo.getSecurityLevel()) + ".");
                    requestBiometricSignature(executor);
                });
            } catch (Exception e) {
                executor.execute(() -> append("\nFALLÓ generación de llave: "
                        + e.getClass().getSimpleName() + ": " + safeMessage(e)));
            }
        }, "azt-keystore-probe").start();
    }

    private void requestBiometricSignature(Executor executor) {
        try {
            authenticatedSignature = Signature.getInstance(ALGORITHM);
            authenticatedSignature.initSign(testKeyPair.getPrivate());
        } catch (Exception e) {
            append("\nFALLÓ inicialización de firma: " + e.getClass().getSimpleName()
                    + ": " + safeMessage(e));
            return;
        }

        BiometricPrompt prompt = new BiometricPrompt(this, executor,
                new BiometricPrompt.AuthenticationCallback() {
                    @Override
                    public void onAuthenticationError(int errorCode, @NonNull CharSequence errString) {
                        append("\nAutenticación cancelada o fallida: " + errString);
                    }

                    @Override
                    public void onAuthenticationFailed() {
                        append("\nLa biometría no coincidió; no se firma.");
                    }

                    @Override
                    public void onAuthenticationSucceeded(
                            @NonNull BiometricPrompt.AuthenticationResult result) {
                        Signature signer = result.getCryptoObject() == null
                                ? null : result.getCryptoObject().getSignature();
                        if (signer == null) {
                            append("\nAndroid no devolvió la operación criptográfica autorizada.");
                            return;
                        }
                        verifySignature(signer);
                    }
                });

        BiometricPrompt.PromptInfo promptInfo = new BiometricPrompt.PromptInfo.Builder()
                .setTitle("Autorizar prueba AZT")
                .setSubtitle("Firma local de un mensaje fijo de laboratorio")
                .setNegativeButtonText("Cancelar")
                .build();
        prompt.authenticate(promptInfo, new BiometricPrompt.CryptoObject(authenticatedSignature));
    }

    private void verifySignature(Signature signer) {
        try {
            signer.update(CHALLENGE);
            byte[] signatureBytes = signer.sign();

            Signature verifier = Signature.getInstance(ALGORITHM);
            verifier.initVerify(testKeyPair.getPublic());
            verifier.update(CHALLENGE);
            boolean valid = verifier.verify(signatureBytes);

            output.append("\nFirma completada tras biometría.");
            output.append("\nVerificación local: " + (valid ? "VÁLIDA" : "INVÁLIDA"));
            output.append("\nLongitud firma: " + signatureBytes.length
                    + " bytes (ML-DSA-44 esperado: 2420).");
            byte[] encodedPublicKey = testKeyPair.getPublic().getEncoded();
            output.append("\nClave pública codificada (X.509/SPKI): "
                    + (encodedPublicKey == null ? -1 : encodedPublicKey.length)
                    + " bytes; no se comparte ni se exporta automáticamente.");
            output.append("\nEsta prueba es local; aún no prueba interoperabilidad con el núcleo Rust.");
        } catch (Exception e) {
            append("\nFALLÓ la firma o verificación: " + e.getClass().getSimpleName()
                    + ": " + safeMessage(e));
        }
    }

    private String biometricStatusName(int status) {
        switch (status) {
            case BiometricManager.BIOMETRIC_SUCCESS: return "disponible";
            case BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE: return "sin hardware compatible";
            case BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE: return "hardware no disponible";
            case BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED: return "sin biometría inscrita";
            case BiometricManager.BIOMETRIC_ERROR_SECURITY_UPDATE_REQUIRED: return "requiere actualización de seguridad";
            case BiometricManager.BIOMETRIC_ERROR_UNSUPPORTED: return "no compatible";
            case BiometricManager.BIOMETRIC_STATUS_UNKNOWN: return "estado desconocido";
            default: return "estado " + status;
        }
    }

    private int getHardwareKeyStoreVersion() {
        for (FeatureInfo feature : getPackageManager().getSystemAvailableFeatures()) {
            if ("android.hardware.hardware_keystore".equals(feature.name)) {
                return feature.version;
            }
        }
        return -1;
    }

    private String securityLevelName(int level) {
        if (level == 2) return "StrongBox";
        if (level == 1) return "TEE";
        if (level == 0) return "software (no apto para custodia fuerte)";
        if (level == -1) return "hardware seguro de tipo desconocido";
        if (level == -2) return "desconocido";
        return "desconocido (" + level + ")";
    }

    private String safeMessage(Exception e) {
        String message = e.getMessage();
        return message == null ? "sin detalle" : message.replace('\n', ' ').replace('\r', ' ');
    }

    private void append(String text) {
        runOnUiThread(() -> output.append(text));
    }
}
