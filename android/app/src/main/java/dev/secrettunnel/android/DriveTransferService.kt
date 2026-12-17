package dev.secrettunnel.android

import android.app.*
import android.content.*
import android.content.pm.ServiceInfo
import android.os.*
import androidx.core.app.NotificationCompat

/** The UI may disappear; the service owns the user-initiated transfer lifetime. */
class DriveTransferService:Service() {
    private var wake:PowerManager.WakeLock?=null
    private var events:AutoCloseable?=null
    private val connectivity by lazy{getSystemService(android.net.ConnectivityManager::class.java)}
    private val network=object:android.net.ConnectivityManager.NetworkCallback(){
        override fun onAvailable(network:android.net.Network){networkChanged()}
        override fun onLost(network:android.net.Network){networkChanged()}
        override fun onCapabilitiesChanged(network:android.net.Network,capabilities:android.net.NetworkCapabilities){networkChanged()}
    }
    private fun networkChanged(){DriveSession.get(applicationContext).journal.network(connectivity.activeNetwork!=null)}
    private fun update(){
        val session=DriveSession.get(applicationContext)
        if(!session.busy){stopSelf();return}
        if(wake?.isHeld==false)wake?.acquire(30*60*1000L)
        getSystemService(NotificationManager::class.java).notify(8041,notification(session.progressText()))
    }
    private fun notification(message:String):Notification {
        val open=PendingIntent.getActivity(this,0,Intent(this,DriveActivity::class.java),PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val pause=PendingIntent.getService(this,1,Intent(this,DriveTransferService::class.java).setAction("pause"),PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        return NotificationCompat.Builder(this,"drive-transfers")
            .setSmallIcon(android.R.drawable.stat_sys_upload).setContentTitle(tr("Передача файлов"))
            .setContentText(message).setContentIntent(open).setOngoing(true).setOnlyAlertOnce(true)
            .addAction(0,tr("Приостановить"),pause).build()
    }
    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).createNotificationChannel(NotificationChannel("drive-transfers",tr("Передача файлов"),NotificationManager.IMPORTANCE_LOW))
        if(Build.VERSION.SDK_INT>=29)startForeground(8041,notification(tr("Передача файлов…")),ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        else startForeground(8041,notification(tr("Передача файлов…")))
        connectivity.registerDefaultNetworkCallback(network)
        networkChanged()
        wake=getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"SecretTunnel:Drive").also{it.acquire(30*60*1000L)}
    }
    override fun onStartCommand(intent:Intent?,flags:Int,startId:Int):Int {
        val session=DriveSession.get(applicationContext)
        if(intent?.action=="pause")session.pause() else session.restore()
        if(events==null){events=runCatching{session.observe{update()}}.getOrElse{session.message=it.message.orEmpty();runCatching{session.pause()};stopSelf();return START_NOT_STICKY}}
        session.serviceChanged={update()}
        update()
        return START_STICKY
    }
    override fun onTimeout(startId:Int,fgsType:Int) {DriveSession.get(applicationContext).suspendForSystem();stopSelf()}
    override fun onDestroy() {
        events?.close();events=null
        runCatching{connectivity.unregisterNetworkCallback(network)}
        DriveSession.get(applicationContext).serviceChanged=null
        if(DriveSession.get(applicationContext).transferring)runCatching{DriveSession.get(applicationContext).suspendForSystem()}
        wake?.let{if(it.isHeld)it.release()};super.onDestroy()
    }
    override fun onBind(intent:Intent?) : IBinder?=null
    companion object {
        fun start(context:Context) {context.startForegroundService(Intent(context,DriveTransferService::class.java))}
        fun recover(context:Context) {
            val session=DriveSession.get(context)
            if(!session.busy && runCatching{session.journal.read()?.enabled==true}.getOrDefault(false))start(context)
        }
    }
}
