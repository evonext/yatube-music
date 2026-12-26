package io.github.spolzermod.yamusicrs.lite;

import android.content.Context;
import android.content.SharedPreferences;
import android.os.Build;
import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.URL;
import java.net.URLEncoder;
import java.security.MessageDigest;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.TimeZone;
import java.util.UUID;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Запросы к Яндекс Музыке: те же, что у полной версии, но только нужное. */
final class Api {
    static final String WAVE = "user:onyourwave";
    private static final String BASE = "https://api.music.yandex.net";
    private static final String OAUTH = "https://oauth.yandex.ru";
    private static final String CLIENT_ID = "23cabbbdc6cd418abb4b39c32c41195d";
    private static final String CLIENT_SECRET = "53bc75238f0c4d08a118e51fe9203300";
    private static final String SALT = "XGRlBW9FXlekgbPrRHuSiA";
    private static final String WAVE_FROM = "desktop-wave_landing_screen-my_wave-radio-default";

    private final SharedPreferences prefs;
    private final String device;

    Api(Context c) {
        prefs = c.getSharedPreferences("yatube", Context.MODE_PRIVATE);
        String id = prefs.getString("device", null);
        if (id == null) {
            id = UUID.randomUUID().toString().replace("-", "");
            prefs.edit().putString("device", id).commit();
        }
        device = id;
    }

    // ---------- вход ----------

    boolean signedIn() {
        return prefs.contains("token");
    }

    void signOut() {
        prefs.edit().remove("token").remove("refresh").remove("expires").remove("uid").commit();
    }

    /** Код для ya.ru/device: user_code показать, device_code — для poll. */
    JSONObject deviceCode() throws Exception {
        JSONObject v = oauth("/device/code", "client_id", CLIENT_ID, "device_id", device,
                "device_name", "YaTube Lite (" + Build.MODEL + ")", "scope", "music:content music:read music:write");
        if (!v.has("user_code")) {
            throw new IOException(v.optString("error_description", "Яндекс не выдал код входа"));
        }
        return v;
    }

    /** true — вошли, false — код ещё не ввели. */
    boolean poll(String code) throws Exception {
        JSONObject v = oauth("/token", "grant_type", "device_code", "code", code, "client_id", CLIENT_ID, "client_secret", CLIENT_SECRET);
        if (save(v)) {
            return true;
        }
        String e = v.optString("error");
        if (e.equals("authorization_pending") || e.equals("slow_down")) {
            return false;
        }
        throw new IllegalStateException(v.optString("error_description", "вход не удался"));
    }

    /** Продлить вход, если до конца меньше месяца. */
    void refresh() {
        long left = prefs.getLong("expires", 0) - System.currentTimeMillis();
        String token = prefs.getString("refresh", null);
        if (token == null || left > 30L * 24 * 3600 * 1000) {
            return;
        }
        try {
            save(oauth("/token", "grant_type", "refresh_token", "refresh_token", token, "client_id", CLIENT_ID, "client_secret", CLIENT_SECRET));
        } catch (Exception e) {
            android.util.Log.w("YaTube", "токен: " + e);
        }
    }

    private boolean save(JSONObject v) {
        String token = v.optString("access_token");
        if (token.length() == 0) {
            return false;
        }
        SharedPreferences.Editor e = prefs.edit().putString("token", token);
        if (v.has("refresh_token")) {
            e.putString("refresh", v.optString("refresh_token"));
        }
        e.putLong("expires", System.currentTimeMillis() + v.optLong("expires_in", 0) * 1000).commit();
        return true;
    }

    private JSONObject oauth(String path, String... form) throws Exception {
        return new JSONObject(Net.text(Net.open(OAUTH + path), "application/x-www-form-urlencoded", form(form)));
    }

    // ---------- запросы ----------

    private static byte[] form(String... kv) throws IOException {
        StringBuilder b = new StringBuilder();
        for (int i = 0; i + 1 < kv.length; i += 2) {
            b.append(i > 0 ? "&" : "").append(kv[i]).append('=').append(URLEncoder.encode(kv[i + 1], "UTF-8"));
        }
        return b.toString().getBytes("UTF-8");
    }

    private HttpURLConnection open(String url, boolean desktop) throws IOException {
        if (url.startsWith("/")) {
            url = BASE + url;
        }
        HttpURLConnection c = Net.open(url, "Accept-Language", "ru",
                "X-Yandex-Music-Client", desktop ? "YandexMusicDesktopAppWindows/5.126.1" : "YandexMusicAndroid/24023621");
        if (desktop) {
            String uuid = device.substring(0, 8) + "-" + device.substring(8, 12) + "-" + device.substring(12, 16) + "-" + device.substring(16, 20) + "-" + device.substring(20);
            c.setRequestProperty("X-Yandex-Music-Device", "manufacturer=; model=; uuid=" + uuid + "; os=win32; os_version=; device_id=" + hash("SHA-256", device) + "; clid=0");
            c.setRequestProperty("X-Yandex-Music-Without-Invocation-Info", "1");
        }
        // Токен уходит только на серверы Яндекса.
        String host = new URL(url).getHost();
        String token = prefs.getString("token", null);
        if (token != null && (host.endsWith(".yandex.net") || host.endsWith(".yandex.ru"))) {
            c.setRequestProperty("Authorization", "OAuth " + token);
        }
        return c;
    }

