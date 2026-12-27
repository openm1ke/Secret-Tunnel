package dev.secrettunnel.android

import java.io.File

private val temporaryKey = Regex("""ssh-(route|setup|unlock|device)-[0-9]+\.runtime""")

/** Process death skips the writers' finally blocks. Never sweep a live session. */
internal fun removeStaleSshKeys(cache: File, files: File) {
    cache.listFiles()?.forEach { file ->
        if (temporaryKey.matches(file.name) && file.isFile) file.delete()
    }
    for (name in listOf("ssh-key.runtime", "enrollment-key.runtime", "device-key.runtime")) {
        val file = File(files, name)
        if (file.isFile) file.delete()
    }
}
