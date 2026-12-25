package com.shazan.airbridge.connection.pairing

import android.content.Context
import android.content.SharedPreferences
import android.net.Uri
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Log
import com.shazan.airbridge.connection.DisconnectBy
import com.shazan.airbridge.connection.PauseStore
import com.shazan.airbridge.connection.session.Protocol
import com.shazan.airbridge.connection.session.parseJson
import com.shazan.airbridge.connection.session.str
import org.json.JSONObject
import java.security.KeyStore
import java.util.concurrent.ConcurrentHashMap
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** Parsed `airbridge://pair?...` link (§2.4). */
data class PairLink(
    val id: String,
    val name: String,
    val plat: String,
    val addr: String?,
    val port: Int,
    val secret: ByteArray,
) {
    companion object {
        fun parse(raw: String): PairLink? = try {
            val uri = Uri.parse(raw.trim())
            if (uri.scheme != "airbridge" || uri.host != "pair") null
            else if (uri.getQueryParameter("v") != "2") null
            else {
                val id = uri.getQueryParameter("id")
                val k = Protocol.unb64url(uri.getQueryParameter("k"))
                if (id.isNullOrBlank() || k == null || k.size < 16) null
                else PairLink(
                    id = id,
                    name = uri.getQueryParameter("name") ?: "Computer",
                    plat = uri.getQueryParameter("plat") ?: "macos",
                    addr = uri.getQueryParameter("addr")?.takeIf { it.isNotBlank() },
                    port = uri.getQueryParameter("port")?.toIntOrNull() ?: 0,
                    secret = k,
                )
            }
        } catch (_: Exception) { null }
    }
}

/** UI-safe view of a paired peer (no key material). */
data class PairedPeer(
    val id: String,
    val name: String,
    val plat: String,
    /** "lan" (WebSocket) or "nearby". */
    val via: String,
    val lastHost: String?,
    val lastPort: Int,
    /** Set while the user (or the peer, with `bye user`) disconnected it; no redial until Connect. */
    val disconnectedBy: DisconnectBy? = null,
    /** The device's hardware fingerprint (`hello.hw`): the same physical device under an older install shares it. */
    val hw: String? = null,
    /** `hello.form`: "tv" for an Android TV (#52), null for anything else. Only for how it is shown. */
    val form: String? = null,
    /** True when clipboard sync (text and media) is turned off for this device. */
    val clipboardOff: Boolean = false,
    /** Epoch ms when this device was last connected/disconnected; 0L means unknown and never expires. */
    val lastSeen: Long = 0L,
)

/**
 * Per-peer long-term keys (§3.3). Stored in app-private SharedPreferences `airbridge_pairs`
 * (excluded from backup). Each value is JSON: {name, plat, via, host, port, kw | k}.
 * `kw` = K wrapped with an Android Keystore AES-GCM key ("ivB64:ctB64"); `k` = plain base64
 * fallback used only if the Keystore is unusable on this device.
 */
object PairStore : PauseStore {
    private const val TAG = "AirBridge.PairStore"
    private const val PREFS = "airbridge_pairs"
    private const val KS_ALIAS = "airbridge_pair_wrap"

    private lateinit var prefs: SharedPreferences
    private val keyCache = ConcurrentHashMap<String, ByteArray>()
    private val _peers = MutableStateFlow<List<PairedPeer>>(emptyList())
    val peers: StateFlow<List<PairedPeer>> = _peers

    fun init(ctx: Context) {
        prefs = ctx.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        publish()
    }

    fun all(): List<PairedPeer> = _peers.value
    fun get(id: String): PairedPeer? = _peers.value.firstOrNull { it.id == id }
    fun isEmpty(): Boolean = _peers.value.isEmpty()
    /** Some paired device may still connect: one nobody disconnected on purpose (a Disconnect waits for Connect). */
    fun anyWanted(): Boolean = _peers.value.any { it.disconnectedBy == null }

    fun key(id: String): ByteArray? {
        keyCache[id]?.let { return it }
        val j = record(id) ?: return null
        val k = j.str("kw")?.let { unwrap(it) } ?: Protocol.unb64(j.str("k"))
        if (k == null) {
            Log.w(TAG, "Key for $id unreadable; treating as unpaired")
            return null
        }
        keyCache[id] = k
        return k
    }

    @Synchronized
    fun put(id: String, key: ByteArray, name: String, plat: String, via: String, host: String?, port: Int, hw: String? = null) {
        val prev = record(id)
        val now = System.currentTimeMillis()
        val j = JSONObject().put("name", name).put("plat", plat).put("via", via)
            .put("host", host ?: "").put("port", port).put("added", now).put("lastSeen", now)
        if (!hw.isNullOrBlank()) j.put("hw", hw)
        if (prev?.optBoolean("clipboardOff", false) == true) j.put("clipboardOff", true)
        val wrapped = wrap(key)
        if (wrapped != null) j.put("kw", wrapped) else j.put("k", Protocol.b64(key))
        keyCache[id] = key
        prefs.edit().putString(id, j.toString()).apply()
        publish()
    }

