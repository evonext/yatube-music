package io.github.spolzermod.yamusicrs.lite;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.DialogInterface;
import android.content.res.Configuration;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.os.Bundle;
import android.os.Handler;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.AbsListView;
import android.widget.AdapterView;
import android.widget.BaseAdapter;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.SeekBar;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONObject;

/** Один экран: плеер и список. Лёжа плеер слева, стоя сверху. */
public class Main extends Activity implements Player.Watcher {
    private static final int BACK = 0xFF0E0B16, PANEL = 0xFF1C1528, PINK = 0xFFFF3D7F, WHITE = 0xFFFFFFFF, GREY = 0xFFA39DB3, GREEN = 0xFF2ECC71;
    private static final int WAVE = 0, LIKES = 1, LISTS = 2, SEARCH = 3;

    private Player p;
    private float dp;
    private final Handler timer = new Handler();

    private Icon play, like;
    private ImageView cover;
    private TextView title, artists, badge, time, left, empty, code, hint;
    private SeekBar bar;
    private boolean dragging;
    private EditText query;
    private ListView view;
    private final TextView[] tabs = new TextView[4];

    private int tab = WAVE;
    /** Что показано: треки или плейлисты. */
    private List<Track> tracks = new ArrayList<Track>();
    private List<String> more = new ArrayList<String>();
    private List<String[]> lists = new ArrayList<String[]>();
    private boolean showLists;
    private boolean fetching;
    private int request;
    private boolean asking;

    @Override
    protected void onCreate(Bundle b) {
        super.onCreate(b);
        dp = getResources().getDisplayMetrics().density;
        // Большой экран — магнитола или планшет: кнопки и буквы крупнее.
        int side = Math.min(getResources().getDisplayMetrics().widthPixels, getResources().getDisplayMetrics().heightPixels);
        if (side / dp >= 560) {
            dp *= 1.300f;
        }
        p = Player.get(this);
        p.prefs.edit().putInt("cover", side >= 700 ? 400 : 200).commit();
        setVolumeControlStream(android.media.AudioManager.STREAM_MUSIC);
        if (p.api.signedIn()) {
            build();
            p.loadLikes();
        } else {
            login();
        }
    }

    @Override
    protected void onStart() {
        super.onStart();
        update(false);
        p.watcher = this;
        changed();
        timer.post(second);
    }

    @Override
    protected void onStop() {
        super.onStop();
        p.watcher = null;
        timer.removeCallbacks(second);
    }

    @Override
    public void onConfigurationChanged(Configuration c) {
        super.onConfigurationChanged(c);
        if (p.api.signedIn()) {
            build();
            changed();
        }
    }

    // ---------- вход ----------

    private void login() {
        LinearLayout box = column();
        box.setGravity(Gravity.CENTER);
        box.setBackgroundColor(BACK);
        box.setPadding(px(24), px(16), px(24), px(16));
        TextView name = label("YaTube Lite", 26, WHITE, true);
        name.setGravity(Gravity.CENTER);
        box.addView(name);
        TextView where = label("Открой ya.ru/device на телефоне или компьютере и введи код:", 17, GREY, false);
        where.setGravity(Gravity.CENTER);
        where.setPadding(0, px(14), 0, px(6));
        box.addView(where);
        code = label("…", 46, PINK, true);
        code.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        code.setGravity(Gravity.CENTER);
        box.addView(code);
        hint = label("Получаю код", 15, GREY, false);
        hint.setGravity(Gravity.CENTER);
        hint.setPadding(0, px(6), 0, px(14));
        box.addView(hint);
        TextView again = button("Новый код");
        again.setOnClickListener(new View.OnClickListener() {
            public void onClick(View v) {
                askCode();
            }
        });
        LinearLayout.LayoutParams a = at(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, 0);
        a.gravity = Gravity.CENTER_HORIZONTAL;
        box.addView(again, a);
        setContentView(box);
        askCode();
    }

