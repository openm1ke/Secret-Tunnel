package dev.secrettunnel.android

object NativeBridge:CoreNativeTransport {
    internal const val ESTABLISHED_HEARTBEAT_TIMEOUT = 3
    external fun configureFailover(enabled:Boolean)
    external fun failoverEvent(kind:Int,now:Long,retryable:Boolean):Int
    external fun verifyRoute():String
    private val loadError = try {
        System.loadLibrary("secret_tunnel_android")
        null
    } catch (error: LinkageError) {
        error
    }

    internal fun requireAvailable() {
        loadError?.let { throw IllegalStateException("Не удалось загрузить SSH: ${it.message}", it) }
    }

    override external fun serverApi(config:String,request:String,archive:String):String
    override external fun terminalApi(config:String,request:String):String
    override external fun recoveryPolicy(request:String):String
    override external fun sessionApi(request:String,service:Any?):String
    override external fun sessionObserve(callback:Any):Long
    override external fun sessionUnobserve(handle:Long)
    fun start(config:String,service:TunnelVpnService):String=runCatching{TunnelApi.start(config,service)}.exceptionOrNull()?.message.orEmpty()
    override external fun driveObserve(root: String, callback: Any): Long
    override external fun driveUnobserve(handle: Long)
    override external fun driveApi(config: String, root: String, request: String): String
    external fun drive(config: String, request: String, root: String): String
    external fun terminalOpen(config:String, request:String):String
    external fun terminalAction(request:String):String
    external fun serverMonitor(config: String, includeUpdates: Boolean): String
    external fun driveControl(root: String, request: String): String
    external fun driveTransfer(config: String, root: String, generation: Long): String
    external fun driveProgress(cancel: Boolean): String
    external fun hosting(request: String, cacheDir: String, vpnActive: Boolean): String
    external fun probe(config: String): String
    fun checkServer(config:String):String=runCatching{org.json.JSONObject().put("ok",true).put("summary",TunnelApi.check(config)).toString()}.getOrElse{org.json.JSONObject().put("ok",false).put("error",it.message.orEmpty()).toString()}
    external fun manageAgent(config: String, version: String, archivePath: String): String
    external fun verifyRelease(sums: String, signature: String, version: String): String
    external fun verifyReleaseFile(path: String, version: String, name: String): String
    external fun deviceAccess(config: String, request: String, installationDir: String = ""): String
    external fun generateKey(): String
    external fun keyState(path: String): String
    external fun keyUnlock(path: String, phrase: CharArray): String
    external fun keyForget(fingerprint: String): String
    external fun registerKey(config: String, publicKey: String): String
    external fun enrollPassword(config: String, password: String): String
    external fun transferExport(document: String): String
    external fun transferUnlock(payload: String, code: String, preview: Boolean, installationDir: String = ""): String
    external fun cancel()
    fun stop(){TunnelApi.stop()}
    fun status():String=TunnelApi.status().details.toString()
    external fun checkConnection(): String
    external fun trafficTotals(): LongArray
    external fun observations(action: String, reveal: Boolean): String
    external fun observationToken(): Long
    external fun observeVpn(session: Long, token: Long, rows: String)
}
