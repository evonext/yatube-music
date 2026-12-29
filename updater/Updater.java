package io.github.spolzermod.yamusicrs;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.PendingIntent;
import android.app.ProgressDialog;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.DialogInterface;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.net.Uri;
import android.os.Build;
import android.util.Log;
import android.widget.Toast;
import java.io.ByteArrayOutputStream;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.security.MessageDigest;
import org.json.JSONObject;

/**
 * Обновление для всех версий под Android: полной, лайта и телевизионной. Что вышло, говорит
 * version.json в репозитории; APK сверяется по SHA-256, а чужую подпись система и сама не пустит.
 */
@SuppressWarnings("deprecation")
public final class Updater {
    private static final String FEED = "https://raw.githubusercontent.com/evonext/yatube-music/main/version.json";
    private static final String APK = "update.apk";
    private static final String PAGE = "https://evonext.github.io/yatube-music/";
    private static final long EVERY = 6 * 3600_000L;
    private static long checked;

    /** Чем открывать соединения: у лайта свой TLS, системный на Android 4 для GitHub стар. */
    public interface Opener {
        HttpURLConnection open(String url) throws Exception;
    }

    private final Activity a;
    private final String kind;
    private final Opener net;
    private final boolean asked;

    private Updater(Activity a, String kind, boolean asked, Opener net) {
        this.a = a;
        this.kind = kind;
        this.asked = asked;
        this.net = net;
    }

    /** `kind` — какой файл из version.json наш; `asked` — спросил сам человек, тогда ответ нужен всегда. */
    public static synchronized void check(Activity a, String kind, boolean asked, Opener net) {
        long now = System.currentTimeMillis();
        if (!asked && now - checked < EVERY) return;
        checked = now;
        final Updater u = new Updater(a, kind, asked, net != null ? net : url -> (HttpURLConnection) new URL(url).openConnection());
        new Thread(u::look, "update").start();
    }

    /** Для вызова из Rust. */
    public static void check(Activity a, String kind, boolean asked) {
        check(a, kind, asked, null);
    }

    private void look() {
        try {
            final JSONObject feed = new JSONObject(new String(read(FEED, 1 << 20), "UTF-8"));
            String mine = a.getPackageManager().getPackageInfo(a.getPackageName(), 0).versionName;
            final JSONObject file = feed.getJSONObject("files").optJSONObject(kind);
            // У каждой платформы свой номер: не всем в новой версии есть что ставить.
            final int latest = file == null ? 0 : file.optInt("version", feed.getInt("version"));
            if (file == null || latest <= Integer.parseInt(mine)) {
                if (asked) say("Стоит версия " + mine + ", новее нет");
                return;
            }
            // Система ставит поверх только APK с той же подписью. Чужую она отвергнет уже после
            // скачивания, с невнятной ошибкой, поэтому проверяем заранее и объясняем сами.
            final String signer = file.optString("signer");
            if (!signer.isEmpty() && !signer.equalsIgnoreCase(mySigner())) {
                a.runOnUiThread(() -> reinstall(latest, file));
                return;
            }
            final SharedPreferences keep = a.getSharedPreferences("update", 0);
            if (!asked && keep.getInt("later", 0) == latest && System.currentTimeMillis() - keep.getLong("at", 0) < 24 * 3600_000L) return;
            a.runOnUiThread(() -> offer(latest, feed.optString("notes"), file, keep));
        } catch (Exception e) {
            Log.w("YaTube", "обновление: " + e);
            if (asked) say("Не получилось проверить обновления: " + e.getMessage());
        }
    }

    /** SHA-256 сертификата, которым подписано само приложение. */
    private String mySigner() throws Exception {
        PackageManager pm = a.getPackageManager();
        Signature[] all = Build.VERSION.SDK_INT >= 28
            ? pm.getPackageInfo(a.getPackageName(), PackageManager.GET_SIGNING_CERTIFICATES).signingInfo.getApkContentsSigners()
            : pm.getPackageInfo(a.getPackageName(), PackageManager.GET_SIGNATURES).signatures;
        StringBuilder hex = new StringBuilder();
        for (byte b : MessageDigest.getInstance("SHA-256").digest(all[0].toByteArray())) hex.append(String.format("%02x", b));
        return hex.toString();
    }

    /** Подпись сменилась: обновиться поверх нельзя, нужна установка заново. */
    private void reinstall(int latest, JSONObject file) {
        if (a.isFinishing()) return;
        // Через браузер: файл ляжет в «Загрузки» и переживёт удаление приложения.
        final String url = file.optString("url");
        new AlertDialog.Builder(a).setTitle("Вышла версия " + latest + ": нужна переустановка")
            .setMessage("Эту версию подписали новым ключом. Поверх старой Android её не ставит, поэтому обычное обновление не сработает.\n\n"
                + "1. Нажмите «Скачать»: файл сохранится в «Загрузки».\n"
                + "2. Удалите это приложение.\n"
                + "3. Откройте скачанный файл в «Загрузках».\n\n"
                + "Лайки и плейлисты в аккаунте останутся, войти придётся заново. Дальше обновления снова будут ставиться сами.")
            .setPositiveButton("Скачать", (d, n) -> browse(url.startsWith("https://") ? url : PAGE))
            .setNeutralButton("Страница загрузок", (d, n) -> browse(PAGE))
            .setNegativeButton("Потом", null).show();
    }

    private void browse(String url) {
        try {
            a.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        } catch (Exception e) {
            say("Откройте " + PAGE);
        }
    }

