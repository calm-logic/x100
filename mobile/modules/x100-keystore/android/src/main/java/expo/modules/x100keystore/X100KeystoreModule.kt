package expo.modules.x100keystore

import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import android.util.Base64
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.spec.ECGenParameterSpec

private const val PROVIDER = "AndroidKeyStore"

class X100KeystoreModule : Module() {
    override fun definition() = ModuleDefinition {
        Name("X100Keystore")

        AsyncFunction("createKey") { alias: String ->
            val generator = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, PROVIDER)
            generator.initialize(
                KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN)
                    .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                    .setDigests(KeyProperties.DIGEST_SHA256)
                    .build()
            )
            val pair = generator.generateKeyPair()
            mapOf(
                "publicKey" to Base64.encodeToString(pair.public.encoded, Base64.NO_WRAP),
                "hardware" to (if (isHardware(alias)) "hardware" else "software")
            )
        }

        AsyncFunction("hasKey") { alias: String ->
            keyStore().containsAlias(alias)
        }

        AsyncFunction("deleteKey") { alias: String ->
            keyStore().deleteEntry(alias)
        }

        AsyncFunction("sign") { alias: String, messageBase64: String ->
            val key = keyStore().getKey(alias, null) as PrivateKey
            val signer = Signature.getInstance("SHA256withECDSA")
            signer.initSign(key)
            signer.update(Base64.decode(messageBase64, Base64.DEFAULT))
            Base64.encodeToString(signer.sign(), Base64.NO_WRAP)
        }
    }

    private fun keyStore(): KeyStore = KeyStore.getInstance(PROVIDER).apply { load(null) }

    private fun isHardware(alias: String): Boolean {
        val key = keyStore().getKey(alias, null) as PrivateKey
        val info = KeyFactory.getInstance(key.algorithm, PROVIDER).getKeySpec(key, KeyInfo::class.java)
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            info.securityLevel != KeyProperties.SECURITY_LEVEL_SOFTWARE
        } else {
            @Suppress("DEPRECATION")
            info.isInsideSecureHardware
        }
    }
}
