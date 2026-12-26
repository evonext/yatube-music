package io.github.spolzermod.yamusicrs.lite;

import org.json.JSONArray;
import org.json.JSONObject;

final class Track {
    String id = "";
    String album = "";
    String title = "";
    String artists = "";
    String cover = "";
    String batch = "";
    int seconds;

    /** null, если трек закрыт и оригинала для него нет. */
    static Track parse(JSONObject v) {
        if (v == null || v.isNull("id")) {
            return null;
        }
        Track t = new Track();
        t.id = v.optString("id");
        t.title = v.optString("title");
        t.seconds = v.optInt("durationMs") / 1000;
        StringBuilder names = new StringBuilder();
        JSONArray a = v.optJSONArray("artists");
        for (int i = 0; a != null && i < a.length(); i++) {
            names.append(i > 0 ? ", " : "").append(a.optJSONObject(i).optString("name"));
        }
        t.artists = names.toString();
        t.cover = v.optString("coverUri");
        JSONArray albums = v.optJSONArray("albums");
        if (albums != null && albums.length() > 0) {
            t.album = albums.optJSONObject(0).optString("id");
        }
        String version = v.optString("version");
        String real = Originals.recognize(t.id, (t.title + " " + version).trim(), t.artists, t.seconds);
        if (real != null) {
            t.title = real;
        } else if (version.length() > 0) {
            t.title += " (" + version + ")";
        }
        if (t.title.length() == 0 || (!v.optBoolean("available", true) && !Originals.has(t.id))) {
            return null;
        }
        return t;
    }

    String fullId() {
        return album.length() == 0 ? id : id + ":" + album;
    }

    String coverUrl(int size) {
        if (cover.length() == 0) {
            return null;
        }
        return "https://" + cover.replaceFirst("^https?://", "").replace("%%", size + "x" + size);
    }
}
