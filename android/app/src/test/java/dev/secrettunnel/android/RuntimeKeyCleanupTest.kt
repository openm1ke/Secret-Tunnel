package dev.secrettunnel.android

import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class RuntimeKeyCleanupTest {
    @get:Rule val temp = TemporaryFolder()

    @Test fun startupRemovesOnlyAbandonedKeyFiles() {
        val cache = temp.newFolder("cache")
        val files = temp.newFolder("files")
        val stale = listOf("setup", "device", "unlock", "route").map {
            File.createTempFile("ssh-$it-", ".runtime", cache)
        } + listOf("ssh-key.runtime", "enrollment-key.runtime", "device-key.runtime").map {
            File(files, it)
        }
        val nested = File(cache, "ssh-route-42.runtime").apply { mkdir() }
        val keep = listOf(
            File(cache, "ssh-setup-agent-123.tar.gz"), File(cache, "ssh-other-42.runtime"),
            File(cache, "ssh-route-custom.runtime"), File(files, "ssh-route-123.runtime"),
            File(nested, "ssh-device-123.runtime"), File(files, "profile.json")
        )
        (stale + keep).forEach { it.writeText("fixture") }
        repeat(2) { removeStaleSshKeys(cache, files) }
        assertTrue(stale.none { it.exists() })
        assertTrue(keep.all { it.readText() == "fixture" })
    }
}
