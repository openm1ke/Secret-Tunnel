package dev.secrettunnel.probe;

import android.app.*;
import android.content.Intent;

/** Keeps the opt-in bounded measurement running when the other UID is foreground. */
public final class ContinuousProbeService extends Service {
    private boolean running;
    @Override public android.os.IBinder onBind(Intent intent) { return null; }
    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        NotificationManager manager=getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel("lab","Tunnel measurement",NotificationManager.IMPORTANCE_LOW));
        startForeground(1,new Notification.Builder(this,"lab").setContentTitle("Tunnel network measurement")
            .setSmallIcon(android.R.drawable.stat_notify_sync).setOngoing(true).build());
        if (!running) {
            running=true;
            new Thread(() -> ContinuousLeakProbe.run(this, () -> {
                stopForeground(STOP_FOREGROUND_REMOVE);
                stopSelf();
            }),"continuous-leak-probe").start();
        }
        return START_NOT_STICKY;
    }
}
