package io.github.spolzermod.yamusicrs.lite;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.media.AudioManager;
import android.media.MediaPlayer;
import android.net.wifi.WifiManager;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import java.io.File;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONObject;

/** Плеер и очередь. Все поля — только из главного потока, сеть — в фоновых. */
final class Player implements MediaPlayer.OnPreparedListener, MediaPlayer.OnCompletionListener, MediaPlayer.OnErrorListener,
        AudioManager.OnAudioFocusChangeListener {
    interface Watcher {
        void changed();
    }

    /** Откуда можно взять трек: сначала оригиналы, потом Яндекс. */
    private static final class Source {
        Track track;
        Stream.Load load;
        String format;
        boolean original;
        int tried;
    }

    private static Player self;

    static Player get(Context c) {
        if (self == null) {
            self = new Player(c.getApplicationContext());
        }
        return self;
    }

    final Api api;
    final SharedPreferences prefs;
    final Set<String> liked = new HashSet<String>();
    Watcher watcher;
    /** Что играет: список, место в нём и волна ли это. */
    List<Track> list = new ArrayList<Track>();
    int at = -1;
    boolean wave;
    boolean loading;
    boolean playing;
    String format = "";
    boolean original;
    String error;
    Bitmap cover;

    private final Context context;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService net = Executors.newFixedThreadPool(2);
    /** Отметки волне и лайки уходят по одной и по порядку. */
    private final ExecutorService order = Executors.newSingleThreadExecutor();
    private final AudioManager audio;
    private final WifiManager.WifiLock wifi;
    private Stream stream;
    private MediaPlayer mp;
    private boolean prepared;
    private boolean resume;
    private Source current;
    private Source ahead;
    private int gen;
    private int failures;
    private List<String> rest = new ArrayList<String>();
    private boolean fetching;
    private String session;
    private JSONArray deferred = new JSONArray();
    private boolean ready;

    private Player(Context c) {
        context = c;
        api = new Api(c);
        prefs = c.getSharedPreferences("yatube", Context.MODE_PRIVATE);
        audio = (AudioManager) c.getSystemService(Context.AUDIO_SERVICE);
        wifi = ((WifiManager) c.getSystemService(Context.WIFI_SERVICE)).createWifiLock(WifiManager.WIFI_MODE_FULL, "yatube");
        wifi.setReferenceCounted(false);
        for (File f : files()) {
            f.delete();
        }
    }

    private File[] files() {
        File[] all = context.getCacheDir().listFiles();
        return all == null ? new File[0] : all;
    }

    /** Долгая подготовка: сертификаты, базы, лайки. Зовётся из фонового потока. */
    synchronized void prepare() throws Exception {
        if (ready) {
            return;
        }
        Net.init(context);
        Originals.load(context);
        stream = new Stream();
        ready = true;
    }

    interface Job {
        void run() throws Exception;
    }

    /** Работа с сетью; ошибка показывается на экране. */
    void background(final Job job) {
        net.execute(new Runnable() {
            public void run() {
                try {
                    prepare();
                    job.run();
                } catch (final Exception e) {
                    android.util.Log.w("YaTube", e);
                    main.post(new Runnable() {
                        public void run() {
                            fetching = false;
                            say(Net.why(e));
                        }
                    });
                }
            }
        });
    }

    void ui(Runnable r) {
        main.post(r);
    }

    void say(String text) {
        error = text;
        changed();
    }

    private void changed() {
        if (watcher != null) {
            watcher.changed();
        }
        Keep.show(context, this);
    }

    Track track() {
        return at >= 0 && at < list.size() ? list.get(at) : null;
    }

    // ---------- очередь ----------

    void loadLikes() {
        background(new Job() {
            public void run() throws Exception {
                api.refresh();
                final List<String> ids = api.likedIds();
                ui(new Runnable() {
                    public void run() {
                        liked.addAll(ids);
                        changed();
                    }
                });
                Originals.update(context);
            }
        });
    }

    void startWave() {
        finish("skip");
        wave = true;
        session = null;
        deferred = new JSONArray();
        rest = new ArrayList<String>();
        list = new ArrayList<Track>();
        at = -1;
        loading = true;
        stopSound();
        changed();
        fetch(false);
    }

    /** Играть список с места `index`; `more` — номера треков, которые ещё не загружены. */
    void playList(List<Track> tracks, int index, List<String> more) {
        finish("skip");
        wave = false;
        session = null;
        list = new ArrayList<Track>(tracks);
        rest = new ArrayList<String>(more);
        play(index);
    }

    /** Все треки по номерам вперемешку. */
    void shuffle(List<String> ids) {
        List<String> mixed = new ArrayList<String>(ids);
        Collections.shuffle(mixed);
        finish("skip");
        wave = false;
        session = null;
        list = new ArrayList<Track>();
        rest = mixed;
        at = -1;
        loading = true;
        stopSound();
        changed();
        fetch(false);
    }

    /** Догрузить очередь. После пропуска в волне новые треки заменяют ещё не сыгранные. */
    private void fetch(final boolean replace) {
        if (fetching || (!wave && rest.isEmpty())) {
            return;
        }
        fetching = true;
        final List<Track> to = list;
        if (!wave) {
            final List<String> part = new ArrayList<String>(rest.subList(0, Math.min(50, rest.size())));
            rest = new ArrayList<String>(rest.subList(part.size(), rest.size()));
            background(new Job() {
                public void run() throws Exception {
                    arrived(to, api.tracks(part), false);
                }
            });
            return;
        }
        final List<String> queue = new ArrayList<String>();
        for (int i = Math.max(0, at - 1); i <= at; i++) {
            queue.add(list.get(i).fullId());
        }
        final JSONArray events = deferred;
        deferred = new JSONArray();
        final String was = session;
        background(new Job() {
            public void run() throws Exception {
                final Api.Batch b = api.wave(was, queue, events);
                if (!b.session.equals(was)) {
                    api.feedback(b.session, Api.event("radioStarted", null, -1));
                }
                ui(new Runnable() {
                    public void run() {
                        if (to == list) {
                            session = b.session;
                            liked.addAll(b.liked);
                        }
                    }
                });
                arrived(to, b.tracks, replace);
            }
        });
    }

    private void arrived(final List<Track> to, final List<Track> tracks, final boolean replace) {
        ui(new Runnable() {
            public void run() {
                fetching = false;
                if (to != list) {
                    // Пока ждали, включили другое.
                    if (at < 0) {
                        fetch(false);
                    }
                    return;
                }
                if (replace && !tracks.isEmpty()) {
                    while (list.size() > at + 1) {
                        list.remove(list.size() - 1);
                    }
                    dropAhead();
                }
                Track now = track();
                for (Track t : tracks) {
                    if (now == null || !now.id.equals(t.id)) {
                        list.add(t);
                    }
                }
                if (at < 0 && !list.isEmpty()) {
                    play(0);
                } else if (list.isEmpty()) {
                    loading = false;
                    say("Пусто");
                } else {
                    changed();
                }
            }
        });
    }

    /** Отметить прошлый трек для волны. */
    private void finish(String how) {
        Track t = track();
        if (wave && t != null && session != null) {
            deferred.put(Api.event(how, t, how.equals("trackFinished") ? t.seconds : position() / 1000.0));
        }
    }

    private void event(final String kind, final Track t) {
        final String s = session;
        if (!wave || s == null) {
            return;
        }
        later(new Job() {
            public void run() throws Exception {
                api.feedback(s, Api.event(kind, t, -1));
            }
        });
    }

    private void later(final Job job) {
        order.execute(new Runnable() {
            public void run() {
                try {
                    prepare();
                    job.run();
                } catch (Exception e) {
                    android.util.Log.w("YaTube", "отметка: " + e);
                }
            }
        });
    }

    // ---------- управление ----------

    void next(boolean finished) {
        if (track() == null) {
            return;
        }
        finish(finished ? "trackFinished" : "skip");
        if (at + 1 < list.size()) {
            play(at + 1);
            if (wave && !finished) {
                fetch(true);
            }
        } else if (wave || !rest.isEmpty()) {
            loading = true;
            stopSound();
            changed();
            waitForMore();
        } else {
            play(0);
        }
    }

    /** Очередь кончилась раньше, чем пришла новая: играем, как только придёт. */
    private void waitForMore() {
        final int size = list.size();
        final List<Track> was = list;
        fetch(false);
        main.postDelayed(new Runnable() {
            public void run() {
                if (was != list || current != null) {
                    return;
                }
                if (list.size() > size) {
                    play(size);
                } else {
                    fetch(false);
                    main.postDelayed(this, 1000);
                }
            }
        }, 500);
    }

    void prev() {
        if (at > 0 && position() < 5000) {
            finish("skip");
            play(at - 1);
        } else {
            seek(0);
        }
    }

    void toggle() {
        if (mp != null && prepared) {
            if (playing) {
                pause();
            } else {
                start();
            }
        } else if (loading) {
            // Передумали, пока трек грузится.
            playing = !playing;
            changed();
        } else if (track() != null) {
            play(at);
        } else {
            startWave();
        }
    }

    void pause() {
        playing = false;
        if (mp != null && prepared) {
            mp.pause();
        }
        wifi.release();
        changed();
    }

    private void start() {
        if (audio.requestAudioFocus(this, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
            say("Звук занят другой программой");
            return;
        }
        audio.registerMediaButtonEventReceiver(new ComponentName(context, Buttons.class));
        playing = true;
        mp.start();
        wifi.acquire();
        changed();
    }

    void like() {
        final Track t = track();
        if (t == null) {
            return;
        }
        final boolean on = !liked.contains(t.id);
        if (on) {
            liked.add(t.id);
        } else {
            liked.remove(t.id);
        }
        event(on ? "like" : "unlike", t);
        later(new Job() {
            public void run() throws Exception {
                api.like(t, on);
            }
        });
        changed();
    }

    void dislike() {
        final Track t = track();
        if (t == null) {
            return;
        }
        liked.remove(t.id);
        event("dislike", t);
        later(new Job() {
            public void run() throws Exception {
                api.dislike(t);
            }
        });
        next(false);
    }

    int position() {
        return mp != null && prepared ? mp.getCurrentPosition() : 0;
    }

    int duration() {
        int d = mp != null && prepared ? mp.getDuration() : 0;
        Track t = track();
        return d > 0 ? d : t == null ? 0 : t.seconds * 1000;
    }

    void seek(int ms) {
        if (mp != null && prepared) {
            mp.seekTo(ms);
            changed();
        }
    }

    // ---------- звук ----------

    private void stopSound() {
        gen++;
        prepared = false;
        if (mp != null) {
            mp.setOnErrorListener(null);
            mp.setOnCompletionListener(null);
            mp.reset();
            mp.release();
            mp = null;
        }
        if (current != null && current.load != null) {
            current.load.drop();
        }
        current = null;
    }

    private void dropAhead() {
        if (ahead != null && ahead.load != null) {
            ahead.load.drop();
        }
        ahead = null;
    }

    void play(int index) {
        stopSound();
        at = index;
        final Track t = track();
        if (t == null) {
            return;
        }
        loading = true;
        playing = true;
        error = null;
        format = "";
        original = false;
        cover = null;
        // Длинная история не нужна: помнить её — лишняя память.
        while (at > 50) {
            list.remove(0);
            at--;
        }
        Source s = ahead != null && ahead.track == t ? ahead : null;
        if (s != null) {
            ahead = null;
            use(s);
        } else {
            dropAhead();
            resolve(t, 0, true);
        }
        loadCover(t);
        changed();
        if (at + 2 >= list.size()) {
            fetch(false);
        }
    }

    /** Найти, откуда играть `t`, и начать загрузку. `now` — для игры сейчас, иначе впрок. */
    private void resolve(final Track t, final int skip, final boolean now) {
        final int g = gen;
        final int limit = prefs.getInt("quality", 320);
        final boolean replace = prefs.getBoolean("originals", true);
        background(new Job() {
            public void run() throws Exception {
                final Source s = new Source();
                s.track = t;
                s.tried = skip;
                List<String> urls = replace ? Originals.of(t.id) : new ArrayList<String>();
                String url;
                if (skip < urls.size()) {
                    url = urls.get(skip);
                    s.format = "MP3";
                    s.original = true;
                } else if (skip == urls.size()) {
                    String[] y = api.stream(t, limit);
                    url = y[0];
                    s.format = y[1];
                } else {
                    throw new java.io.IOException("«" + t.title + "» не играет");
                }
                s.load = new Stream.Load(url, new File(context.getCacheDir(), "t" + System.nanoTime() + ".mp3"));
                s.load.start();
                ui(new Runnable() {
                    public void run() {
                        if (now && g == gen) {
                            use(s);
                        } else if (!now && ahead == null && at + 1 < list.size() && list.get(at + 1) == t) {
                            ahead = s;
                        } else {
                            s.load.drop();
                        }
                    }
                });
            }
        });
        if (now) {
            // Не нашли совсем: идём дальше, но не по кругу без остановки.
            main.postDelayed(new Runnable() {
                public void run() {
                    if (g == gen && current == null) {
                        skipBroken();
                    }
                }
            }, 30000);
        }
    }

    private void use(Source s) {
        current = s;
        format = s.format;
        original = s.original;
        mp = new MediaPlayer();
        mp.setAudioStreamType(AudioManager.STREAM_MUSIC);
        mp.setWakeMode(context, PowerManager.PARTIAL_WAKE_LOCK);
        mp.setOnPreparedListener(this);
        mp.setOnCompletionListener(this);
        mp.setOnErrorListener(this);
        try {
            mp.setDataSource(stream.publish(s.load));
            mp.prepareAsync();
        } catch (Exception e) {
            onError(mp, 0, 0);
        }
        changed();
    }

    public void onPrepared(MediaPlayer p) {
        if (p != mp) {
            return;
        }
        prepared = true;
        loading = false;
        failures = 0;
        if (playing) {
            start();
        }
        event("trackStarted", track());
        changed();
        tick.run();
    }

    /** Когда нынешний трек скачан, готовим следующий: он включится сразу и без сети. */
    private final Runnable tick = new Runnable() {
        public void run() {
            main.removeCallbacks(this);
            if (current == null) {
                return;
            }
            if (current.load.finished() && at + 1 < list.size()) {
                if (ahead == null) {
                    resolve(list.get(at + 1), 0, false);
                }
                return;
            }
            main.postDelayed(this, 3000);
        }
    };

    public void onCompletion(MediaPlayer p) {
        if (p == mp) {
            next(true);
        }
    }

    public boolean onError(MediaPlayer p, int what, int extra) {
        if (p != mp || current == null) {
            return true;
        }
        android.util.Log.w("YaTube", "звук: " + what + "/" + extra);
        Source s = current;
        Track t = track();
        if (!prepared && s.original && t != null) {
            // Оригинал не отдался: следующая ссылка, а после них Яндекс.
            stopSound();
            loading = true;
            resolve(t, s.tried + 1, true);
            changed();
        } else {
            skipBroken();
        }
        return true;
    }

    private void skipBroken() {
        stopSound();
        loading = false;
        if (++failures > 3) {
            playing = false;
            say("Треки не играют. Проверь связь");
            return;
        }
        main.postDelayed(new Runnable() {
            final int g = gen;

            public void run() {
                if (g == gen) {
                    next(false);
                }
            }
        }, 1500);
    }

    public void onAudioFocusChange(int f) {
        if (mp == null || !prepared) {
            return;
        }
        if (f == AudioManager.AUDIOFOCUS_GAIN) {
            mp.setVolume(1, 1);
            if (resume) {
                resume = false;
                start();
            }
        } else if (f == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK) {
            mp.setVolume(0.3f, 0.3f);
        } else {
            // Звонок или навигатор: потом продолжим сами. Другой плеер — уже нет.
            resume = playing && f == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT;
            pause();
        }
    }

    private void loadCover(final Track t) {
        final String url = t.coverUrl(prefs.getInt("cover", 200));
        if (url == null) {
            return;
        }
        net.execute(new Runnable() {
            public void run() {
                try {
                    prepare();
                    byte[] b = Net.bytes(Net.open(url).getInputStream(), 2 << 20);
                    BitmapFactory.Options o = new BitmapFactory.Options();
                    // Полцвета — вдвое меньше памяти, на обложке этого не видно.
                    o.inPreferredConfig = Bitmap.Config.RGB_565;
                    final Bitmap bmp = BitmapFactory.decodeByteArray(b, 0, b.length, o);
                    ui(new Runnable() {
                        public void run() {
                            if (track() == t) {
                                cover = bmp;
                                changed();
                            }
                        }
                    });
                } catch (Exception e) {
                    android.util.Log.w("YaTube", "обложка: " + e);
                }
            }
        });
    }

    void quit() {
        playing = false;
        stopSound();
        dropAhead();
        audio.abandonAudioFocus(this);
        wifi.release();
        list = new ArrayList<Track>();
        at = -1;
        context.stopService(new Intent(context, Keep.class));
        changed();
    }
}