    private void askCode() {
        final int mine = ++request;
        hint.setText("Получаю код");
        p.background(new Player.Job() {
            public void run() throws Exception {
                final JSONObject v = p.api.deviceCode();
                p.ui(new Runnable() {
                    public void run() {
                        code.setText(v.optString("user_code"));
                        hint.setText("Жду, пока введёшь. Код действует 5 минут");
                    }
                });
                long end = System.currentTimeMillis() + v.optLong("expires_in", 300) * 1000;
                while (mine == request && System.currentTimeMillis() < end && !isFinishing()) {
                    Thread.sleep(Math.max(3, v.optInt("interval", 5)) * 1000L);
                    boolean in = false;
                    try {
                        in = p.api.poll(v.optString("device_code"));
                    } catch (java.io.IOException e) {
                        // Сеть мигнула — спросим ещё раз.
                    }
                    if (in) {
                        p.api.uid();
                        p.ui(new Runnable() {
                            public void run() {
                                code = null;
                                hint = null;
                                build();
                                changed();
                                p.loadLikes();
                            }
                        });
                        return;
                    }
                }
            }
        });
    }

    // ---------- экран ----------

    private int px(float v) {
        return Math.round(v * dp);
    }

    private LinearLayout column() {
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.VERTICAL);
        return l;
    }

    private TextView label(String text, float size, int color, boolean bold) {
        TextView t = new TextView(this);
        t.setText(text);
        t.setTextSize(android.util.TypedValue.COMPLEX_UNIT_PX, size * dp);
        t.setTextColor(color);
        if (bold) {
            t.setTypeface(Typeface.DEFAULT_BOLD);
        }
        return t;
    }

    private static GradientDrawable round(int color, float radius) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(color);
        d.setCornerRadius(radius);
        return d;
    }

    @SuppressWarnings("deprecation")
    private TextView button(String text) {
        TextView t = label(text, 16, WHITE, true);
        t.setGravity(Gravity.CENTER);
        t.setPadding(px(22), px(12), px(22), px(12));
        t.setBackgroundDrawable(round(PINK, px(24)));
        t.setClickable(true);
        t.setFocusable(true);
        return t;
    }

    private static LinearLayout.LayoutParams at(int w, int h, float weight) {
        return new LinearLayout.LayoutParams(w, h, weight);
    }

    private void build() {
        boolean wide = getResources().getConfiguration().orientation == Configuration.ORIENTATION_LANDSCAPE;
        LinearLayout root = new LinearLayout(this);
        root.setBackgroundColor(BACK);
        root.setOrientation(wide ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        int fill = ViewGroup.LayoutParams.MATCH_PARENT, wrap = ViewGroup.LayoutParams.WRAP_CONTENT;
        root.addView(player(wide), wide ? at(0, fill, 1) : at(fill, wrap, 0));
        root.addView(list(), wide ? at(0, fill, 1.150f) : at(fill, 0, 1));
        setContentView(root);
        select(tab, false);
    }

    private View player(boolean wide) {
        int fill = ViewGroup.LayoutParams.MATCH_PARENT, wrap = ViewGroup.LayoutParams.WRAP_CONTENT;
        LinearLayout box = column();
        box.setBackgroundColor(PANEL);
        box.setPadding(px(14), px(10), px(14), px(10));
        box.setGravity(Gravity.CENTER_VERTICAL);

        cover = new ImageView(this);
        cover.setScaleType(ImageView.ScaleType.FIT_CENTER);
        LinearLayout words = column();
        words.setGravity(wide ? Gravity.CENTER_HORIZONTAL : Gravity.CENTER_VERTICAL);
        title = label("", 20, WHITE, true);
        title.setMaxLines(wide ? 1 : 2);
        title.setEllipsize(TextUtils.TruncateAt.END);
        artists = label("", 15, GREY, false);
        artists.setSingleLine();
        artists.setEllipsize(TextUtils.TruncateAt.END);
        badge = label("", 12, GREY, true);
        badge.setPadding(0, px(3), 0, 0);
        words.addView(title);
        words.addView(artists);
        words.addView(badge);
        if (wide) {
            box.addView(cover, at(fill, 0, 1));
            words.setPadding(0, px(8), 0, 0);
            box.addView(words, at(fill, wrap, 0));
        } else {
            LinearLayout top = new LinearLayout(this);
            top.setGravity(Gravity.CENTER_VERTICAL);
            top.addView(cover, at(px(96), px(96), 0));
            words.setPadding(px(12), 0, 0, 0);
            top.addView(words, at(0, wrap, 1));
            box.addView(top);
        }

        bar = new SeekBar(this);
        bar.setMax(1000);
        bar.getProgressDrawable().setColorFilter(PINK, android.graphics.PorterDuff.Mode.SRC_IN);
        GradientDrawable thumb = round(PINK, px(9));
        thumb.setSize(px(18), px(18));
        bar.setThumb(thumb);
        // Поля по высоте: иначе бегунок встаёт выше полоски.
        bar.setPadding(px(9), px(11), px(9), px(11));
        bar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            public void onProgressChanged(SeekBar s, int v, boolean user) {
                if (user) {
                    time.setText(clock((int) (p.duration() * (long) v / 1000)));
                }
            }

            public void onStartTrackingTouch(SeekBar s) {
                dragging = true;
            }

            public void onStopTrackingTouch(SeekBar s) {
                dragging = false;
                p.seek((int) (p.duration() * (long) s.getProgress() / 1000));
            }
        });
        LinearLayout line = new LinearLayout(this);
        line.setGravity(Gravity.CENTER_VERTICAL);
        time = label("0:00", 13, GREY, false);
        left = label("0:00", 13, GREY, false);
        line.addView(time);
        line.addView(bar, at(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        line.addView(left);
        box.addView(line, at(fill, wrap, 0));

        LinearLayout keys = new LinearLayout(this);
        keys.setGravity(Gravity.CENTER);
        Icon no = new Icon(this, Icon.BROKEN, 0);
        no.set(Icon.BROKEN, GREY);
        Icon prev = new Icon(this, Icon.PREV, 0x1AFFFFFF);
        play = new Icon(this, Icon.PLAY, PINK);
        Icon next = new Icon(this, Icon.NEXT, 0x1AFFFFFF);
        like = new Icon(this, Icon.HEART, 0);
        final Icon[] all = {no, prev, play, next, like};
        for (int i = 0; i < all.length; i++) {
            final int n = i;
            int size = px(i == 2 ? 66 : i == 0 || i == 4 ? 48 : 54);
            LinearLayout.LayoutParams a = at(size, size, 0);
            a.leftMargin = a.rightMargin = px(4);
            keys.addView(all[i], a);
            all[i].setOnClickListener(new View.OnClickListener() {
                public void onClick(View v) {
                    if (n == 0) {
                        p.dislike();
                    } else if (n == 1) {
                        p.prev();
                    } else if (n == 2) {
                        p.toggle();
                    } else if (n == 3) {
                        p.next(false);
                    } else {
                        p.like();
                    }
                }
            });
        }
        box.addView(keys, at(fill, wrap, 0));
        return box;
    }

    @SuppressWarnings("deprecation")
    private View list() {
        int fill = ViewGroup.LayoutParams.MATCH_PARENT, wrap = ViewGroup.LayoutParams.WRAP_CONTENT;
        LinearLayout box = column();
        LinearLayout row = new LinearLayout(this);
        String[] names = {"Волна", "Мне нравится", "Плейлисты", "Поиск"};
        for (int i = 0; i < names.length; i++) {
            final int n = i;
            TextView t = tabs[i] = label(names[i], 14, GREY, true);
            t.setGravity(Gravity.CENTER);
            t.setSingleLine();
            t.setEllipsize(TextUtils.TruncateAt.END);
            t.setClickable(true);
            t.setFocusable(true);
            t.setOnClickListener(new View.OnClickListener() {
                public void onClick(View v) {
                    select(n, true);
                }
            });
            row.addView(t, at(0, px(50), i == 1 ? 1.350f : 1));
        }
        Icon menu = new Icon(this, Icon.MORE, 0);
        menu.set(Icon.MORE, GREY);
        menu.setOnClickListener(new View.OnClickListener() {
            public void onClick(View v) {
                menu();
            }
        });
        row.addView(menu, at(px(44), px(50), 0));
        box.addView(row);

        query = new EditText(this);
        query.setHint("Артист или трек");
        query.setSingleLine();
        query.setTextColor(WHITE);
        query.setHintTextColor(GREY);
        query.setTextSize(android.util.TypedValue.COMPLEX_UNIT_PX, 18 * dp);
        query.setInputType(InputType.TYPE_CLASS_TEXT);
        query.setImeOptions(EditorInfo.IME_ACTION_SEARCH | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        query.setOnEditorActionListener(new TextView.OnEditorActionListener() {
            public boolean onEditorAction(TextView t, int action, KeyEvent e) {
                if (e == null || e.getAction() == KeyEvent.ACTION_DOWN) {
                    search();
                }
                return true;
            }
        });
        box.addView(query);

        view = new ListView(this);
        view.setDivider(null);
        view.setCacheColorHint(BACK);
        view.setScrollingCacheEnabled(false);
        view.setAdapter(rows);
        view.setOnItemClickListener(new AdapterView.OnItemClickListener() {
            public void onItemClick(AdapterView<?> a, View v, int n, long id) {
                pick(n);
            }
        });
        view.setOnScrollListener(new AbsListView.OnScrollListener() {
            public void onScrollStateChanged(AbsListView v, int s) {
            }

            public void onScroll(AbsListView v, int first, int seen, int all) {
                if (first + seen + 12 >= all && !more.isEmpty()) {
                    loadMore();
                }
            }
        });
        empty = label("", 16, GREY, false);
        empty.setGravity(Gravity.CENTER);
        empty.setPadding(px(20), px(20), px(20), px(20));
        FrameLayout frame = new FrameLayout(this);
        frame.addView(view);
        frame.addView(empty, new FrameLayout.LayoutParams(fill, fill));
        view.setEmptyView(empty);
        box.addView(frame, at(fill, 0, 1));
        return box;
    }

    /** Строки списка. Вид строки используется повторно, картинок в ней нет: листается без рывков. */
    private final BaseAdapter rows = new BaseAdapter() {
        public int getCount() {
            return showLists ? lists.size() : tracks.size() + (tab == LIKES && !tracks.isEmpty() ? 1 : 0);
        }

        public Object getItem(int n) {
            return null;
        }

        public long getItemId(int n) {
            return n;
        }

        public View getView(int n, View old, ViewGroup parent) {
            LinearLayout row = (LinearLayout) old;
            if (row == null) {
                row = new LinearLayout(Main.this);
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setMinimumHeight(px(58));
                row.setPadding(px(14), 0, px(14), 0);
                LinearLayout words = column();
                TextView a = label("", 17, WHITE, false), b = label("", 13, GREY, false);
                a.setSingleLine();
                a.setEllipsize(TextUtils.TruncateAt.END);
                b.setSingleLine();
                b.setEllipsize(TextUtils.TruncateAt.END);
                words.addView(a);
                words.addView(b);
                row.addView(words, at(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
                row.addView(label("", 13, GREY, false));
                row.setTag(new TextView[] {a, b, (TextView) row.getChildAt(1)});
            }
            TextView[] t = (TextView[]) row.getTag();
            if (showLists) {
                set(t, lists.get(n)[1], lists.get(n)[2] + " тр.", "", WHITE, GREY);
                return row;
            }
            if (tab == LIKES && n == 0) {
                set(t, "Перемешать всё", "Включить любимое в случайном порядке", "", PINK, GREY);
                return row;
            }
            Track x = tracks.get(tab == LIKES ? n - 1 : n);
            boolean now = x == p.track();
            boolean real = Originals.has(x.id) && p.prefs.getBoolean("originals", true);
            set(t, x.title, (real ? "● " : "") + x.artists, clock(x.seconds * 1000), now ? PINK : WHITE, real ? GREEN : GREY);
            return row;
        }

        private void set(TextView[] t, String a, String b, String c, int ink, int sub) {
            t[0].setText(a);
            t[0].setTextColor(ink);
            t[1].setText(b);
            t[1].setTextColor(sub);
            t[2].setText(c);
        }
    };

    // ---------- списки ----------

    private void select(int n, boolean tapped) {
        // Второе нажатие на «Волну» включает её.
        boolean start = tapped && n == tab;
        tab = n;
        for (int i = 0; i < tabs.length; i++) {
            tabs[i].setTextColor(i == n ? PINK : GREY);
        }
        query.setVisibility(n == SEARCH ? View.VISIBLE : View.GONE);
        if (n != SEARCH) {
            hideKeyboard();
        }
        if (n == WAVE) {
            request++;
            showLists = false;
            more = new ArrayList<String>();
            tracks = p.wave ? p.list : new ArrayList<Track>();
            empty.setText("Нажми большую кнопку, и заиграет «Моя волна»");
            if (!p.wave && start) {
                p.startWave();
            }
        } else if (n == SEARCH) {
            request++;
            showLists = false;
            tracks = new ArrayList<Track>();
            more = new ArrayList<String>();
            empty.setText("");
            query.requestFocus();
        } else if (n == LIKES) {
            open("Загружаю", new Source() {
                public void load() throws Exception {
                    ids = p.api.likedIds();
                }
            });
        } else {
            open("Загружаю", new Source() {
                public void load() throws Exception {
                    names = p.api.playlists();
                }
            });
        }
        rows.notifyDataSetChanged();
    }

    /** Содержимое вкладки, которое ещё надо получить. */
    private abstract static class Source {
        List<Track> found = new ArrayList<Track>();
        List<String> ids = new ArrayList<String>();
        List<String[]> names;

        abstract void load() throws Exception;
    }

    private void open(String wait, final Source s) {
        final int mine = ++request;
        showLists = false;
        fetching = false;
        tracks = new ArrayList<Track>();
        more = new ArrayList<String>();
        empty.setText(wait);
        rows.notifyDataSetChanged();
        p.background(new Player.Job() {
            public void run() throws Exception {
                try {
                    s.load();
                } catch (final Exception e) {
                    p.ui(new Runnable() {
                        public void run() {
                            if (mine == request) {
                                empty.setText(Net.why(e));
                            }
                        }
                    });
                    return;
                }
                p.ui(new Runnable() {
                    public void run() {
                        if (mine != request) {
                            return;
                        }
                        showLists = s.names != null;
                        if (showLists) {
                            lists = s.names;
                        }
                        tracks = s.found;
                        more = s.ids;
                        empty.setText(more.isEmpty() ? "Пусто" : "Загружаю");
                        rows.notifyDataSetChanged();
                        view.setSelection(0);
                        if (!more.isEmpty()) {
                            loadMore();
                        }
                    }
                });
            }
        });
    }

    private void loadMore() {
        if (fetching) {
            return;
        }
        fetching = true;
        final int mine = request;
        final List<String> part = new ArrayList<String>(more.subList(0, Math.min(60, more.size())));
        more = new ArrayList<String>(more.subList(part.size(), more.size()));
        p.background(new Player.Job() {
            public void run() throws Exception {
                List<Track> got = null;
                try {
                    got = p.api.tracks(part);
                } finally {
                    final List<Track> add = got;
                    p.ui(new Runnable() {
                        public void run() {
                            if (mine != request) {
                                return;
                            }
                            fetching = false;
                            if (add == null) {
                                more.addAll(0, part);
                                empty.setText("Нет связи");
                            } else {
                                tracks.addAll(add);
                                rows.notifyDataSetChanged();
                            }
                        }
                    });
                }
            }
        });
    }

    private void search() {
        final String text = query.getText().toString().trim();
        hideKeyboard();
        if (text.length() > 0) {
            open("Ищу", new Source() {
                public void load() throws Exception {
                    found = p.api.search(text);
                }
            });
        }
    }

    private void hideKeyboard() {
        ((InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE)).hideSoftInputFromWindow(query.getWindowToken(), 0);
    }

    private void pick(int n) {
        if (showLists) {
            final String kind = lists.get(n)[0];
            open("Загружаю", new Source() {
                public void load() throws Exception {
                    found = p.api.playlist(kind);
                }
            });
            return;
        }
        if (tab == WAVE) {
            p.play(n);
        } else if (tab == LIKES && n == 0) {
            List<String> ids = new ArrayList<String>();
            for (Track t : tracks) {
                ids.add(t.id);
            }
            ids.addAll(more);
            p.shuffle(ids);
        } else {
            p.playList(tracks, tab == LIKES ? n - 1 : n, more);
        }
        rows.notifyDataSetChanged();
    }

    private void update(boolean asked) {
        io.github.spolzermod.yamusicrs.Updater.check(this, "lite", asked, new io.github.spolzermod.yamusicrs.Updater.Opener() {
            public java.net.HttpURLConnection open(String url) throws Exception {
                Net.init(Main.this);
                return Net.open(url);
            }
        });
    }

    private void menu() {
        final int q = p.prefs.getInt("quality", 320);
        final boolean on = p.prefs.getBoolean("originals", true);
        String[] items = {"Качество: " + q + " кбит/с", "Без цензуры: " + (on ? "включено" : "выключено"), "Проверить обновления", "Закрыть программу", "Выйти из аккаунта"};
        new AlertDialog.Builder(this).setTitle("YaTube Lite").setItems(items, new DialogInterface.OnClickListener() {
            public void onClick(DialogInterface d, int n) {
                if (n == 0) {
                    p.prefs.edit().putInt("quality", q == 320 ? 192 : q == 192 ? 64 : 320).commit();
                    menu();
                } else if (n == 1) {
                    p.prefs.edit().putBoolean("originals", !on).commit();
                    menu();
                } else if (n == 2) {
                    update(true);
                } else if (n == 3) {
                    p.quit();
                    finish();
                } else {
                    p.quit();
                    p.api.signOut();
                    login();
                }
            }
        }).show();
    }

    // ---------- состояние ----------

    private final Runnable second = new Runnable() {
        public void run() {
            progress();
            timer.postDelayed(this, 1000);
        }
    };

    private void progress() {
        if (bar == null || dragging || code != null) {
            return;
        }
        int all = p.duration(), now = p.position();
        bar.setProgress(all > 0 ? (int) (now * 1000L / all) : 0);
        time.setText(clock(now));
        left.setText(clock(all));
    }

    public void changed() {
        if (code != null) {
            if (p.error != null) {
                hint.setText(p.error);
                p.error = null;
            }
            return;
        }
        if (title == null) {
            return;
        }
        Track t = p.track();
        title.setText(t == null ? "Моя волна" : t.title);
        artists.setText(t == null ? "" : t.artists);
        String state = p.error != null ? p.error : p.loading ? "Загружаю" : p.original ? "БЕЗ ЦЕНЗУРЫ • " + p.format : p.format;
        badge.setText(state);
        badge.setTextColor(p.error != null ? PINK : p.original && !p.loading ? GREEN : GREY);
        play.set(p.playing ? Icon.PAUSE : Icon.PLAY, WHITE);
        like.set(Icon.HEART, t != null && p.liked.contains(t.id) ? PINK : 0x66FFFFFF);
        if (p.cover != null) {
            cover.setImageBitmap(p.cover);
        } else {
            cover.setImageResource(R.drawable.icon);
        }
        if (tab == WAVE) {
            tracks = p.wave ? p.list : new ArrayList<Track>();
        }
        rows.notifyDataSetChanged();
        progress();
    }

    static String clock(int ms) {
        int s = Math.max(0, ms / 1000);
        return s / 60 + (s % 60 < 10 ? ":0" : ":") + s % 60;
    }
}
