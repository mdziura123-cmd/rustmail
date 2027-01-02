package pl.rustmail.app

import android.app.Activity
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.annotation.RequiresApi
import java.security.KeyStore
import java.security.UnrecoverableKeyException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Odcisk palca do odblokowania aplikacji. Klucz AES leży w Android Keystore i działa tylko po przyłożeniu palca
 * (za każdym razem), a system unieważnia go, gdy ktoś doda w telefonie nowy odcisk. Co jest szyfrowane i jak
 * sprawdzane – src-tauri/src/lock.rs.
 */
object Bio {
    private const val KEY = "rustmail-unlock"
    private const val STORE = "AndroidKeyStore"
    private const val MODE = "AES/GCM/NoPadding"
    private const val IV = 12

    fun available(a: Activity): Boolean {
        if (Build.VERSION.SDK_INT < 30) return false
        return try {
            val m = a.getSystemService(BiometricManager::class.java)
            m != null && m.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_SUCCESS
        } catch (e: Exception) {
            false
        }
    }

    /** `done(wynik, powód)`: wynik base64 albo null i powód: cancel, changed lub komunikat. */
    fun seal(a: Activity, data: String, done: (String?, String?) -> Unit) = start(a, done) {
        val cipher = Cipher.getInstance(MODE)
        cipher.init(Cipher.ENCRYPT_MODE, newKey())
        ask(a, cipher, "Włącz odcisk palca", done) { c ->
            val sealed = c.doFinal(Base64.decode(data, Base64.NO_WRAP))
            Base64.encodeToString(c.iv + sealed, Base64.NO_WRAP)
        }
    }

    fun open(a: Activity, data: String, done: (String?, String?) -> Unit) = start(a, done) {
        val raw = Base64.decode(data, Base64.NO_WRAP)
        val cipher = Cipher.getInstance(MODE)
        val key = KeyStore.getInstance(STORE).apply { load(null) }.getKey(KEY, null) as SecretKey?
        if (key == null || raw.size <= IV) {
            done(null, "changed")
        } else {
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, raw, 0, IV))
            ask(a, cipher, "Odblokuj RustMail", done) { c ->
                Base64.encodeToString(c.doFinal(raw, IV, raw.size - IV), Base64.NO_WRAP)
            }
        }
    }

    private fun start(a: Activity, done: (String?, String?) -> Unit, run: () -> Unit) {
        if (Build.VERSION.SDK_INT < 30) {
            done(null, "Ta wersja Androida nie obsługuje odcisku palca w RustMail.")
            return
        }
        a.runOnUiThread {
            try {
                run()
            } catch (e: KeyPermanentlyInvalidatedException) {
                done(null, "changed")
            } catch (e: UnrecoverableKeyException) {
                done(null, "changed")
            } catch (e: Exception) {
                done(null, "Odcisk palca jest teraz niedostępny. Wpisz kod.")
            }
        }
    }

    @RequiresApi(30)
    private fun newKey(): SecretKey {
        val spec = KeyGenParameterSpec.Builder(KEY, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
            .setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
            .setInvalidatedByBiometricEnrollment(true)
            .build()
        val g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE)
        g.init(spec)
        return g.generateKey()
    }

    @RequiresApi(30)
    private fun ask(a: Activity, cipher: Cipher, title: String, done: (String?, String?) -> Unit, use: (Cipher) -> String) {
        BiometricPrompt.Builder(a)
            .setTitle(title)
            .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            .setConfirmationRequired(false)
            .setNegativeButton("Wpisz kod", a.mainExecutor) { _, _ -> done(null, "cancel") }
            .build()
            .authenticate(BiometricPrompt.CryptoObject(cipher), CancellationSignal(), a.mainExecutor, object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    val out = try {
                        result.cryptoObject?.cipher?.let(use)
                    } catch (e: Exception) {
                        null
                    }
                    if (out != null) done(out, null) else done(null, "Nie udało się potwierdzić odcisku palca. Wpisz kod.")
                }

                override fun onAuthenticationError(code: Int, msg: CharSequence?) {
                    val quiet = code == BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED || code == BiometricPrompt.BIOMETRIC_ERROR_CANCELED
                    done(null, if (quiet) "cancel" else msg?.toString() ?: "cancel")
                }
            })
    }
}
