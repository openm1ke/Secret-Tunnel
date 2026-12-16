package dev.secrettunnel.android

import android.app.*
import android.content.*
import android.content.pm.ServiceInfo
import android.os.*
import androidx.core.app.NotificationCompat

/** The UI may disappear; the service owns the user-initiated transfer lifetime. */
class DriveTransferService:Service() {
    private val handler=Handler(Looper.getMainLooper())
    private var wake:PowerManager.WakeLock?=null
    private val tick=object:Runnable {
        override fun run() {
            val session=DriveSession.get(applicationContext)
            if(!session.busy){stopSelf();return}
            session.journal.network(getSystemService(android.net.ConnectivityManager::class.java).activeNetwork!=null)
            if(wake?.isHeld==false)wake?.acquire(30*60*1000L)
            getSystemService(NotificationManager::class.java).notify(8041,notification(session.message))
            handler.postDelayed(this,1500)
        }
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
        wake=getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"SecretTunnel:Drive").also{it.acquire(30*60*1000L)}
    }
    override fun onStartCommand(intent:Intent?,flags:Int,startId:Int):Int {
        val session=DriveSession.get(applicationContext)
        if(intent?.action=="pause")session.pause() else session.restore()
        handler.removeCallbacks(tick);handler.post(tick)
        return START_STICKY
    }
    override fun onTimeout(startId:Int,fgsType:Int) {DriveSession.get(applicationContext).suspendForSystem();stopSelf()}
    override fun onDestroy() {
        handler.removeCallbacksAndMessages(null)
        if(DriveSession.get(applicationContext).transferring)DriveSession.get(applicationContext).suspendForSystem()
        wake?.let{if(it.isHeld)it.release()};super.onDestroy()
    }
    override fun onBind(intent:Intent?) : IBinder?=null
    companion object {
        fun start(context:Context) {context.startForegroundService(Intent(context,DriveTransferService::class.java))}
        fun recover(context:Context) {
            val session=DriveSession.get(context)
            if(!session.busy && runCatching{session.journal.read()?.optBoolean("enabled")==true}.getOrDefault(false))start(context)
        }
    }
}
