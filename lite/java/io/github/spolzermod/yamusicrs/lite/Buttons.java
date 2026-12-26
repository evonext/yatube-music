package io.github.spolzermod.yamusicrs.lite;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.media.AudioManager;
import android.view.KeyEvent;

/** Кнопки гарнитуры и руля, шторка, выдернутые наушники. */
public class Buttons extends BroadcastReceiver {
    static final String ACTION = "io.github.spolzermod.yamusicrs.lite.KEY";

    @Override
    public void onReceive(Context c, Intent i) {
        Player p = Player.get(c);
        if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(i.getAction())) {
            if (p.playing) {
                p.pause();
            }
            return;
        }
        int key = i.getIntExtra("key", 0);
        if (Intent.ACTION_MEDIA_BUTTON.equals(i.getAction())) {
            KeyEvent e = i.getParcelableExtra(Intent.EXTRA_KEY_EVENT);
            if (e == null || e.getAction() != KeyEvent.ACTION_DOWN || e.getRepeatCount() > 0) {
                return;
            }
            key = e.getKeyCode();
        }
        switch (key) {
            case KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE:
            case KeyEvent.KEYCODE_HEADSETHOOK:
                p.toggle();
                break;
            case KeyEvent.KEYCODE_MEDIA_PLAY:
                if (!p.playing) {
                    p.toggle();
                }
                break;
            case KeyEvent.KEYCODE_MEDIA_PAUSE:
            case KeyEvent.KEYCODE_MEDIA_STOP:
                if (p.playing) {
                    p.pause();
                }
                break;
            case KeyEvent.KEYCODE_MEDIA_NEXT:
                p.next(false);
                break;
            case KeyEvent.KEYCODE_MEDIA_PREVIOUS:
                p.prev();
                break;
            default:
        }
    }
}