    private static JSONObject checked(String s) throws Exception {
        JSONObject v;
        try {
            v = new JSONObject(s);
        } catch (JSONException e) {
            throw new IOException("Непонятный ответ Яндекса");
        }
        JSONObject e = v.optJSONObject("error");
        if (e != null) {
            throw new IOException(e.optString("message", e.optString("name", "ошибка Яндекса")));
        }
        return v;
    }

    private Object get(String path) throws Exception {
        return checked(Net.text(open(path, false), null, null)).opt("result");
    }

    private Object post(String path, String... form) throws Exception {
        return checked(Net.text(open(path, false), "application/x-www-form-urlencoded", form(form))).opt("result");
    }

    private JSONObject json(String path, JSONObject body) throws Exception {
        JSONObject v = checked(Net.text(open(path, true), "application/json", body.toString().getBytes("UTF-8")));
        JSONObject r = v.optJSONObject("result");
        return r == null ? v : r;
    }

    static String hash(String kind, String s) {
        try {
            StringBuilder out = new StringBuilder();
            for (byte b : MessageDigest.getInstance(kind).digest(s.getBytes("UTF-8"))) {
                out.append(Character.forDigit(b >> 4 & 15, 16)).append(Character.forDigit(b & 15, 16));
            }
            return out.toString();
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    String uid() throws Exception {
        String uid = prefs.getString("uid", null);
        if (uid == null) {
            JSONObject a = ((JSONObject) get("/account/status")).optJSONObject("account");
            uid = a == null ? "" : a.optString("uid");
            if (uid.length() == 0) {
                throw new IOException("Яндекс не узнал вход, войди заново");
            }
            prefs.edit().putString("uid", uid).commit();
        }
        return uid;
    }

    // ---------- волна ----------

    static final class Batch {
        String session;
        final List<Track> tracks = new ArrayList<Track>();
        final List<String> liked = new ArrayList<String>();
    }

    /** Новая волна, а с `session` — её продолжение; `queue` — прошлый и нынешний трек. */
    Batch wave(String session, List<String> queue, JSONArray feedbacks) throws Exception {
        JSONObject v = null;
        if (session != null) {
            JSONObject body = new JSONObject().put("queue", new JSONArray(queue));
            if (feedbacks.length() > 0) {
                body.put("feedbacks", feedbacks);
            }
            try {
                v = json("/rotor/session/" + session + "/tracks", body);
            } catch (IOException e) {
                android.util.Log.w("YaTube", "сессия: " + e);
            }
        }
        Batch b = new Batch();
        b.session = session;
        if (v == null) {
            v = json("/rotor/session/new", new JSONObject().put("seeds", new JSONArray().put(WAVE))
                    .put("includeTracksInResponse", true).put("includeWaveModel", true).put("interactive", true));
            b.session = v.optString("radioSessionId");
        }
        JSONArray list = v.optJSONArray("sequence");
        for (int i = 0; list != null && i < list.length(); i++) {
            JSONObject it = list.optJSONObject(i);
            Track t = Track.parse(it.optJSONObject("track"));
            if (t != null) {
                t.batch = v.optString("batchId");
                b.tracks.add(t);
                if (it.optBoolean("liked")) {
                    b.liked.add(t.id);
                }
            }
        }
        return b;
    }

    /** Событие волны: radioStarted, trackStarted, trackFinished, skip, like, unlike, dislike. */
    static JSONObject event(String kind, Track t, double played) {
        SimpleDateFormat f = new SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'", Locale.US);
        f.setTimeZone(TimeZone.getTimeZone("UTC"));
        try {
            JSONObject e = new JSONObject().put("type", kind).put("timestamp", f.format(new Date()));
            JSONObject body = new JSONObject().put("event", e).put("from", WAVE_FROM);
            if (t == null) {
                e.put("from", WAVE_FROM);
                return body;
            }
            e.put("trackId", t.fullId());
            if (played >= 0) {
                e.put("totalPlayedSeconds", played);
            }
            if (kind.equals("trackFinished")) {
                e.put("trackLengthSeconds", t.seconds);
            }
            return t.batch.length() == 0 ? body : body.put("batchId", t.batch);
        } catch (JSONException x) {
            throw new IllegalStateException(x);
        }
    }

    void feedback(String session, JSONObject event) throws Exception {
        json("/rotor/session/" + session + "/feedback/", event);
    }

    // ---------- списки ----------

    private static List<Track> parse(JSONArray a, String inner) {
        List<Track> out = new ArrayList<Track>();
        for (int i = 0; a != null && i < a.length(); i++) {
            JSONObject v = a.optJSONObject(i);
            Track t = Track.parse(v == null || inner == null ? v : v.optJSONObject(inner));
            if (t != null) {
                out.add(t);
            }
        }
        return out;
    }

    List<String> likedIds() throws Exception {
        JSONObject lib = ((JSONObject) get("/users/" + uid() + "/likes/tracks")).optJSONObject("library");
        JSONArray a = lib == null ? null : lib.optJSONArray("tracks");
        List<String> ids = new ArrayList<String>();
        for (int i = 0; a != null && i < a.length(); i++) {
            ids.add(a.optJSONObject(i).optString("id"));
        }
        return ids;
    }

    /** Треки по номерам, в том же порядке. */
    List<Track> tracks(List<String> ids) throws Exception {
        StringBuilder b = new StringBuilder();
        for (String id : ids) {
            b.append(b.length() > 0 ? "," : "").append(id);
        }
        java.util.HashMap<String, Track> got = new java.util.HashMap<String, Track>();
        for (Track t : parse((JSONArray) post("/tracks", "track-ids", b.toString()), null)) {
            got.put(t.id, t);
        }
        List<Track> out = new ArrayList<Track>();
        for (String id : ids) {
            if (got.containsKey(id)) {
                out.add(got.get(id));
            }
        }
        return out;
    }

    List<Track> search(String text) throws Exception {
        JSONObject v = (JSONObject) get("/search?type=track&page=0&nocorrect=false&text=" + URLEncoder.encode(text, "UTF-8"));
        JSONObject t = v.optJSONObject("tracks");
        return parse(t == null ? null : t.optJSONArray("results"), null);
    }

    /** Плейлисты: пары «код, название». */
    List<String[]> playlists() throws Exception {
        JSONArray a = (JSONArray) get("/users/" + uid() + "/playlists/list");
        List<String[]> out = new ArrayList<String[]>();
        for (int i = 0; i < a.length(); i++) {
            JSONObject p = a.optJSONObject(i);
            out.add(new String[] {p.optString("kind"), p.optString("title"), p.optString("trackCount")});
        }
        return out;
    }

    List<Track> playlist(String kind) throws Exception {
        return parse(((JSONObject) get("/users/" + uid() + "/playlists/" + kind)).optJSONArray("tracks"), "track");
    }

    void like(Track t, boolean on) throws Exception {
        post("/users/" + uid() + "/likes/tracks/" + (on ? "add-multiple" : "remove"), "track-ids", t.fullId());
    }

    void dislike(Track t) throws Exception {
        post("/users/" + uid() + "/dislikes/tracks/add-multiple", "track-ids", t.fullId());
    }

    // ---------- звук ----------

    /** Ссылка на mp3 и его битрейт. `limit` — наибольший битрейт из настроек. */
    String[] stream(Track t, int limit) throws Exception {
        JSONArray a = (JSONArray) get("/tracks/" + t.id + "/download-info");
        JSONObject best = null;
        for (int i = 0; i < a.length(); i++) {
            JSONObject x = a.optJSONObject(i);
            if (!x.optString("codec").equals("mp3") || (best != null && x.optBoolean("preview") && !best.optBoolean("preview"))) {
                continue;
            }
            int was = best == null ? 0 : best.optInt("bitrateInKbps"), now = x.optInt("bitrateInKbps");
            // Самый большой из тех, что не выше предела; все выше — самый маленький.
            if (best == null || (best.optBoolean("preview") && !x.optBoolean("preview"))
                    || (now <= limit ? was > limit || now > was : was > limit && now < was)) {
                best = x;
            }
        }
        if (best == null) {
            throw new IOException("у трека нет mp3");
        }
        String info = best.optString("downloadInfoUrl");
        String host = new URL(info).getHost();
        if (!host.endsWith(".yandex.net") && !host.endsWith(".yandex.ru")) {
            throw new IOException("адрес не на сервере Яндекса");
        }
        String xml = xml(open(info, false));
        String path = tag(xml, "path");
        String sign = hash("MD5", SALT + path.substring(1) + tag(xml, "s"));
        return new String[] {"https://" + tag(xml, "host") + "/get-mp3/" + sign + "/" + tag(xml, "ts") + path, "MP3 " + best.optInt("bitrateInKbps")};
    }

    private static String xml(HttpURLConnection c) throws IOException {
        try {
            return new String(Net.bytes(c.getInputStream(), 1 << 16), "UTF-8");
        } finally {
            c.disconnect();
        }
    }

    static String tag(String xml, String name) throws IOException {
        int i = xml.indexOf("<" + name + ">"), j = xml.indexOf("</" + name + ">");
        if (i < 0 || j < i) {
            throw new IOException("нет ссылки на звук");
        }
        return xml.substring(i + name.length() + 2, j);
    }
}
