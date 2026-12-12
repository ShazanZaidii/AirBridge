package com.shazan.airbridge.phone.unlock

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import org.json.JSONArray
import org.json.JSONObject

/**
 * §16: where the lock credentials the user enrols live. The user types or draws their own lock here - a PIN, a
 * password or a pattern - so AirBridge can replay it onto the real lock screen (or an app lock) after a computer
 * checks the owner's fingerprint. Nothing is ever sent off the phone and nothing is handed to the computer; the
 * blob is sealed with an AES-GCM key held in the Android Keystore (hardware-backed where the device has it).
 *
 * Two slots: [Slot.SCREEN] for the phone's own lock screen, [Slot.APPS] for the app-lock (one shared credential,
 * the way vivo/Funtouch App Lock works).
 *
 * This whole feature is in the sideloaded build only, never a Play build (storing and replaying a lock credential
 * is the user's own informed choice; see the Releases note).
 */
object UnlockVault {
    private const val TAG = "AirBridge.Unlock"
    private const val PREFS = "AirBridgeUnlockVault"
    private const val KEY_ALIAS = "airbridge_unlock_v1"
    private const val GCM_TAG_BITS = 128

    enum class Kind { PATTERN, PIN, PASSWORD }
    enum class Slot(val pref: String) { SCREEN("screen"), APPS("apps") }

    /** One enrolled lock. For PATTERN, [pattern] is the dot order 1..9 (1=top-left … 9=bottom-right). For PIN/
     *  PASSWORD, [secret] is the digits/characters. */
    data class Cred(val kind: Kind, val pattern: List<Int> = emptyList(), val secret: String = "") {
        fun isValid(): Boolean = when (kind) {
            Kind.PATTERN -> pattern.size in 4..9 && pattern.all { it in 1..9 } && pattern.toSet().size == pattern.size
            Kind.PIN -> secret.length in 4..16 && secret.all { it.isDigit() }
            Kind.PASSWORD -> secret.length in 4..64
        }
    }

    fun has(ctx: Context, slot: Slot): Boolean = prefs(ctx).contains(slot.pref)

    fun get(ctx: Context, slot: Slot): Cred? {
        val blob = prefs(ctx).getString(slot.pref, null) ?: return null
        return try {
            val json = JSONObject(decrypt(blob))
            val kind = Kind.valueOf(json.getString("kind"))
            val pattern = json.optJSONArray("pattern")?.let { a -> List(a.length()) { a.getInt(it) } } ?: emptyList()
            Cred(kind, pattern, json.optString("secret"))
        } catch (t: Throwable) { Log.w(TAG, "vault get", t); null }
    }

    /** @return true if stored. Rejects an invalid credential. */
    fun set(ctx: Context, slot: Slot, cred: Cred): Boolean {
        if (!cred.isValid()) return false
        return try {
            val json = JSONObject()
                .put("kind", cred.kind.name)
                .put("pattern", JSONArray(cred.pattern))
                .put("secret", cred.secret)
            prefs(ctx).edit().putString(slot.pref, encrypt(json.toString())).apply()
            true
        } catch (t: Throwable) { Log.w(TAG, "vault set", t); false }
    }

    fun clear(ctx: Context, slot: Slot) = prefs(ctx).edit().remove(slot.pref).apply()

    private fun prefs(ctx: Context) = ctx.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    // --- Keystore AES-GCM ---

    private fun key(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getEntry(KEY_ALIAS, null) as? KeyStore.SecretKeyEntry)?.let { return it.secretKey }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(
            KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        )
        return gen.generateKey()
    }

    private fun encrypt(plain: String): String {
        val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        val iv = c.iv
        val ct = c.doFinal(plain.toByteArray(Charsets.UTF_8))
        return Base64.encodeToString(iv, Base64.NO_WRAP) + ":" + Base64.encodeToString(ct, Base64.NO_WRAP)
    }

    private fun decrypt(blob: String): String {
        val (ivB64, ctB64) = blob.split(":", limit = 2).let { it[0] to it[1] }
        val iv = Base64.decode(ivB64, Base64.NO_WRAP)
        val ct = Base64.decode(ctB64, Base64.NO_WRAP)
        val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(GCM_TAG_BITS, iv)) }
        return String(c.doFinal(ct), Charsets.UTF_8)
    }
}
