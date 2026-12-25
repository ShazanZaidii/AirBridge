package com.shazan.airbridge.phone.unlock

import com.shazan.airbridge.phone.unlock.PhoneUnlock.Lock
import com.shazan.airbridge.phone.unlock.PhoneUnlock.Plan
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.math.BigInteger
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.util.Base64

class PhoneUnlockTest {
    private val swipeLocked = Lock(screenOn = false, keyguard = true, needsCredential = false)
    private val secureLocked = Lock(screenOn = true, keyguard = true, needsCredential = true)
    private val open = Lock(screenOn = true, keyguard = false, needsCredential = false)

    private fun newP256KeyPair(): KeyPair =
        KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }.generateKeyPair()

    private fun toUnsigned32(v: BigInteger): ByteArray {
        val b = v.toByteArray()
        val out = ByteArray(32)
        if (b.size <= 32) System.arraycopy(b, 0, out, 32 - b.size, b.size)
        else System.arraycopy(b, b.size - 32, out, 0, 32)
        return out
    }

    private fun x963PublicKeyB64(kp: KeyPair): String {
        val pub = kp.public as ECPublicKey
        val out = ByteArray(65)
        out[0] = 0x04
        System.arraycopy(toUnsigned32(pub.w.affineX), 0, out, 1, 32)
        System.arraycopy(toUnsigned32(pub.w.affineY), 0, out, 33, 32)
        return Base64.getEncoder().encodeToString(out)
    }

    private fun signProof(kp: KeyPair, reqId: String, nonce: String): String {
        val sig = Signature.getInstance("SHA256withECDSA")
        sig.initSign(kp.private)
        sig.update(UnlockProof.payload(reqId, nonce))
        return Base64.getEncoder().encodeToString(sig.sign())
    }

    @Test fun switchedOffNeverActs() {
        assertEquals(Plan.NOT_ALLOWED, PhoneUnlock.plan(false, true, secureLocked))
        assertEquals(Plan.NOT_ALLOWED, PhoneUnlock.plan(false, false, open))
    }

    @Test fun alreadyOpenIsDone() = assertEquals(Plan.ALREADY_OPEN, PhoneUnlock.plan(true, true, open))

    @Test fun secureLockWithEnrolledCredentialOpens() =
        assertEquals(Plan.OPEN, PhoneUnlock.plan(true, true, secureLocked))

    @Test fun secureLockWithoutEnrollmentAsksToEnroll() =
        assertEquals(Plan.NEEDS_ENROLL, PhoneUnlock.plan(true, false, secureLocked))

    @Test fun swipeOnlyKeyguardOpensWithoutEnrollment() =
        assertEquals(Plan.OPEN, PhoneUnlock.plan(true, false, swipeLocked))

    @Test fun screenOffWithoutKeyguardStillWakes() =
        assertEquals(Plan.OPEN, PhoneUnlock.plan(true, true, Lock(screenOn = false, keyguard = false, needsCredential = false)))

    @Test fun theStateSaysWhichLockIsUp() {
        fun what(l: Lock, app: Boolean) = PhoneUnlock.stateMessage(true, true, true, app, l).optString("what", "")
        assertEquals("app", what(open, app = true))
        assertEquals("screen", what(secureLocked, app = false))
        assertEquals("off", what(swipeLocked, app = false))
        assertEquals("", what(open, app = false))
    }

    @Test fun screenOffThenWakeToKeyguardTransitionsToOpenableScreenStateWithNonce() {
        val nonce = UnlockProof.generateNonce()
        val offUnsecured = Lock(screenOn = false, keyguard = false, needsCredential = false)
        val offLocked = Lock(screenOn = false, keyguard = true, needsCredential = true)
        val wokeLocked = Lock(screenOn = true, keyguard = true, needsCredential = true)

        val m0 = PhoneUnlock.stateMessage(allowed = true, hasScreen = true, hasApps = false, appLock = false, l = offUnsecured, nonce = nonce)
        assertTrue(m0.getBoolean("locked"))
        assertEquals("off", m0.optString("what"))
        assertEquals(nonce, m0.optString("nonce"))

        val m1 = PhoneUnlock.stateMessage(allowed = true, hasScreen = true, hasApps = false, appLock = false, l = offLocked, nonce = nonce)
        assertTrue(m1.getBoolean("locked"))
        assertTrue(m1.getBoolean("ready"))
        assertEquals("off", m1.optString("what"))
        assertEquals(nonce, m1.optString("nonce"))

        val m2 = PhoneUnlock.stateMessage(allowed = true, hasScreen = true, hasApps = false, appLock = false, l = wokeLocked, nonce = nonce)
        assertTrue(m2.getBoolean("locked"))
        assertTrue(m2.getBoolean("ready"))
        assertEquals("screen", m2.optString("what"))
        assertEquals(nonce, m2.optString("nonce"))
    }

    @Test fun stateMessageIncludesNonceOnlyWhenLocked() {
        val nonce = UnlockProof.generateNonce()
        assertEquals(nonce, PhoneUnlock.stateMessage(true, true, true, false, secureLocked, nonce = nonce).optString("nonce"))
        assertEquals(nonce, PhoneUnlock.stateMessage(true, true, true, true, open, nonce = nonce).optString("nonce"))
        assertFalse(PhoneUnlock.stateMessage(true, true, true, false, open, nonce = nonce).has("nonce"))
        assertFalse(PhoneUnlock.stateMessage(true, true, true, false, secureLocked, nonce = null).has("nonce"))
    }

    @Test fun generateNonceProducesUnique16ByteBase64Values() {
        val n1 = UnlockProof.generateNonce()
        val n2 = UnlockProof.generateNonce()
        assertNotEquals(n1, n2)
        assertEquals(16, Base64.getDecoder().decode(n1).size)
        assertEquals(16, Base64.getDecoder().decode(n2).size)
    }

    @Test fun validP256ProofVerifiesAndPinsKey() {
        val kp = newP256KeyPair()
        val pk = x963PublicKeyB64(kp)
        val reqId = "req-1234"
        val nonce = UnlockProof.generateNonce()
        val sig = signProof(kp, reqId, nonce)

        assertTrue(UnlockProof.verify(pk, sig, reqId, nonce))
        val res = UnlockProof.checkRequest(pk, sig, reqId, activeNonce = nonce, pinnedPkB64 = null)
        assertEquals(UnlockProof.Check.Allow(newPin = pk), res)
    }

    @Test fun wrongNonceReplayRejected() {
        val kp = newP256KeyPair()
        val pk = x963PublicKeyB64(kp)
        val reqId = "req-replay"
        val nonce1 = UnlockProof.generateNonce()
        val nonce2 = UnlockProof.generateNonce()
        val sig = signProof(kp, reqId, nonce1)

        assertFalse(UnlockProof.verify(pk, sig, reqId, nonce2))
        assertTrue(UnlockProof.checkRequest(pk, sig, reqId, activeNonce = nonce2, pinnedPkB64 = pk) is UnlockProof.Check.Reject)
        assertTrue(UnlockProof.checkRequest(pk, sig, reqId, activeNonce = null, pinnedPkB64 = pk) is UnlockProof.Check.Reject)
        assertTrue(UnlockProof.checkRequest(pk, sig, "different-id", activeNonce = nonce1, pinnedPkB64 = pk) is UnlockProof.Check.Reject)
    }

    @Test fun wrongKeyRejected() {
        val kpA = newP256KeyPair()
        val kpB = newP256KeyPair()
        val pkA = x963PublicKeyB64(kpA)
        val pkB = x963PublicKeyB64(kpB)
        val reqId = "req-wrong-key"
        val nonce = UnlockProof.generateNonce()

        // Signature from key B presented with public key A fails verification.
        val sigFromB = signProof(kpB, reqId, nonce)
        assertFalse(UnlockProof.verify(pkA, sigFromB, reqId, nonce))
        assertTrue(UnlockProof.checkRequest(pkA, sigFromB, reqId, activeNonce = nonce, pinnedPkB64 = null) is UnlockProof.Check.Reject)

        // Valid self-consistent proof from key B is rejected when key A is pinned for this peer.
        val pinnedReject = UnlockProof.checkRequest(pkB, sigFromB, reqId, activeNonce = nonce, pinnedPkB64 = pkA)
        assertEquals(UnlockProof.Check.Reject("key_mismatch"), pinnedReject)
    }

    @Test fun tamperedSignatureAndMalformedKeyRejected() {
        val kp = newP256KeyPair()
        val pk = x963PublicKeyB64(kp)
        val reqId = "req-tamper"
        val nonce = UnlockProof.generateNonce()
        val sigBytes = Base64.getDecoder().decode(signProof(kp, reqId, nonce))
        sigBytes[sigBytes.lastIndex] = (sigBytes.last().toInt() xor 0x01).toByte()
        val tamperedSig = Base64.getEncoder().encodeToString(sigBytes)

        assertFalse(UnlockProof.verify(pk, tamperedSig, reqId, nonce))
        assertTrue(UnlockProof.checkRequest(pk, tamperedSig, reqId, activeNonce = nonce, pinnedPkB64 = null) is UnlockProof.Check.Reject)
        assertFalse(UnlockProof.verify(pk, "not-valid-base64!!!", reqId, nonce))

        // Compressed key (33 bytes) or wrong prefix must be rejected.
        val shortKey = Base64.getEncoder().encodeToString(ByteArray(33) { 0x02 })
        assertNull(UnlockProof.decodePublicKey(shortKey))
        val badPrefix = Base64.getDecoder().decode(pk).apply { this[0] = 0x02 }
        assertNull(UnlockProof.decodePublicKey(Base64.getEncoder().encodeToString(badPrefix)))
    }

    @Test fun keyPinningEnforcedAndRejectsUnsignedDowngrade() {
        val kp = newP256KeyPair()
        val pk = x963PublicKeyB64(kp)

        // 1. First valid proof pins the key.
        val n1 = UnlockProof.generateNonce()
        val first = UnlockProof.checkRequest(pk, signProof(kp, "r1", n1), "r1", activeNonce = n1, pinnedPkB64 = null)
        assertEquals(UnlockProof.Check.Allow(newPin = pk), first)

        // 2. Subsequent valid proof with the pinned key succeeds without re-pinning.
        val n2 = UnlockProof.generateNonce()
        val second = UnlockProof.checkRequest(pk, signProof(kp, "r2", n2), "r2", activeNonce = n2, pinnedPkB64 = pk)
        assertEquals(UnlockProof.Check.Allow(newPin = null), second)

        // 3. Unsigned downgrade attempt from an already-pinned peer is rejected.
        val downgrade = UnlockProof.checkRequest(null, null, "r3", activeNonce = n2, pinnedPkB64 = pk)
        assertEquals(UnlockProof.Check.Reject("proof_required"), downgrade)

        // 4. After unpairing/re-enrolling clears the pin (pinnedPk = null), a new key can pin cleanly.
        val kp2 = newP256KeyPair()
        val pk2 = x963PublicKeyB64(kp2)
        val n3 = UnlockProof.generateNonce()
        val repinned = UnlockProof.checkRequest(pk2, signProof(kp2, "r4", n3), "r4", activeNonce = n3, pinnedPkB64 = null)
        assertEquals(UnlockProof.Check.Allow(newPin = pk2), repinned)
    }

    @Test fun backwardCompatibleUnsignedPeerAllowed() {
        // Windows Hello / Linux fprintd / older Mac or iOS build with no pinned SE key.
        val unsigned = UnlockProof.checkRequest(null, null, "r-win", activeNonce = UnlockProof.generateNonce(), pinnedPkB64 = null)
        assertEquals(UnlockProof.Check.Allow(newPin = null), unsigned)

        // Partial proof (only pk or only sig) is always rejected.
        val kp = newP256KeyPair()
        val pk = x963PublicKeyB64(kp)
        val nonce = UnlockProof.generateNonce()
        val sig = signProof(kp, "r-partial", nonce)
        assertEquals(
            UnlockProof.Check.Reject("incomplete_proof"),
            UnlockProof.checkRequest(pk, null, "r-partial", activeNonce = nonce, pinnedPkB64 = null),
        )
        assertEquals(
            UnlockProof.Check.Reject("incomplete_proof"),
            UnlockProof.checkRequest(null, sig, "r-partial", activeNonce = nonce, pinnedPkB64 = null),
        )
    }
}
