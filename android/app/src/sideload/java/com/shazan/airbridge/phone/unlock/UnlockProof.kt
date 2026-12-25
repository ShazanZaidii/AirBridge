package com.shazan.airbridge.phone.unlock

import java.security.KeyFactory
import java.security.MessageDigest
import java.security.PublicKey
import java.security.SecureRandom
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import java.util.Base64

/**
 * Cryptographic proof helper for §16 unlock requests.
 *
 * A peer with a Secure Enclave (macOS / iOS) signs `"airbridge-unlock|<reqId>|<nonce>"` using a hardware-backed
 * P-256 key whose access control requires the current biometric set. The phone verifies the ASN.1 DER ECDSA-SHA256
 * signature against the peer's 65-byte uncompressed X9.63 P-256 public key and pins that key per peer once proven.
 */
object UnlockProof {
    const val DOMAIN = "airbridge-unlock"
    const val NONCE_BYTES = 16
    private const val UNCOMPRESSED_P256_LEN = 65

    /**
     * ASN.1 DER SubjectPublicKeyInfo header for an uncompressed secp256r1 (P-256) public key:
     * SEQUENCE { SEQUENCE { OID 1.2.840.10045.2.1, OID 1.2.840.10045.3.1.7 }, BIT STRING (65 bytes, 0 unused bits) }.
     */
    private val P256_SPKI_PREFIX = byteArrayOf(
        0x30, 0x59,
        0x30, 0x13,
        0x06, 0x07, 0x2a, 0x86.toByte(), 0x48, 0xce.toByte(), 0x3d, 0x02, 0x01,
        0x06, 0x08, 0x2a, 0x86.toByte(), 0x48, 0xce.toByte(), 0x3d, 0x03, 0x01, 0x07,
        0x03, 0x42, 0x00,
    )

    private val rng = SecureRandom()

    /** Decision returned by [checkRequest]. */
    sealed class Check {
        /** Request is accepted. If [newPin] is non-null, persist it as the peer's pinned public key. */
        data class Allow(val newPin: String? = null) : Check()
        /** Request is rejected (`unlock_result.reason = "bad_proof"`). */
        data class Reject(val detail: String) : Check()
    }

    /** Generate a fresh 16-byte random challenge nonce encoded as standard base64. */
    fun generateNonce(): String {
        val bytes = ByteArray(NONCE_BYTES)
        rng.nextBytes(bytes)
        return Base64.getEncoder().encodeToString(bytes)
    }

    /** Exact UTF-8 bytes signed by the computer/iPhone and verified by the phone. */
    fun payload(reqId: String, nonce: String): ByteArray = "$DOMAIN|$reqId|$nonce".toByteArray(Charsets.UTF_8)

    /**
     * Decode a base64-encoded 65-byte uncompressed X9.63 P-256 public key (`0x04 || X || Y`) and verify that it
     * parses as a valid EC P-256 public key. Returns the raw 65 bytes or null.
     */
    fun decodePublicKey(pkB64: String): ByteArray? {
        val raw = try { Base64.getDecoder().decode(pkB64.trim()) } catch (_: Throwable) { return null }
        if (raw.size != UNCOMPRESSED_P256_LEN || raw[0] != 0x04.toByte()) return null
        return if (toPublicKey(raw) != null) raw else null
    }

    private fun toPublicKey(rawUncompressed: ByteArray): PublicKey? {
        if (rawUncompressed.size != UNCOMPRESSED_P256_LEN || rawUncompressed[0] != 0x04.toByte()) return null
        return try {
            val spki = ByteArray(P256_SPKI_PREFIX.size + rawUncompressed.size)
            System.arraycopy(P256_SPKI_PREFIX, 0, spki, 0, P256_SPKI_PREFIX.size)
            System.arraycopy(rawUncompressed, 0, spki, P256_SPKI_PREFIX.size, rawUncompressed.size)
            KeyFactory.getInstance("EC").generatePublic(X509EncodedKeySpec(spki))
        } catch (_: Throwable) {
            null
        }
    }

    /**
     * Verify an ASN.1 DER ECDSA-SHA256 signature [sigB64] against a 65-byte uncompressed X9.63 P-256 public key
     * [pkB64] over `"airbridge-unlock|$reqId|$nonce"`.
     */
    fun verify(pkB64: String, sigB64: String, reqId: String, nonce: String): Boolean {
        if (pkB64.isBlank() || sigB64.isBlank() || reqId.isEmpty() || nonce.isEmpty()) return false
        val rawPk = decodePublicKey(pkB64) ?: return false
        val pubKey = toPublicKey(rawPk) ?: return false
        val sigBytes = try { Base64.getDecoder().decode(sigB64.trim()) } catch (_: Throwable) { return false }
        if (sigBytes.isEmpty()) return false
        return try {
            val verifier = Signature.getInstance("SHA256withECDSA")
            verifier.initVerify(pubKey)
            verifier.update(payload(reqId, nonce))
            verifier.verify(sigBytes)
        } catch (_: Throwable) {
            false
        }
    }

    /**
     * Pure proof and key-pinning policy for an `unlock_request`:
     * - If both [pkB64] and [sigB64] are absent: allowed only when [pinnedPkB64] is null (Windows Hello, Linux
     *   fprintd, non-SE Macs, older builds); rejected if the peer already has a pinned Secure Enclave key.
     * - If either [pkB64] or [sigB64] is present: both must be present, [activeNonce] must be non-empty, [pkB64]
     *   must match [pinnedPkB64] (if already pinned), and the ECDSA-SHA256 signature must verify. On the first
     *   valid proof for an unpinned peer, returns [Check.Allow] with [Check.Allow.newPin] set to the canonical
     *   base64 public key.
     */
    fun checkRequest(
        pkB64: String?,
        sigB64: String?,
        reqId: String,
        activeNonce: String?,
        pinnedPkB64: String?,
    ): Check {
        val pk = pkB64?.trim()?.ifEmpty { null }
        val sig = sigB64?.trim()?.ifEmpty { null }
        if (pk == null && sig == null) {
            return if (pinnedPkB64 != null) Check.Reject("proof_required") else Check.Allow(newPin = null)
        }
        if (pk == null || sig == null) return Check.Reject("incomplete_proof")
        if (reqId.isEmpty()) return Check.Reject("missing_id")
        if (activeNonce.isNullOrEmpty()) return Check.Reject("missing_nonce")

        val rawPk = decodePublicKey(pk) ?: return Check.Reject("invalid_pk")
        if (pinnedPkB64 != null) {
            val rawPinned = decodePublicKey(pinnedPkB64) ?: return Check.Reject("invalid_pin")
            if (!MessageDigest.isEqual(rawPk, rawPinned)) return Check.Reject("key_mismatch")
        }
        if (!verify(pk, sig, reqId, activeNonce)) return Check.Reject("bad_signature")

        val newPin = if (pinnedPkB64 == null) Base64.getEncoder().encodeToString(rawPk) else null
        return Check.Allow(newPin = newPin)
    }
}
