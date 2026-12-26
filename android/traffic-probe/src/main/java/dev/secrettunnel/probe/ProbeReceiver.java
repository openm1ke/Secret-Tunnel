package dev.secrettunnel.probe;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/** A separate UID can probe while playback keeps the foreground. */
public final class ProbeReceiver extends BroadcastReceiver {
    @Override public void onReceive(Context context, Intent intent) {
        final PendingResult pending = goAsync();
        new Thread(() -> ProtectionProbe.run(context, intent, pending::finish), "protection-probe").start();
    }
}
