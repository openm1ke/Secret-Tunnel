package dev.secrettunnel.android

/** Worker-owned. elapsedRealtime includes sleep; Handler delays do not wake the CPU. */
internal class ResumePolicy(private val minimumPauseMs: Long = 90_000) {
    enum class Cause { MONITOR_PAUSE, ANDROID_IDLE }
    data class Resume(val cause: Cause, val durationMs: Long)

    private var lastCompleted: Long? = null
    private var idleSince: Long? = null
    private var pending: Resume? = null

    fun observe(now: Long, idle: Boolean, canResume: Boolean): Resume? {
        lastCompleted?.let { previous ->
            val gap = (now - previous).coerceAtLeast(0)
            if (gap >= minimumPauseMs && pending == null) {
                pending = Resume(Cause.MONITOR_PAUSE, gap)
            }
        }
        if (idle) {
            if (idleSince == null) idleSince = now
        } else {
            idleSince?.let { since ->
                val duration = (now - since).coerceAtLeast(0)
                if (duration >= minimumPauseMs) pending = Resume(Cause.ANDROID_IDLE, duration)
            }
            idleSince = null
        }
        // Maintenance windows must not reconnect an idle phone repeatedly.
        if (idle || !canResume) return null
        return pending.also { pending = null }
    }

    fun completed(now: Long) { lastCompleted = now }

    fun connected(now: Long, idle: Boolean) {
        pending = null
        lastCompleted = now
        idleSince = if (idle) now else null
    }
}
