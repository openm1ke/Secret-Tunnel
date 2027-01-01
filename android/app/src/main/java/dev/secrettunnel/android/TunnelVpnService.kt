package dev.secrettunnel.android

import android.app.*
import android.content.ComponentName
import android.content.Intent
import android.content.ServiceConnection
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.LinkProperties
import android.net.VpnService
import android.os.*
import org.json.JSONObject
import java.io.File
import java.net.InetAddress
import java.net.InetSocketAddress
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

class TunnelVpnService : VpnService() {
    private val languageChanged = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        if (key == "language") main.post {
            getSystemService(NotificationManager::class.java).createNotificationChannel(
                NotificationChannel(CHANNEL, tr("SSH-туннель"), NotificationManager.IMPORTANCE_LOW))
            notifyState()
        }
    }
    companion object {
        private val packetEngineError by lazy {
            try {
                System.loadLibrary("hev-socks5-tunnel")
                null
            } catch (error: LinkageError) {
                error
            }
        }
        @Volatile var phase = "Остановлен"
        @Volatile var detail = ""
        @Volatile var active = false
        @Volatile internal var nativeStatusAvailable = false
            private set
        @Volatile internal var interceptionActive = false
            private set
        @Volatile internal var awaitingUnlock = false
            private set
        @Volatile internal var systemAlwaysOn = false
            private set
        @Volatile internal var systemLockdown = false
            private set
        @Volatile internal var nextRouteAttemptAt=0L
            private set
        @Volatile internal var appliedApps: AppliedApps? = null
            private set
        @Volatile var protectedCount = 0
            private set
        @Volatile var connectedSocksPort: Int? = null
            private set
        @Volatile internal var connectedRoute: List<String> = emptyList()
            private set
        @Volatile internal var routeTarget: List<String> = emptyList()
            private set
        val traffic=TrafficHistory()
        @Volatile internal var appTraffic: AppTrafficAccounting? = null
            private set
        /** Where the tunnel comes out, asked through it after connecting. */
        @Volatile var exitIp = ""
        @Volatile var exitCountry = ""
        /** The session being written to the statistics, while connected. */
        @Volatile var sessionId: String? = null
        // The dashboard clock must not jump if Android adjusts wall time mid-session.
        @Volatile internal var sessionBeganAt: Long? = null
            private set
        private const val CHANNEL = "ssh-tunnel"
        private const val NOTICE = 1080
        internal const val ACTION_CONNECT = "dev.secrettunnel.android.CONNECT"
        internal const val ACTION_STOP = "STOP"
    }
    external fun TProxyStartService(configPath: String, fd: Int, priorityUdpPort: Int, reusedTun: Boolean): Boolean
    external fun TProxyStopService(): Boolean
    external fun TProxyIsRunning(): Boolean
    external fun TProxyGetStats(): LongArray
    external fun TProxySetAccounting(enabled: Boolean)
    external fun TProxyDrainTraffic(): ByteArray?
    private val worker = Executors.newSingleThreadExecutor()
    private var sampling = Executors.newSingleThreadScheduledExecutor()
    private val stopping = AtomicBoolean(false)
    private val started = AtomicBoolean(false)
    @Volatile private var enginesReady = false
    private var tun: ParcelFileDescriptor? = null
    // A replacement may reuse the same numeric descriptor. Track the interface lifetime.
    private var tunStarted = false
    private val main = Handler(Looper.getMainLooper())
    private val recovery=RecoveryPolicy()
    private var resume = ResumePolicy()
    private val power by lazy { getSystemService(PowerManager::class.java) }
    private val battery by lazy { getSystemService(BatteryManager::class.java) }
    private var recoveryEvent: RecoveryEvent? = null
    private var recoveryStartedAt = 0L
    private var underlying = UnderlyingNetworkTracker<Network>()
    @Volatile private var transportLink: UnderlyingNetworkTracker.Link<Network>? = null
    private var recoveryLink: UnderlyingNetworkTracker.Link<Network>? = null
    @Volatile private var prepared = false
    private var polling = false // Main-handler owned.
    private var systemLaunch = false
    // Main-thread command ordering. A later Stop or revocation cancels a queued start.
    private var pendingStart: Intent? = null
    @Volatile private var revoked = false
    private val connectivity by lazy { getSystemService(ConnectivityManager::class.java) }
    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) { main.post(networkWatch) }
        override fun onLost(network: Network) {
            // A loss and a return can both arrive before the next reconciliation.
            if (prepared && !stopping.get() && underlying.lost(network)) wakeRecovery()
            main.post(networkWatch)
        }
        override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
            if (prepared && !stopping.get() && network == underlying.currentLink()?.network) {
                main.post(networkWatch)
            }
        }
        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
            main.post(networkWatch)
        }
    }
    private val networkWatch = object : Runnable {
        override fun run() {
            if (!prepared || stopping.get()) return
            // Reconcile outside callbacks and independently of a blocking SSH attempt.
            val network = connectivity.activeNetwork
            val capabilities = network?.let(connectivity::getNetworkCapabilities)
            if (network != null && capabilities != null &&
                !capabilities.hasTransport(NetworkCapabilities.TRANSPORT_VPN) &&
                capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) {
                val addresses = connectivity.getLinkProperties(network)?.linkAddresses.orEmpty()
                    .map { it.address }
                    .filterNot { it.isLoopbackAddress || it.isLinkLocalAddress || it.isAnyLocalAddress || it.isMulticastAddress }
                    .mapNotNull { it.hostAddress }.toSet()
                if (underlying.available(network, SystemClock.elapsedRealtime(), addresses)) {
                    android.util.Log.i("SecretTunnelNetwork", "default_available handle=${network.networkHandle}")
                    wakeRecovery()
                }
            } else {
                underlying.currentLink()?.let {
                    if (underlying.lost(it.network)) {
                        android.util.Log.i("SecretTunnelNetwork", "default_lost handle=${it.network.networkHandle}")
                        wakeRecovery()
                    }
                }
            }
            main.removeCallbacks(this)
            main.postDelayed(this, underlying.watchDelay())
        }
    }
    private val diagnostics = TransportDiagnostics.Sampler()
    private var capturedPackages: Set<String> = emptySet()
    private var session:TunnelSession?=null
    @Volatile private var routeRevision=0
    private var routeAttempt=false
    private var backupActive=false
    private var samplingStarted=false
    private val pathProbes=RouteProbePolicy()
    private fun activeRoute():List<SshEndpoint> {
        val current=checkNotNull(session)
        return if(backupActive)checkNotNull(current.backupRoute) else current.route
    }
    @Volatile private var observationSession=0L
    private var newSession = true
    private var verifyExit = false
    private var appGames: Map<Int,Boolean> = emptyMap()
    @Volatile private var appPorts: Map<Int,Int> = emptyMap()

    // Called by the packet engine while the UDP flow still has its original endpoints.
    @Suppress("unused")
    fun priorityUdpPort(addresses: ByteArray, localPort: Int, remotePort: Int): Int {
        val ports = appPorts
        if (Build.VERSION.SDK_INT < 29 || ports.isEmpty()) return 0
        val size = addresses.size / 2
        return runCatching {
            val local = InetSocketAddress(InetAddress.getByAddress(addresses.copyOfRange(0, size)), localPort)
            val remote = InetSocketAddress(InetAddress.getByAddress(addresses.copyOfRange(size, addresses.size)), remotePort)
            ports[connectivity.getConnectionOwnerUid(android.system.OsConstants.IPPROTO_UDP, local, remote)] ?: 0
        }.getOrDefault(0)
    }
    // Flows refused by either multiplexer end in the current SSH session.
    private var reportedRejections=0L
    private var sessionStarted=0L
    private var sessionBaseline=longArrayOf(0,0)
    private var sessionSavedAt=0L
    /** Saves this session's totals and per-app traffic to the statistics. */
    private fun recordSession(active:Boolean){
        val id=sessionId?:return
        val current=session?:return
        val totals=runCatching{NativeBridge.trafficTotals()}.getOrNull()?:return
        val apps=appTraffic?.entries.orEmpty().filter{it.down>0||it.up>0}.map{AppUsage(it.name,it.down,it.up)}
        val names=activeRoute().map{it.profile.name}
        runCatching{SessionHistory.save(this,SessionRecord(id,sessionStarted,System.currentTimeMillis()/1000,names.last(),
            if(names.size>1)names else emptyList(),exitCountry,(totals[0]-sessionBaseline[0]).coerceAtLeast(0),
            (totals[1]-sessionBaseline[1]).coerceAtLeast(0),apps,active))}
        sessionSavedAt=SystemClock.elapsedRealtime()
        if (!active) { sessionId = null; sessionBeganAt = null }
    }
    private var ipv6Forwarding = false
    private fun readyDetail()="TCP и UDP · ${if(ipv6Forwarding)"IPv4/IPv6" else "IPv4"} · приложений: ${capturedPackages.size}"+
        if(reportedRejections>0)" · отказов по лимиту: $reportedRejections" else ""
    private fun wakeRecovery() {
        connectedSocksPort = null
        interceptionActive = false
        NativeBridge.cancel()
        main.removeCallbacks(monitor)
        main.post(monitor)
    }
    // Owned by the recovery worker. While the screen is off, use the core's
    // exit event for SSH and retain a bounded watchdog for the packet engine.
    private var exitEvents: CoreSessionEvents? = null
    private var checkAfterPoll = false // Main handler only.
    private val failureNotified = AtomicBoolean()
    private var pausedInIdle = false // Recovery worker only.

    private fun onCoreFailure() {
        if (!prepared || stopping.get() || !interceptionActive) return
        failureNotified.set(true)
        if (polling) {
            checkAfterPoll = true
        } else {
            main.removeCallbacks(monitor)
            main.post(monitor)
        }
    }

    private fun monitorDelay(now: Long): Long {
        val delay = recovery.delay(now)
        if (!canSlowMonitor(delay, interceptionActive, recovery.failures, recovery.needsUser,
                power.isInteractive, session?.backupRoute != null) || stopping.get()) {
            exitEvents?.close()
            exitEvents = null
            // A paused engine needs no faster polling than a healthy screen-off session.
            return if (pausedInIdle && delay == 1000L) 2500L else delay
        }
        if (exitEvents == null) {
            exitEvents = runCatching {
                CoreSessionEvents { if (it.phase == CorePhase.FAILED) onCoreFailure() }
            }.getOrNull()
        }
        return if (exitEvents == null) delay else 2500L
    }

    private val monitor = object : Runnable {
        override fun run() {
            if (!prepared || stopping.get() || worker.isShutdown || polling) return
            updateSystemMode()
            polling = true
            worker.execute {
                val link = underlying.currentLink()
                val now = SystemClock.elapsedRealtime()
                try {
                    if (!stopping.get()) {
                        recoverTunnel(link, now)
                    }
                } catch (error: Exception) {
                    if (!stopping.get() && link === underlying.currentLink()) {
                        val reason = error.message.orEmpty()
                        val now=SystemClock.elapsedRealtime()
                        val nextBackup=NativeBridge.failoverEvent(if(routeAttempt)1 else 0,now,!RecoveryPolicy.terminal(error))==1
                        selectRoute(nextBackup)
                        recovery.failed(error, now)
                        nextRouteAttemptAt=recovery.nextAttemptAt
                        beginRecovery("startup", error = reason)
                        saveRecovery(checkNotNull(recoveryEvent).copy(
                            attempts = maxOf(1, checkNotNull(recoveryEvent).attempts),
                            result = if (recovery.needsUser) "needs_user" else "retrying",
                            error = checkNotNull(recoveryEvent).error.ifBlank { reason.take(500) }))
                        if (recovery.needsUser && tun == null) {
                            failStart(reason)
                        } else {
                            val next = if (recovery.needsUser) "Проверьте настройки SSH или VPN." else "Повторим подключение автоматически."
                            setState("Ошибка соединения", "${ConnectionMessages.describe(reason)}\n$next", blocked = true)
                        }
                    }
                } finally {
                    // Exclude time spent connecting from the next suspension gap.
                    resume.completed(SystemClock.elapsedRealtime())
                    val delay = monitorDelay(SystemClock.elapsedRealtime())
                    main.post {
                        polling = false
                        val urgent = checkAfterPoll && interceptionActive
                        checkAfterPoll = false
                        if (prepared && !stopping.get()) {
                            main.removeCallbacks(this)
                            main.postDelayed(this, if (urgent) 0L else underlying.pollDelay(link, now, SystemClock.elapsedRealtime(), delay))
                        }
                    }
                }
            }
        }
    }
    private fun selectRoute(nextBackup: Boolean) {
        if (nextBackup == backupActive) return
        recordSession(false)
        backupActive = nextBackup
        routeRevision++
        routeTarget = activeRoute().map { it.profile.name }
        exitIp = ""
        exitCountry = ""
    }

    private fun recoverTunnel(link: UnderlyingNetworkTracker.Link<Network>?, now: Long) {
        routeAttempt=false
        val idle = power.isDeviceIdleMode
        val canResume = power.isInteractive || battery.isCharging
        val wake = resume.observe(now, idle, canResume)
        val verifyFailure = failureNotified.getAndSet(false)
        if (idle && !canResume) {
            // Doze can outlive the SSH session. Retire a dead reader without
            // replacing the UID routes or spending a retry in a blocked network.
            // Recheck delayed callbacks against the current session on the worker.
            if (!pausedInIdle && sessionId != null && !recovery.needsUser && transportLink != null) {
                val changed = transportLink !== link
                val checkSsh = verifyFailure || exitEvents == null
                if (changed || !TProxyIsRunning() || (checkSsh && !TunnelApi.status(monitor = true).running)) {
                    pausedInIdle = true
                    beginRecovery(if (changed) "network" else "resume")
                    pauseForwarding("Туннель возобновляется после сна. Запустите тест после восстановления.")
                    setState("Восстановление", "Возобновляем туннель после сна Android.", blocked = true)
                }
            }
            return
        }
        pausedInIdle = false
        if (wake != null && !recovery.needsUser && transportLink != null) {
            val previousError = TunnelApi.status().details.optString("error")
            beginRecovery("resume", wake, previousError)
            setState("Восстановление", "Возобновляем туннель после сна Android.", blocked = true)
            pauseForwarding("Туннель возобновляется после сна. Запустите тест после восстановления.")
            stopSsh()
        }
        if (link !== recoveryLink) {
            if (!recovery.needsUser) recovery.reset()
            recoveryLink = link
        }
        val networkAction = underlying.action(now)
        if (link == null || networkAction == UnderlyingNetworkTracker.Action.WAIT ||
            networkAction == UnderlyingNetworkTracker.Action.OFFLINE) {
            if (sessionId != null && !recovery.needsUser) {
                beginRecovery("network")
                saveRecovery(checkNotNull(recoveryEvent).copy(result = "waiting_network"))
            }
            pauseForwarding("Сеть изменилась. Запустите тест после восстановления туннеля.")
            stopSsh()
            if (recovery.needsUser) return
            if (link == null) setState("Ожидание сети", "Ждём доступную сеть для SSH.", blocked = true)
            else setState("Смена сети", "Ждём, пока Android переключит сеть.", blocked = true)
            return
        }
        if (recovery.needsUser) return
        val observed = TunnelApi.status(monitor = !diagnostics.due(now))
        val status = observed.details
        val sshReady = transportLink === link && status.optBoolean("running")
        val engineReady = TProxyIsRunning()
        if (!sshReady || !engineReady) {
            if (sessionId != null) beginRecovery(
                if (networkAction == UnderlyingNetworkTracker.Action.RECONNECT) "network" else if (!sshReady) "ssh" else "engine",
                error = status.optString("error"))
            val reason = if (networkAction == UnderlyingNetworkTracker.Action.RECONNECT)
                "Сеть изменилась. Запустите тест после восстановления туннеля."
            else "Туннель временно недоступен. Запустите тест после восстановления."
            pauseForwarding(reason)
            if (!sshReady && RouteProbePolicy.shouldSwitchAfterTimeout(
                    observed.snapshot,
                    currentLink = transportLink === link && isCurrent(link),
                    established = sessionId != null,
                    alternateAvailable = session?.backupRoute != null
                )) {
                selectRoute(NativeBridge.failoverEvent(NativeBridge.ESTABLISHED_HEARTBEAT_TIMEOUT, now, true) == 1)
            }
            if (!sshReady) stopSsh()
        }
        when (recovery.action(now, sshReady, engineReady)) {
            RecoveryPolicy.Action.RECONNECT_SSH -> {
                val state = if (networkAction == UnderlyingNetworkTracker.Action.RECONNECT) "Смена сети"
                    else if (sessionId == null) "Подключение" else "Переподключение"
                setState(state, "Подключаем SSH и серверный агент.", blocked = true)
                if (!isCurrent(link)) return
                countRecoveryAttempt()
                routeAttempt=true
                connectSsh(link)
                routeAttempt=false
                if (!isCurrent(link)) return
                startPacketEngine(link)
                markReady(link)
            }
            RecoveryPolicy.Action.RESTART_ENGINE -> {
                setState("Восстановление", "Перезапускаем обработчик TCP/UDP.", blocked = true)
                countRecoveryAttempt()
                startPacketEngine(link)
                markReady(link)
            }
            RecoveryPolicy.Action.HEALTHY -> {
                NativeBridge.failoverEvent(2,now,true)
                if(session?.backupRoute!=null){
                    if(pathProbes.due(now))NativeBridge.checkConnection()
                    pathProbes.result(status)?.let { error->
                        routeAttempt=true
                        pauseForwarding(error)
                        stopSsh()
                        throw IllegalStateException(error)
                    }
                }
                val nativeLog = File(filesDir, "tun.log")
                if (nativeLog.length() > 1_048_576) java.io.RandomAccessFile(nativeLog, "rw").use { it.setLength(0) }
                val transport = status.optJSONObject("transport")
                transport?.let { diagnostics.sample(now, it) }
                val rejected = (transport?.optLong("rejected") ?: 0L) +
                    (transport?.optJSONObject("server")?.optLong("rejected") ?: 0L)
                if (rejected != reportedRejections) {
                    reportedRejections = rejected
                    setState("Работает", readyDetail())
                }
            }
            RecoveryPolicy.Action.WAIT, RecoveryPolicy.Action.NEEDS_USER -> Unit
        }
    }
    private fun isCurrent(link: UnderlyingNetworkTracker.Link<Network>) =
        !revoked && !stopping.get() && link === underlying.currentLink()

    private fun saveRecovery(event: RecoveryEvent) {
        if (event != recoveryEvent) {
            recoveryEvent = event
            RecoveryDiagnostics.save(this, event)
        }
    }

    private fun beginRecovery(cause: String, wake: ResumePolicy.Resume? = null, error: String = "") {
        val event = recoveryEvent ?: RecoveryEvent(System.currentTimeMillis(), cause).also {
            recoveryStartedAt = SystemClock.elapsedRealtime()
        }
        saveRecovery(event.copy(
            resumeCause = wake?.cause?.name ?: event.resumeCause,
            pauseMs = maxOf(event.pauseMs, wake?.durationMs ?: 0),
            error = event.error.ifBlank { error.take(500) }))
    }

    private fun countRecoveryAttempt() {
        recoveryEvent?.let { saveRecovery(it.copy(attempts = (it.attempts + 1).coerceAtLeast(it.attempts), result = "retrying")) }
    }

    private fun pauseForwarding(reason: String) {
        connectedSocksPort = null
        interceptionActive = false
        SpeedTest.tunnelUnavailable(reason)
        TProxyStopService()
        val guarded = session?.protectedPackages.orEmpty()
        // Keep the same UID routes and TUN through recovery. Replacing the
        // VPN network can expose sockets created during Android's route handover.
        if (tun == null && guarded.isNotEmpty()) establishRoutes(checkNotNull(session).packages, guarded)
    }

    private fun stopSsh() {
        if (transportLink != null) {
            NativeBridge.stop()
            transportLink = null
            if (tun != null) setUnderlyingNetworks(underlyingNetworks())
        }
    }

    private fun setState(state: String, message: String, blocked: Boolean = false) {
        if (stopping.get()) return
        val description = if (blocked && protectedCount > 0) "$message\nТрафик приложений с защитой заблокирован." else message
        if (phase == state && detail == description) return
        phase = state
        detail = description
        notifyState()
    }
    override fun onCreate() {
        super.onCreate()
        getSharedPreferences("tunnel", MODE_PRIVATE).registerOnSharedPreferenceChangeListener(languageChanged)
        connectivity.registerDefaultNetworkCallback(networkCallback,main)
        File(filesDir, "ssh-key.runtime").delete()
        getSystemService(NotificationManager::class.java).createNotificationChannel(NotificationChannel(CHANNEL, tr("SSH-туннель"), NotificationManager.IMPORTANCE_LOW))
    }
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (revoked) return START_NOT_STICKY
        val action = intent?.action
        // Android's VPN start can arrive before isAlwaysOn() recognizes this UID
        // as the running provider. Only the system can start this private service
        // with SERVICE_INTERFACE, and only its managed sessions are sticky.
        if (Build.VERSION.SDK_INT >= 29 && (action == SERVICE_INTERFACE || intent == null)) {
            systemLaunch = true
        }
        updateSystemMode()
        val restart = if (systemAlwaysOn) START_STICKY else START_NOT_STICKY
        if (action == ACTION_STOP) {
            if (!systemAlwaysOn) {
                pendingStart = null
                stopAsync()
            }
            return restart
        }
        val manual = action == ACTION_CONNECT
        if (!manual && !systemAlwaysOn) {
            if (!started.get()) stopSelf(startId)
            return START_NOT_STICKY
        }
        if (stopping.get()) {
            if (!revoked) pendingStart = intent ?: Intent(SERVICE_INTERFACE)
            return restart
        }
        beginStart(manual, intent?.getStringExtra("start_permit"))
        return restart
    }

    private fun beginStart(manual: Boolean, permit: String?) {
        if (started.compareAndSet(false, true)) {
            traffic.clear()
            appTraffic = null
            exitIp = ""; exitCountry = ""; sessionId = null; sessionBeganAt = null
            protectedCount = 0
            active = true; phase = "Подключение"; detail = "Запускаем VPN."
            val notice = notification()
            if (Build.VERSION.SDK_INT >= 34) startForeground(NOTICE, notice, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            else startForeground(NOTICE, notice)
        } else if (!manual || !awaitingUnlock) {
            return
        }
        worker.execute {
            try {
                if (stopping.get() || prepared) return@execute
                // Establish the block before reading keys or validating either route.
                // A failed startup must not tear down a successfully established guard.
                val settings = SettingsStore(this)
                val selected = settings.packages
                require(packageName !in selected) { "Нельзя перехватывать собственный SSH-транспорт" }
                val installed = selected.filterTo(mutableSetOf()) {
                    try { packageManager.getApplicationInfo(it, 0); true }
                    catch (_: PackageManager.NameNotFoundException) { false }
                }
                require(installed.isNotEmpty()) { "Выберите хотя бы одно установленное приложение" }
                val guarded = settings.protectedPackages.intersect(installed)
                if (stopping.get()) return@execute
                // A managed start may have to wait for unlock or fail validation
                // before SSH can run. Capture selected UIDs even without per-app flags.
                val earlyGuard = if (systemAlwaysOn) installed else guarded
                if (earlyGuard.isNotEmpty()) {
                    // Capture the complete session once. Stopped packet forwarding blocks
                    // these UIDs until SSH is ready, including during address-family changes.
                    establishRoutes(installed, guarded, systemAlwaysOn)
                    protectedCount = earlyGuard.size
                }
                val waitForUnlock = DeviceKeyVault(this).enabled && !TunnelStartAuthorization.consume(permit)
                check(!waitForUnlock || systemAlwaysOn) {
                    tr("Подтвердите запуск туннеля отпечатком или кодом устройства.")
                }
                val snapshot = settings.snapshot()
                check(snapshot.packages == selected && snapshot.protectedPackages.intersect(installed) == guarded) {
                    "Изменился список приложений. Повторите подключение."
                }
                require(snapshot.route.all { isTrustedSshPin(it.fingerprint) }) { "Ключ сервера не подтверждён" }
                if (waitForUnlock) {
                    awaitingUnlock = true
                    ConnectionAttempt.clear(this)
                    setState("Ожидаем разблокировку", tr("Подтвердите запуск туннеля отпечатком или кодом устройства."), blocked = true)
                    return@execute
                }
                awaitingUnlock = false
                setState("Подключение", "Запускаем VPN.", blocked = true)
                ConnectionAttempt.mark(this, "Загрузка библиотеки SSH")
                NativeBridge.requireAvailable()
                recovery.reset()
                nativeStatusAvailable = true
                ConnectionAttempt.mark(this, "Загрузка обработчика TCP/UDP")
                packetEngineError?.let {
                    throw IllegalStateException("Не удалось загрузить обработчик TCP/UDP: ${it.message}", it)
                }
                enginesReady = true
                SshKeyAccess.restoreSaved(this)
                session = snapshot.copy(packages = installed, protectedPackages = guarded)
                backupActive=false
                NativeBridge.configureFailover(snapshot.backupRoute!=null)
                routeTarget=snapshot.route.map{it.profile.name}
                // Shared UIDs are indistinguishable to Android's socket owner API.
                appGames = if (Build.VERSION.SDK_INT < 29) emptyMap() else
                    (snapshot.priorityUdpPackages + snapshot.gamePackages).intersect(installed).sorted().mapNotNull { pkg ->
                        runCatching { packageManager.getApplicationInfo(pkg, 0).uid to (pkg in snapshot.gamePackages) }.getOrNull()
                    }.toMap()
                if (stopping.get()) return@execute
                verifyExit = settings.verifyProxy
                prepared = true
                ConnectionAttempt.mark(this, "Ожидание сети для SSH")
                main.post(networkWatch)
                main.post(monitor)
            } catch (error: Exception) {
                if (stopping.get()) return@execute
                if (tun != null && protectedCount > 0) {
                    awaitingUnlock = false
                    ConnectionAttempt.clear(this)
                    setState("Ошибка соединения", ConnectionMessages.describe(error.message.orEmpty()), blocked = true)
                } else failStart(error.message.orEmpty())
            }
        }
    }

    // Android 14 can unbind the last VPN client on interface removal before
    // ActivityManager handles process death. The failed unbind drops this
    // service from the sticky restart list. Share that binding only for the
    // lifetime of a managed start, without auto-creation or priority changes.
    private val managedConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName, binder: IBinder) = Unit
        override fun onServiceDisconnected(name: ComponentName) = Unit
    }
    private var managedBound = false

    private fun setManagedBinding(required: Boolean) {
        if (Build.VERSION.SDK_INT != 34 || required == managedBound) return
        if (required) {
            val service = Intent(this, TunnelVpnService::class.java).setAction(SERVICE_INTERFACE)
            managedBound = try {
                bindService(service, managedConnection, BIND_WAIVE_PRIORITY)
            } catch (_: SecurityException) {
                false
            }
            if (managedBound) return
        }
        // Android also requires releasing the connection after a rejected bind.
        managedBound = false
        try {
            unbindService(managedConnection)
        } catch (_: IllegalArgumentException) {
            // No registration was retained by this system.
        }
    }

    private fun updateSystemMode() {
        if (Build.VERSION.SDK_INT < 29) return
        val managed = isAlwaysOn
        val captured = interceptionActive || protectedCount > 0
        val alwaysOn = managed || systemLaunch && !captured
        if (managed || captured) systemLaunch = false
        setManagedBinding(alwaysOn && !revoked && !stopping.get())
        val lockdown = isLockdownEnabled
        if (systemAlwaysOn == alwaysOn && systemLockdown == lockdown) return
        systemAlwaysOn = alwaysOn
        systemLockdown = lockdown
        notifyState()
    }
    private fun failStart(reason: String) {
        if (stopping.compareAndSet(false, true)) finishService("Ошибка", reason)
    }
    private fun markReady(link: UnderlyingNetworkTracker.Link<Network>) {
        val current = checkNotNull(session)
        val names = activeRoute().map { it.profile.name }
        val published = underlying.connectedOn(link) {
            if (!revoked && !stopping.get()) {
                connectedSocksPort = current.socksPort
                connectedRoute = names
                interceptionActive = true
            }
        }
        if (!published || revoked || stopping.get()) {
            if (!stopping.get()) {
                pauseForwarding("Сеть изменилась. Запустите тест после восстановления туннеля.")
                stopSsh()
            }
            return
        }
        nextRouteAttemptAt=0
        resume.connected(SystemClock.elapsedRealtime(), power.isDeviceIdleMode)
        recoveryEvent?.let {
            saveRecovery(it.copy(result = "restored", durationMs = (SystemClock.elapsedRealtime() - recoveryStartedAt).coerceAtLeast(0)))
            recoveryEvent = null
        }
        pathProbes.reset(SystemClock.elapsedRealtime())
        observationSession=TunnelApi.status().details.optLong("observation_session")
        if (sessionId == null) {
            val accounting = if (Build.VERSION.SDK_INT >= 29) AppTrafficAccounting(this, current.packages) else null
            appTraffic = accounting
            TProxySetAccounting(accounting != null)
            sessionStarted = System.currentTimeMillis() / 1000
            sessionBaseline = NativeBridge.trafficTotals()
            sessionSavedAt = SystemClock.elapsedRealtime()
            sessionBeganAt = sessionSavedAt
            sessionId = sessionStarted.toString()
            if(!samplingStarted){
                samplingStarted = true
                sampling.scheduleWithFixedDelay({
                    if (stopping.get()) return@scheduleWithFixedDelay
                    // Native accounting may park only this sampler when idle.
                    // Measure time and totals after the wakeup, never before it.
                    val currentAccounting = appTraffic
                    val rows = if (currentAccounting != null) TProxyDrainTraffic() else null
                    if (stopping.get()) return@scheduleWithFixedDelay
                    val now = SystemClock.elapsedRealtime()
                    val (rx, tx) = NativeBridge.trafficTotals()
                    traffic.sample(now, rx, tx)
                    currentAccounting?.sample(now, rows ?: ByteArray(0), observationSession)
                    if (now - sessionSavedAt >= 30_000) recordSession(true)
                }, 0, 250, TimeUnit.MILLISECONDS)
            }
            if (verifyExit) {
                val revision=routeRevision
                Thread {
                    SpeedTest.trace(current.socksPort)?.let {
                        if (!stopping.get() && revision==routeRevision) {
                            exitIp = it.ip; exitCountry = it.country
                            recordSession(true)
                        }
                    }
                }.apply { isDaemon = true }.start()
            }
        }
        reportedRejections = 0
        if (!isCurrent(link)) return
        setState("Работает", readyDetail())
        if (verifyExit) NativeBridge.checkConnection()
        ConnectionAttempt.clear(this)
    }
    private fun establishRoutes(next: Set<String>, guarded: Set<String>, managed: Boolean = false) {
        if (tun != null && next == capturedPackages) return
        ConnectionAttempt.mark(this, "Создание VPN-интерфейса Android")
        val builder = Builder().setSession("Secret Tunnel SSH").setMtu(1500)
            .addAddress("198.18.0.1", 30).addRoute("0.0.0.0", 0).addDnsServer(VPN_DNS_ADDRESS)
            .setUnderlyingNetworks(underlyingNetworks())
            .addAddress("fd00:198:18::1", 126).addRoute("::", 0)
        if (Build.VERSION.SDK_INT >= 29) builder.setMetered(false)
        for (pkg in next) builder.addAllowedApplication(pkg)
        // Establish first so Android replaces the UID routes without a direct-traffic window.
        val replacement = builder.establish() ?: error("Android не разрешил VPN-интерфейс")
        val previous = tun
        tun = replacement
        tunStarted = false
        capturedPackages = next
        // Do not publish a requested rule before Android accepts the new interface.
        appliedApps = AppliedApps(next.toSet(), guarded.toSet(), managed)
        previous?.close()
    }
    private fun startPacketEngine(link: UnderlyingNetworkTracker.Link<Network>) {
        if (!isCurrent(link)) return
        val status = TunnelApi.status().details
        val ipv6 = status.optBoolean("ipv6_supported")
        val capacity = status.optJSONObject("transport")?.optInt("limit", 256) ?: 256
        check(status.optBoolean("running")) { "SSH не готов для обработки пакетов" }
        val current = checkNotNull(session)
        val config = File(filesDir, "tun.yml")
        config.writeText("""
            tunnel:
              mtu: 1500
              ipv4: 198.18.0.1
              ${if (ipv6) "ipv6: 'fd00:198:18::1'" else "# IPv6 blocked: server has no verified IPv6 egress"}
            socks5:
              address: 127.0.0.1
              port: ${current.socksPort}
              udp: 'udp'
            misc:
              task-stack-size: 65536
              tcp-buffer-size: 65536
              max-session-count: $capacity
              connect-timeout: 14000
              tcp-read-write-timeout: 300000
              udp-read-write-timeout: 60000
              log-file: '${File(filesDir, "tun.log").absolutePath}'
              log-level: warn
        """.trimIndent())
        File(filesDir, "tun.log").writeText("")
        if (stopping.get()) return
        TProxyStopService() // join the native reader before replacing its borrowed descriptor
        // Core rejects unsupported IPv6 destinations. Keep both families captured
        // so IPv6 capability changes never require replacing Android's VPN network.
        establishRoutes(current.packages, current.protectedPackages)
        val ports = status.optJSONObject("priority_udp_ssh")?.optJSONArray("ports")
        appPorts = appGames.keys.mapIndexedNotNull { index, uid ->
            ports?.optInt(index)?.takeIf { it in 1..65535 }?.let { uid to it }
        }.toMap()
        val priorityPort = appPorts.values.firstOrNull() ?: 0
        ConnectionAttempt.mark(this, "Запуск обработчика TCP/UDP")
        if (!isCurrent(link)) return
        check(TProxyStartService(config.absolutePath, checkNotNull(tun).fd, priorityPort, tunStarted)) { "Не удалось запустить обработчик TCP/UDP" }
        tunStarted = true
        check(TProxyIsRunning()) { "Ошибка запуска обработчика TCP/UDP; смотрите журнал" }
        ipv6Forwarding = ipv6
    }
    private fun connectSsh(link: UnderlyingNetworkTracker.Link<Network>) {
        val current = checkNotNull(session)
        val route=activeRoute()
        require(route.all { isTrustedSshPin(it.fingerprint) }) { "Ключ сервера не подтверждён" }
        SettingsStore(this).withSshConfig(route) { config ->
            if (!isCurrent(link)) return@withSshConfig
            config.put("socks_port", current.socksPort)
                .put("dns",dnsPolicyJson(current.dnsResolver,current.dnsDomainsSelected,current.dnsTlsName,current.dnsTlsPort))
                .put("new_session", newSession)
                .put("max_connections", connectionBudget())
                .put("udp_receive_window", current.udpReceive?.toJson())
                .put("agent_udp_receive_window", current.udpAgentReceive?.toJson())
                .put("ssh_tuning",current.ssh.copy(qos="throughput").toNativeJson())
                .put("app_udp_games",org.json.JSONArray(appGames.values.toList()))
            transportLink = link
            if (tun != null) setUnderlyingNetworks(underlyingNetworks())
            ConnectionAttempt.mark(this, "Подключение SSH и запуск серверного агента")
            TunnelApi.start(config.toString(), this)
            if(current.backupRoute!=null){
                val pathError=NativeBridge.verifyRoute()
                if(pathError.isNotEmpty()){stopSsh();throw IllegalStateException(pathError)}
            }
            newSession = false
        }
    }
    // Called from Rust before connect() on the first SSH hop.
    fun bindSshSocket(fd: Int): Boolean {
        val link = transportLink ?: return false
        if (!isCurrent(link) || !protect(fd)) return false
        return runCatching {
            ParcelFileDescriptor.fromFd(fd).use { link.network.bindSocket(it.fileDescriptor) }
            isCurrent(link)
        }.getOrDefault(false)
    }
    private fun underlyingNetworks(): Array<Network> =
        transportLink?.let { arrayOf(it.network) } ?: emptyArray()
    private fun notification(): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val builder = Notification.Builder(this, CHANNEL).setSmallIcon(android.R.drawable.stat_sys_upload)
            .setContentTitle("Secret Tunnel: ${tr(phase)}").setContentText(tr(detail)).setContentIntent(open)
            .setStyle(Notification.BigTextStyle().bigText(detail)).setOngoing(true)
        if (protectedCount == 0 && !systemAlwaysOn) {
            val stop = PendingIntent.getService(this, 1, Intent(this, TunnelVpnService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE)
            builder.addAction(Notification.Action.Builder(null, tr("Остановить"), stop).build())
        }
        return builder.build()
    }
    private fun connectionBudget():Int {
        val manager=getSystemService(ActivityManager::class.java)
        val memory=ActivityManager.MemoryInfo();manager.getMemoryInfo(memory)
        if(manager.isLowRamDevice)return 256
        val gib=1024L*1024*1024
        return when {memory.totalMem>=6*gib->2048;memory.totalMem>=5*gib->1024;memory.totalMem>=3*gib->512;else->256}
    }
    private fun notifyState() { if (active) getSystemService(NotificationManager::class.java).notify(NOTICE, notification()) }
    private fun cleanup() {
        connectedRoute = emptyList()
        prepared = false
        interceptionActive = false
        connectedSocksPort = null
        recoveryEvent?.takeUnless { it.result == "needs_user" }?.let {
            saveRecovery(it.copy(result = "cancelled", durationMs = (SystemClock.elapsedRealtime() - recoveryStartedAt).coerceAtLeast(0)))
        }
        recoveryEvent = null
        SpeedTest.tunnelUnavailable("Туннель остановлен. Подключите его и запустите тест заново.")
        main.removeCallbacks(monitor)
        main.removeCallbacks(networkWatch)
        exitEvents?.close()
        exitEvents = null
        if (enginesReady) TProxySetAccounting(false) // wake an idle native sampler before joining it
        sampling.shutdownNow()
        sampling.awaitTermination(1, TimeUnit.SECONDS)
        recordSession(false)
        exitIp = ""; exitCountry = ""
        if (enginesReady) {
            TProxyStopService() // join native reader before closing its borrowed fd
        }
        appliedApps = null
        tun?.close(); tun = null; capturedPackages = emptySet(); protectedCount = 0
        if (enginesReady) NativeBridge.stop()
        SshKeyAccess.endSession(this)
        transportLink = null
        File(filesDir, "ssh-key.runtime").delete()
    }
    private fun stopAsync() {
        if (!stopping.compareAndSet(false, true)) return
        phase = "Остановка"
        if (enginesReady) NativeBridge.cancel()
        main.removeCallbacks(monitor)
        worker.execute { finishService("Остановлен", "") }
    }
    private fun finishService(state: String, reason: String) {
        cleanup()
        ConnectionAttempt.clear(this)
        awaitingUnlock = false
        phase = state
        detail = reason
        main.post {
            val next = pendingStart
            pendingStart = null
            if (next != null && !revoked && !worker.isShutdown) {
                // Cleanup has joined the old reader. Keep foreground ownership,
                // but never carry over route identity, timers or the old permit.
                routeRevision++
                routeTarget = emptyList()
                nextRouteAttemptAt = 0
                session = null
                newSession = true
                appGames = emptyMap()
                appPorts = emptyMap()
                enginesReady = false
                nativeStatusAvailable = false
                recoveryLink = null
                underlying = UnderlyingNetworkTracker()
                resume = ResumePolicy()
                pausedInIdle = false
                failureNotified.set(false)
                sampling = Executors.newSingleThreadScheduledExecutor()
                samplingStarted = false
                started.set(false)
                stopping.set(false)
                updateSystemMode()
                beginStart(next.action == ACTION_CONNECT, next.getStringExtra("start_permit"))
            } else {
                setManagedBinding(false)
                active = false
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
            }
        }
    }
    override fun onRevoke() {
        revoked = true
        appliedApps = null
        // Binder may deliver revocation off the main thread. Serialize the
        // stop with pendingStart so a concurrent restart cannot outlive it.
        main.post {
            pendingStart = null
            if (!worker.isShutdown) stopAsync()
        }
    }
    override fun onDestroy() {
        setManagedBinding(false)
        getSharedPreferences("tunnel", MODE_PRIVATE).unregisterOnSharedPreferenceChangeListener(languageChanged)
        runCatching{connectivity.unregisterNetworkCallback(networkCallback)}
        if (active && !stopping.get()) stopAsync()
        worker.shutdown()
        sampling.shutdownNow()
        super.onDestroy()
    }
}
