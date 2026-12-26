package io.github.spolzermod.yamusicrs.lite;

import android.content.Context;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * Подмена зацензуренных треков на оригинал: те же две базы, что в полной версии (ym-liberty-db и
 * FckCensorData). Снимок лежит в приложении, раз в сутки список перечитывается с GitHub.
 */
final class Originals {
    private static final String LIBERTY = "https://raw.githubusercontent.com/gagayhhad-tech/ym-liberty-db/main/list.json";
    private static final Map<String, List<String>> urls = new HashMap<String, List<String>>();
    private static final Map<String, String> titles = new HashMap<String, String>();
    /** Номер в базе → название, артисты, длина. */
    private static final Map<String, Object[]> names = new HashMap<String, Object[]>();
    /** Название без регистра и знаков → номера в базе. */
    private static final Map<String, List<String>> index = new HashMap<String, List<String>>();
    /** Номер в каталоге → номер той же песни в базе. */
    private static final Map<String, String> aliases = new HashMap<String, String>();

    static synchronized void load(Context c) throws Exception {
        if (!urls.isEmpty()) {
            return;
        }
        File fresh = new File(c.getFilesDir(), "liberty.json");
        if (fresh.exists()) {
            try {
                addFlat(new JSONObject(new String(Net.bytes(new FileInputStream(fresh), 8 << 20), "UTF-8")));
            } catch (Exception e) {
                fresh.delete();
            }
        }
        JSONObject db = new JSONObject(new String(Net.bytes(c.getAssets().open("originals.json"), 8 << 20), "UTF-8"));
        JSONObject u = db.optJSONObject("urls");
        for (Iterator<String> i = u.keys(); i.hasNext(); ) {
            String id = i.next();
            JSONArray list = u.optJSONArray(id);
            for (int k = 0; list != null && k < list.length(); k++) {
                add(id, list.optString(k));
            }
        }
        JSONObject t = db.optJSONObject("titles");
        for (Iterator<String> i = t == null ? null : t.keys(); i != null && i.hasNext(); ) {
            String id = i.next();
            titles.put(id, t.optString(id));
        }
        JSONObject n = db.optJSONObject("names");
        for (Iterator<String> i = n == null ? null : n.keys(); i != null && i.hasNext(); ) {
            String id = i.next();
            JSONArray a = n.optJSONArray(id);
            if (a == null || !urls.containsKey(id)) {
                continue;
            }
            names.put(id, new Object[] {a.optString(0), artists(a.optString(1)), a.optInt(2)});
            String key = norm(a.optString(0));
            List<String> ids = index.get(key);
            if (ids == null) {
                index.put(key, ids = new ArrayList<String>());
            }
            ids.add(id);
        }
    }

    /** Раз в сутки перечитать базу. Зовётся из фонового потока. */
    static void update(Context c) {
        File file = new File(c.getFilesDir(), "liberty.json");
        if (System.currentTimeMillis() - file.lastModified() < 24 * 3600 * 1000L) {
            return;
        }
        try {
            String s = Net.text(Net.open(LIBERTY), null, null);
            JSONObject v = new JSONObject(s);
            if (v.optJSONObject("tracks").length() < 100) {
                return;
            }
            FileOutputStream out = new FileOutputStream(file);
            out.write(s.getBytes("UTF-8"));
            out.close();
            synchronized (Originals.class) {
                addFlat(v);
            }
        } catch (Exception e) {
            android.util.Log.w("YaTube", "база: " + e);
        }
    }

    private static void addFlat(JSONObject v) {
        JSONObject t = v.optJSONObject("tracks");
        for (Iterator<String> i = t == null ? null : t.keys(); i != null && i.hasNext(); ) {
            String id = i.next();
            add(id, t.optString(id));
        }
    }

    private static void add(String id, String url) {
        String u = url.contains("://") ? url : "https://" + url;
        // Аудио берём только по https: список приходит из сети.
        if (!u.startsWith("https://") || !id.matches("\\d+")) {
            return;
        }
        List<String> list = urls.get(id);
        if (list == null) {
            urls.put(id, list = new ArrayList<String>(1));
        }
        if (!list.contains(u)) {
            list.add(u);
        }
    }

    private static String key(String id) {
        int i = id.indexOf(':');
        String k = i < 0 ? id : id.substring(0, i);
        String alias = aliases.get(k);
        return alias == null ? k : alias;
    }

    static synchronized boolean has(String id) {
        return urls.containsKey(key(id));
    }

    static synchronized List<String> of(String id) {
        List<String> list = urls.get(key(id));
        return list == null ? new ArrayList<String>() : new ArrayList<String>(list);
    }

    /** Найти ту же песню в базе по названию, артисту и длине. Вернуть настоящее название. */
    static synchronized String recognize(String id, String title, String by, int seconds) {
        if (urls.containsKey(id)) {
            return titles.get(id);
        }
        String shown = norm(title);
        if (shown.length() == 0 || seconds <= 0) {
            return null;
        }
        Set<String> who = artists(by);
        List<String> found = index.get(shown);
        if (found != null) {
            for (String x : found) {
                if (fits(x, who, seconds)) {
                    aliases.put(id, x);
                    return null;
                }
            }
        } else if (shown.indexOf('*') >= 0 && shown.replace("*", "").length() > 0) {
            // Звёздочка в названии стоит вместо одной закрытой буквы.
            for (Map.Entry<String, List<String>> e : index.entrySet()) {
                if (!sameTitle(shown, e.getKey())) {
                    continue;
                }
                for (String x : e.getValue()) {
                    if (fits(x, who, seconds)) {
                        aliases.put(id, x);
                        return (String) names.get(x)[0];
                    }
                }
            }
        }
        return null;
    }

    @SuppressWarnings("unchecked")
    private static boolean fits(String id, Set<String> who, int seconds) {
        Object[] n = names.get(id);
        if (n == null || Math.abs((Integer) n[2] - seconds) > 3) {
            return false;
        }
        for (String a : (Set<String>) n[1]) {
            if (who.contains(a)) {
                return true;
            }
        }
        return false;
    }

    static boolean sameTitle(String shown, String real) {
        if (shown.length() != real.length()) {
            return false;
        }
        for (int i = 0; i < shown.length(); i++) {
            if (shown.charAt(i) != '*' && shown.charAt(i) != real.charAt(i)) {
                return false;
            }
        }
        return true;
    }

    /** Название без регистра, знаков и «feat. …». */
    static String norm(String s) {
        s = s.toLowerCase(Locale.ROOT).replace('ё', 'е');
        int cut = s.length();
        for (String m : new String[] {"(feat", "[feat", " feat.", " feat ", "(ft", " ft."}) {
            int i = s.indexOf(m);
            if (i >= 0 && i < cut) {
                cut = i;
            }
        }
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < cut; i++) {
            char c = s.charAt(i);
            if (Character.isLetterOrDigit(c) || c == '*') {
                out.append(c);
            }
        }
        return out.toString();
    }

    static Set<String> artists(String s) {
        s = s.toLowerCase(Locale.ROOT).replace(" feat. ", ",").replace(" feat ", ",").replace(" ft. ", ",").replace(" & ", ",");
        Set<String> out = new HashSet<String>();
        for (String a : s.split("[,;/]")) {
            a = norm(a);
            if (a.length() > 0) {
                out.add(a);
            }
        }
        return out;
    }

    private Originals() {
    }
}