    @Synchronized
    fun updateMeta(id: String, name: String? = null, plat: String? = null, host: String? = null, port: Int? = null, hw: String? = null, form: String? = null) {
        val j = record(id) ?: return
        var changed = false
        fun set(k: String, v: Any?) { if (v != null && j.opt(k) != v) { j.put(k, v); changed = true } }
        set("name", name?.takeIf { it.isNotBlank() }); set("plat", plat); set("host", host); set("port", port); set("hw", hw?.takeIf { it.isNotBlank() }); set("form", form)
        if (changed) { prefs.edit().putString(id, j.toString()).apply(); publish() }
    }

    @Synchronized
    fun remove(id: String) {
        keyCache.remove(id)
        prefs.edit().remove(id).apply()
        publish()
    }

    override fun userPause(peerId: String): DisconnectBy? = get(peerId)?.disconnectedBy

    fun isClipboardOff(id: String): Boolean = get(id)?.clipboardOff == true

    @Synchronized
    fun setClipboardOff(id: String, off: Boolean) {
        val j = record(id) ?: return
        if (j.optBoolean("clipboardOff", false) == off) return
        if (off) j.put("clipboardOff", true) else j.remove("clipboardOff")
        prefs.edit().putString(id, j.toString()).apply()
        publish()
    }

    @Synchronized
    fun touchLastSeen(id: String, nowMs: Long = System.currentTimeMillis()) {
        val j = record(id) ?: return
        if (j.optLong("lastSeen", 0L) == nowMs) return
        j.put("lastSeen", nowMs)
        prefs.edit().putString(id, j.toString()).apply()
        publish()
    }

    /** Persisted in the peer's record as `pause` ("self" | "peer"); a new pairing ([put]) clears it. */
    @Synchronized
    override fun setUserPause(peerId: String, by: DisconnectBy?) {
        val j = record(peerId) ?: return
        val v = when (by) { DisconnectBy.SELF -> "self"; DisconnectBy.PEER -> "peer"; null -> null }
        if (j.optString("pause").ifBlank { null } == v) return
        if (v == null) j.remove("pause") else j.put("pause", v)
        prefs.edit().putString(peerId, j.toString()).apply()
        publish()
    }

    private fun record(id: String): JSONObject? = prefs.getString(id, null)?.let { parseJson(it) }

    private fun publish() {
        _peers.value = prefs.all.mapNotNull { (id, v) ->
            val j = (v as? String)?.let { parseJson(it) } ?: return@mapNotNull null
            PairedPeer(
                id = id,
                name = j.optString("name", "Device"),
                plat = j.optString("plat", "macos"),
                via = j.optString("via", "lan"),
                lastHost = j.optString("host").takeIf { it.isNotBlank() },
                lastPort = j.optInt("port", 0),
                disconnectedBy = when (j.optString("pause")) { "self" -> DisconnectBy.SELF; "peer" -> DisconnectBy.PEER; else -> null },
                hw = j.optString("hw").takeIf { it.isNotBlank() },
                form = j.optString("form").takeIf { it.isNotBlank() },
                clipboardOff = j.optBoolean("clipboardOff", false),
                lastSeen = j.optLong("lastSeen", 0L),
            ) to j.optLong("added")
        }.sortedBy { it.second }.map { it.first }
    }

    // ---- Keystore wrapping ----

    private fun wrapKey(): SecretKey? = try {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(KS_ALIAS, null) as? SecretKey) ?: KeyGenerator
            .getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            .apply {
                init(
                    KeyGenParameterSpec.Builder(KS_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .setKeySize(256)
                        .build()
                )
            }.generateKey()
    } catch (e: Exception) {
        Log.w(TAG, "Keystore unavailable", e); null
    }

    private fun wrap(plain: ByteArray): String? = try {
        val sk = wrapKey() ?: return null
        val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, sk) }
        val ct = c.doFinal(plain)
        Protocol.b64(c.iv) + ":" + Protocol.b64(ct)
    } catch (e: Exception) {
        Log.w(TAG, "wrap failed", e); null
    }

    private fun unwrap(s: String): ByteArray? = try {
        val iv = Protocol.unb64(s.substringBefore(':'))
        val ct = Protocol.unb64(s.substringAfter(':', ""))
        val sk = wrapKey()
        if (iv == null || ct == null || sk == null) null
        else Cipher.getInstance("AES/GCM/NoPadding").run {
            init(Cipher.DECRYPT_MODE, sk, GCMParameterSpec(128, iv))
            doFinal(ct)
        }
    } catch (e: Exception) {
        Log.w(TAG, "unwrap failed", e); null
    }
}
