package sample

import dev.secrettunnel.android.*
import java.util.UUID

// Call on a worker, with a pinned endpoint from the host credential store.
fun inspect(endpoint:String):MonitorSnapshot {
    val api=ServerApi(NativeBridge)
    return api.inspect(endpoint,UUID.randomUUID().toString().replace("-",""),false)
}
fun diagnostics():CoreDiagnostics=ServerApi(NativeBridge).diagnostics()
