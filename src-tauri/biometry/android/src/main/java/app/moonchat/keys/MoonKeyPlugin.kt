// SPDX-License-Identifier: MPL-2.0
package app.moonchat.keys

import android.app.Activity
import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

@TauriPlugin
class MoonKeyPlugin(private val host: Activity) : Plugin(host) {
    private val alias = "moon.local.v1"
    private val prefs = host.getSharedPreferences(alias, Context.MODE_PRIVATE)
    private val strong = BiometricManager.Authenticators.BIOMETRIC_STRONG
    private fun store() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    private fun available() = host is FragmentActivity &&
        BiometricManager.from(host).canAuthenticate(strong) == BiometricManager.BIOMETRIC_SUCCESS

    @Command
    fun status(invoke: Invoke) {
        invoke.resolve(JSObject().apply {
            put("enabled", prefs.contains("wrapped"))
            put("available", available())
        })
    }

    @Command
    fun disable(invoke: Invoke) {
        try {
            store().deleteEntry(alias)
            check(prefs.edit().clear().commit())
            invoke.resolve(JSObject())
        } catch (_: Exception) { invoke.reject("disable") }
    }

    private fun generate(): SecretKey {
        val spec = KeyGenParameterSpec.Builder(alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setKeySize(256)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
        if (Build.VERSION.SDK_INT >= 30) {
            spec.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
        }
        return KeyGenerator.getInstance("AES", "AndroidKeyStore").run {
            init(spec.build())
            generateKey()
        }
    }

    @Command
    fun enable(invoke: Invoke) = prompt(invoke, true)

    @Command
    fun unlock(invoke: Invoke) = prompt(invoke, false)

    private fun prompt(invoke: Invoke, enroll: Boolean) {
        host.runOnUiThread {
            try {
                check(available())
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                val input = if (enroll) {
                    cipher.init(Cipher.ENCRYPT_MODE, generate())
                    invoke.getArgs().getString("key").toByteArray()
                } else {
                    val wrapped = Base64.decode(prefs.getString("wrapped", null)!!, Base64.NO_WRAP)
                    val key = store().getKey(alias, null) as SecretKey
                    cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, wrapped, 0, 12))
                    wrapped.copyOfRange(12, wrapped.size)
                }
                val info = BiometricPrompt.PromptInfo.Builder()
                    .setTitle(if (enroll) "Включить биометрию Moon" else "Открыть Moon")
                    .setAllowedAuthenticators(strong)
                    .setNegativeButtonText("Отмена").build()
                val callback = object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationError(code: Int, errString: CharSequence) {
                        input.fill(0)
                        invoke.reject("cancelled")
                    }
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        try {
                            val authorized = result.cryptoObject!!.cipher!!
                            val output = authorized.doFinal(input)
                            try {
                                val response = JSObject()
                                if (enroll) {
                                    check(authorized.iv.size == 12)
                                    val saved = Base64.encodeToString(authorized.iv + output, Base64.NO_WRAP)
                                    check(prefs.edit().putString("wrapped", saved).commit())
                                } else {
                                    response.put("key", String(output, Charsets.UTF_8))
                                }
                                invoke.resolve(response)
                            } finally { output.fill(0) }
                        } catch (_: Exception) { invoke.reject("key unavailable") }
                        finally { input.fill(0) }
                    }
                }
                BiometricPrompt(host as FragmentActivity, ContextCompat.getMainExecutor(host), callback)
                    .authenticate(info, BiometricPrompt.CryptoObject(cipher))
            } catch (_: Exception) { invoke.reject("unavailable") }
        }
    }
}
