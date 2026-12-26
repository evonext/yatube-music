package io.github.spolzermod.yamusicrs;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;

/**
 * Внешний запуск «Моей волны» (например, из оверлея на магнитоле при включении машины):
 *   am start -a io.github.spolzermod.yamusicrs.action.MY_WAVE
 * Если плеер уже работает — волна включается в фоне, приложение на экран не выходит.
 * Если нет — приложение открывается, и волна включится сразу после входа в аккаунт.
 */
public class WaveActivity extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (MediaService.nativeReady) {
            MediaService.action(MediaService.WAVE);
        } else {
            MediaService.pendingWave = true;
            Intent open = getPackageManager().getLaunchIntentForPackage(getPackageName());
            if (open != null) {
                open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                startActivity(open);
            }
        }
        finish();
    }
}
