package io.github.spolzermod.yamusicrs.lite;

import android.app.Notification;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.media.AudioManager;
import android.os.Build;
import android.os.IBinder;
import android.view.KeyEvent;

/** Держит программу живой, пока играет музыка, и показывает её в шторке. */
@SuppressWarnings("deprecation")
public class Keep extends Service {
    private static Keep self;
    private final Buttons noisy = new Buttons();
    private String shown = "";

    static void show(Context c, Player p) {
        if (self != null) {
            self.update();
        } else if (p.playing) {
            c.startService(new Intent(c, Keep.class));
        }
    }

    @Override
    public void onCreate() {
        self = this;
        registerReceiver(noisy, new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY));
        update();
    }

    @Override
    public int onStartCommand(Intent i, int flags, int id) {
        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        self = null;
        unregisterReceiver(noisy);
        stopForeground(true);
    }

    @Override
    public IBinder onBind(Intent i) {
        return null;
    }

    private void update() {
        Player p = Player.get(this);
        Track t = p.track();
        String now = t == null ? "" : t.title + "\n" + t.artists + "\n" + p.playing;
        if (t == null || now.equals(shown)) {
            return;
        }
        shown = now;
        PendingIntent open = PendingIntent.getActivity(this, 0, new Intent(this, Main.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), 0);
        Notification.Builder b = new Notification.Builder(this)
                .setSmallIcon(R.drawable.note)
                .setContentTitle(t.title)
                .setContentText(t.artists)
                .setContentIntent(open)
                .setOngoing(p.playing)
                .setWhen(0);
        if (Build.VERSION.SDK_INT >= 16) {
            b.addAction(android.R.drawable.ic_media_previous, "", key(KeyEvent.KEYCODE_MEDIA_PREVIOUS));
            b.addAction(p.playing ? android.R.drawable.ic_media_pause : android.R.drawable.ic_media_play, "", key(KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE));
            b.addAction(android.R.drawable.ic_media_next, "", key(KeyEvent.KEYCODE_MEDIA_NEXT));
        }
        startForeground(1, b.getNotification());
    }

    private PendingIntent key(int code) {
        Intent i = new Intent(this, Buttons.class).setAction(Buttons.ACTION).putExtra("key", code);
        return PendingIntent.getBroadcast(this, code, i, PendingIntent.FLAG_UPDATE_CURRENT);
    }
}