    private void offer(int latest, String notes, JSONObject file, SharedPreferences keep) {
        if (a.isFinishing()) return;
        DialogInterface.OnClickListener later = (d, n) -> keep.edit().putInt("later", latest).putLong("at", System.currentTimeMillis()).apply();
        AlertDialog ask = new AlertDialog.Builder(a).setTitle("Вышла версия " + latest)
            .setMessage((notes.isEmpty() ? "" : notes + "\n\n") + "Приложение закроется и обновится. Вход и настройки останутся.")
            .setPositiveButton("Обновить", (d, n) -> download(file)).setNegativeButton("Потом", later).show();
        // С пульта и кнопок: «ОК» сразу обновляет.
        ask.getButton(DialogInterface.BUTTON_POSITIVE).requestFocus();
    }

    private void download(final JSONObject file) {
        final ProgressDialog bar = new ProgressDialog(a);
        bar.setProgressStyle(ProgressDialog.STYLE_HORIZONTAL);
        bar.setMessage("Скачиваю…");
        bar.setCancelable(false);
        bar.setMax(100);
        bar.show();
        new Thread(() -> {
            String bad = null;
            try {
                fetch(file, bar);
                install((int) file.getLong("size"));
            } catch (Exception e) {
                Log.w("YaTube", "обновление", e);
                bad = "Не обновилось: " + e.getMessage();
            }
            final String why = bad;
            a.runOnUiThread(() -> {
                if (!a.isFinishing()) bar.dismiss();
                if (why != null) Toast.makeText(a, why, Toast.LENGTH_LONG).show();
            });
        }, "update").start();
    }

    private void fetch(JSONObject file, ProgressDialog bar) throws Exception {
        long size = file.getLong("size"), got = 0;
        MessageDigest sha = MessageDigest.getInstance("SHA-256");
        HttpURLConnection c = open(file.getString("url"));
        // До Android 5 установщик читает файл сам, поэтому он открыт на чтение.
        int mode = Build.VERSION.SDK_INT < 21 ? Context.MODE_WORLD_READABLE : Context.MODE_PRIVATE;
        try (InputStream in = c.getInputStream(); OutputStream out = a.openFileOutput(APK, mode)) {
            byte[] buf = new byte[65536];
            for (int n; (n = in.read(buf)) > 0; ) {
                got += n;
                if (got > size) break;
                sha.update(buf, 0, n);
                out.write(buf, 0, n);
                bar.setProgress((int) (got * 100 / size));
            }
        } finally {
            c.disconnect();
        }
        StringBuilder hex = new StringBuilder();
        for (byte b : sha.digest()) hex.append(String.format("%02x", b));
        if (got != size || !hex.toString().equalsIgnoreCase(file.getString("sha256"))) throw new IOException("файл скачался с ошибкой");
    }

    private void install(int size) throws Exception {
        if (Build.VERSION.SDK_INT >= 21) {
            New.install(a, a.openFileInput(APK), size);
            return;
        }
        Uri apk = Uri.fromFile(a.getFileStreamPath(APK));
        a.startActivity(new Intent(Intent.ACTION_VIEW).setDataAndType(apk, "application/vnd.android.package-archive"));
    }

    /** Установщик с Android 5. Отдельный класс: старый Android его и не увидит. */
    private static final class New {
        static void install(Activity a, FileInputStream apk, int size) throws IOException {
            PackageInstaller installer = a.getPackageManager().getPackageInstaller();
            PackageInstaller.SessionParams p = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            p.setAppPackageName(a.getPackageName());
            // Первый раз система спросит, дальше версии ставятся без вопросов.
            if (Build.VERSION.SDK_INT >= 31) p.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
            int id = installer.createSession(p);
            try (PackageInstaller.Session s = installer.openSession(id)) {
                try (InputStream in = apk; OutputStream out = s.openWrite("base", 0, size)) {
                    byte[] buf = new byte[65536];
                    for (int n; (n = in.read(buf)) > 0; ) out.write(buf, 0, n);
                    s.fsync(out);
                }
                String action = a.getPackageName() + ".UPDATE";
                final Context app = a.getApplicationContext();
                BroadcastReceiver done = new BroadcastReceiver() {
                    @Override
                    public void onReceive(Context c, Intent i) {
                        int status = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
                        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                            a.startActivity((Intent) i.getParcelableExtra(Intent.EXTRA_INTENT));
                            return;
                        }
                        app.unregisterReceiver(this);
                        if (status != PackageInstaller.STATUS_SUCCESS && status != PackageInstaller.STATUS_FAILURE_ABORTED) {
                            Toast.makeText(app, "Не обновилось: " + i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE), Toast.LENGTH_LONG).show();
                        }
                    }
                };
                if (Build.VERSION.SDK_INT >= 33) app.registerReceiver(done, new IntentFilter(action), Context.RECEIVER_NOT_EXPORTED);
                else app.registerReceiver(done, new IntentFilter(action));
                int flags = PendingIntent.FLAG_UPDATE_CURRENT | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0);
                s.commit(PendingIntent.getBroadcast(app, id, new Intent(action).setPackage(app.getPackageName()), flags).getIntentSender());
            }
        }
    }

    private HttpURLConnection open(String url) throws Exception {
        if (!url.startsWith("https://")) throw new IOException("адрес не https");
        HttpURLConnection c = net.open(url);
        c.setConnectTimeout(15000);
        c.setReadTimeout(30000);
        if (c.getResponseCode() != 200) throw new IOException("GitHub ответил " + c.getResponseCode());
        return c;
    }

    private byte[] read(String url, int limit) throws Exception {
        HttpURLConnection c = open(url);
        try (InputStream in = c.getInputStream()) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[8192];
            for (int n; (n = in.read(buf)) > 0 && out.size() < limit; ) out.write(buf, 0, n);
            return out.toByteArray();
        } finally {
            c.disconnect();
        }
    }

    private void say(final String text) {
        a.runOnUiThread(() -> Toast.makeText(a, text, Toast.LENGTH_LONG).show());
    }
}
