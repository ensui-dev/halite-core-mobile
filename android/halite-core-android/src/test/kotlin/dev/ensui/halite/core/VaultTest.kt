package dev.ensui.halite.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** The generated bindings against the real Rust library (the desktop build, through JNA). */
class VaultTest {
    @get:Rule val tmp = TemporaryFolder()

    private val link = "otpauth://totp/GitHub:me@example.net?secret=JBSWY3DPEHPK3PXP&issuer=GitHub"
    private val passphrase = "correct horse battery staple"

    @Test fun createLockAndUnlock() {
        val store = VaultStore(tmp.root.resolve("vault").path)
        val key = newDataKey()
        val vault = store.create(key, "wrapped by the Keystore".toByteArray())
        val id = vault.addLink(link.toByteArray())
        assertEquals(BackupNeed.FIRST, vault.backupNeed())
        assertEquals("GitHub", vault.accounts("").single().title)
        // RFC 6238's time step at 59 s, for this secret.
        assertEquals(id, vault.codes(59uL).single().id)

        vault.lock()
        assertTrue(vault.isLocked())
        assertThrows(CoreException.Locked::class.java) { vault.accounts("") }

        val again = store.open(store.wrappedKey().let { key })
        assertEquals(1, again.accounts("git").size)
        assertThrows(CoreException.WrongKeyOrDamaged::class.java) { store.open(newDataKey()) }
    }

    @Test fun backupAndRestore() {
        val vault = VaultStore(tmp.root.resolve("a").path).create(newDataKey(), byteArrayOf(1))
        vault.addLink(link.toByteArray())
        val file = vault.backup(passphrase.toByteArray())
        vault.backupDone()
        assertThrows(CoreException.WrongPassphrase::class.java) { openBackup(file, "not the passphrase".toByteArray()) }
        val contents = openBackup(file, passphrase.toByteArray())
        assertEquals(1u, contents.count())
        val restored = VaultStore(tmp.root.resolve("b").path).createRestored(newDataKey(), byteArrayOf(2), contents)
        assertEquals(BackupNeed.NONE, restored.backupNeed())
        assertThrows(CoreException.InvalidLink::class.java) { restored.addLink("https://example.net".toByteArray()) }
    }
}
