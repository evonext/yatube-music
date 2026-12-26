package io.github.spolzermod.yamusicrs.lite;

import android.content.Context;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.security.KeyStore;
import java.security.Provider;
import java.security.cert.Certificate;
import java.security.cert.CertificateFactory;
import java.util.zip.GZIPInputStream;
import javax.net.ssl.HttpsURLConnection;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLSocketFactory;
import javax.net.ssl.TrustManagerFactory;
import org.conscrypt.Conscrypt;

/**
 * Сеть. Своего TLS у Android 4 мало: новые шифры и корневые сертификаты он не знает, поэтому
 * с приложением едут Conscrypt и список корней.
 */
final class Net {
    private static SSLSocketFactory ssl;

    static synchronized void init(Context c) throws Exception {
        if (ssl != null) {
            return;
        }
        Provider provider = Conscrypt.newProvider();
        KeyStore roots = KeyStore.getInstance(KeyStore.getDefaultType());
        roots.load(null, null);
        CertificateFactory factory = CertificateFactory.getInstance("X.509");
        int n = 0;
        for (String file : c.getAssets().list("roots")) {
            InputStream in = c.getAssets().open("roots/" + file);
            for (Certificate root : factory.generateCertificates(in)) {
                roots.setCertificateEntry("root" + n++, root);
            }
            in.close();
        }
        try {
            KeyStore system = KeyStore.getInstance("AndroidCAStore");
            system.load(null, null);
            for (String alias : java.util.Collections.list(system.aliases())) {
                roots.setCertificateEntry(alias, system.getCertificate(alias));
            }
        } catch (Exception e) {
            // Хватит и своих.
        }
        // Проверка цепочки — системная: своя у Conscrypt требует Android 7.
        TrustManagerFactory trust = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm());
        trust.init(roots);
        SSLContext context = SSLContext.getInstance("TLS", provider);
        context.init(null, trust.getTrustManagers(), null);
        ssl = context.getSocketFactory();
    }

    /** Соединение; заголовки парами «имя, значение». Токен сюда попадает только через Api. */
    static HttpURLConnection open(String url, String... headers) throws IOException {
        if (!url.startsWith("https://")) {
            throw new IOException("адрес не https");
        }
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        ((HttpsURLConnection) c).setSSLSocketFactory(ssl);
        c.setConnectTimeout(12000);
        c.setReadTimeout(25000);
        c.setRequestProperty("User-Agent", "Yandex-Music-API");
        for (int i = 0; i + 1 < headers.length; i += 2) {
            c.setRequestProperty(headers[i], headers[i + 1]);
        }
        return c;
    }

    static String text(HttpURLConnection c, String type, byte[] body) throws IOException {
        try {
            c.setRequestProperty("Accept-Encoding", "gzip");
            if (body != null) {
                c.setDoOutput(true);
                c.setRequestProperty("Content-Type", type);
                c.setFixedLengthStreamingMode(body.length);
                OutputStream out = c.getOutputStream();
                out.write(body);
                out.close();
            }
            int code = c.getResponseCode();
            InputStream in = code >= 400 ? c.getErrorStream() : c.getInputStream();
            if (in != null && "gzip".equalsIgnoreCase(c.getContentEncoding())) {
                in = new GZIPInputStream(in);
            }
            String s = in == null ? "" : new String(bytes(in, 16 << 20), "UTF-8");
            // Ответ OAuth «ещё не ввели код» приходит с кодом 400: его разбирает вызвавший.
            if (code >= 400 && !s.startsWith("{")) {
                throw new IOException("HTTP " + code);
            }
            return s;
        } finally {
            c.disconnect();
        }
    }

    static byte[] bytes(InputStream in, int limit) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] buf = new byte[16384];
        for (int n; (n = in.read(buf)) > 0; ) {
            out.write(buf, 0, n);
            if (out.size() > limit) {
                throw new IOException("слишком большой ответ");
            }
        }
        in.close();
        return out.toByteArray();
    }

    /** Понятное слово вместо имени исключения. */
    static String why(Exception e) {
        String s = String.valueOf(e.getMessage());
        if (e instanceof javax.net.ssl.SSLException) {
            return "Нет защищённого соединения. Проверь дату и время на устройстве (" + s + ")";
        }
        if (e instanceof java.net.UnknownHostException || e instanceof java.net.ConnectException || e instanceof java.net.SocketTimeoutException) {
            return "Нет связи";
        }
        return e.getMessage() == null ? e.getClass().getSimpleName() : s;
    }

    private Net() {
    }
}
