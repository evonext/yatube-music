package io.github.spolzermod.yamusicrs.lite;

import java.io.BufferedReader;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.io.RandomAccessFile;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Звук для системного плеера. Сам MediaPlayer на Android 4 к нынешним серверам не подключится,
 * поэтому трек качаем мы, а плеер берёт его с адреса 127.0.0.1 прямо по мере загрузки. После
 * обрыва загрузка продолжается с того же байта.
 */
final class Stream {
    /** Одна загрузка: файл растёт, пока плеер из него читает. */
    static final class Load extends Thread {
        final String url;
        final File file;
        long total = -1;
        long done;
        boolean failed;
        private boolean dropped;
        private boolean gone;

        Load(String url, File file) {
            super("load");
            this.url = url;
            this.file = file;
        }

        @Override
        public void run() {
            int tries = 0;
            while (!finished() && !isDropped() && !gone && tries < 6) {
                long before = done;
                try {
                    pull();
                } catch (Exception e) {
                    android.util.Log.w("YaTube", "загрузка: " + e);
                }
                tries = done > before ? 0 : tries + 1;
                if (!finished() && !isDropped() && !gone) {
                    pause(tries * 700L);
                }
            }
            synchronized (this) {
                failed = !finished();
                notifyAll();
            }
            if (isDropped()) {
                file.delete();
            }
        }

        private static void pause(long ms) {
            try {
                Thread.sleep(ms);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
        }

        private void pull() throws IOException {
            HttpURLConnection c = done == 0 ? Net.open(url) : Net.open(url, "Range", "bytes=" + done + "-");
            c.setRequestProperty("Accept-Encoding", "identity");
            RandomAccessFile out = new RandomAccessFile(file, "rw");
            try {
                int code = c.getResponseCode();
                // Файла нет или нельзя: повторять незачем, пусть играет другой источник.
                gone = code >= 400 && code < 500;
                if (code != 200 && code != 206) {
                    throw new IOException("HTTP " + code);
                }
                InputStream in = c.getInputStream();
                String size = c.getHeaderField("Content-Length");
                synchronized (this) {
                    // Сервер мог не понять Range и начать сначала.
                    if (code == 200) {
                        done = 0;
                    }
                    if (size == null) {
                        throw new IOException("нет длины");
                    }
                    total = done + Long.parseLong(size);
                    notifyAll();
                }
                out.seek(done);
                byte[] buf = new byte[16384];
                for (int n; !isDropped() && (n = in.read(buf)) > 0; ) {
                    out.write(buf, 0, n);
                    synchronized (this) {
                        done += n;
                        notifyAll();
                    }
                }
            } finally {
                out.close();
                c.disconnect();
            }
        }

        synchronized boolean finished() {
            return total > 0 && done >= total;
        }

        synchronized boolean isDropped() {
            return dropped;
        }

        synchronized void drop() {
            dropped = true;
            notifyAll();
            if (finished() || failed) {
                file.delete();
            }
        }

        /** Подождать байт `at`. false — его не будет. */
        synchronized boolean await(long at) {
            while (!dropped && !failed && (total < 0 || (at >= done && at < total))) {
                try {
                    wait(30000);
                } catch (InterruptedException e) {
                    return false;
                }
            }
            return !dropped && total > 0 && at < done;
        }
    }

    private final ServerSocket server;
    private final Map<String, Load> loads = new ConcurrentHashMap<String, Load>();
    private int next;

    Stream() throws IOException {
        server = new ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"));
        Thread t = new Thread("stream") {
            @Override
            public void run() {
                while (true) {
                    try {
                        final Socket s = server.accept();
                        new Thread("stream-client") {
                            @Override
                            public void run() {
                                serve(s);
                            }
                        }.start();
                    } catch (IOException e) {
                        return;
                    }
                }
            }
        };
        t.setDaemon(true);
        t.start();
    }

    /** Адрес для плеера. */
    synchronized String publish(Load load) {
        String key = "/" + ++next + ".mp3";
        loads.clear();
        loads.put(key, load);
        return "http://127.0.0.1:" + server.getLocalPort() + key;
    }

    private void serve(Socket s) {
        try {
            s.setSoTimeout(30000);
            BufferedReader in = new BufferedReader(new InputStreamReader(s.getInputStream(), "ISO-8859-1"), 1024);
            String[] first = String.valueOf(in.readLine()).split(" ");
            long from = 0;
            long to = -1;
            boolean part = false;
            for (String h; (h = in.readLine()) != null && h.length() > 0; ) {
                if (h.toLowerCase(java.util.Locale.ROOT).startsWith("range: bytes=")) {
                    String[] r = h.substring(13).trim().split("-");
                    from = Long.parseLong(r[0].trim());
                    to = r.length > 1 && r[1].trim().length() > 0 ? Long.parseLong(r[1].trim()) : -1;
                    part = true;
                }
            }
            Load load = first.length > 1 ? loads.get(first[1]) : null;
            OutputStream out = s.getOutputStream();
            if (load == null || !load.await(from)) {
                out.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".getBytes("ISO-8859-1"));
                return;
            }
            long last = to < 0 ? load.total - 1 : Math.min(to, load.total - 1);
            String head = (part ? "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes " + from + "-" + last + "/" + load.total + "\r\n" : "HTTP/1.1 200 OK\r\n")
                    + "Content-Type: audio/mpeg\r\nAccept-Ranges: bytes\r\nContent-Length: " + (last - from + 1) + "\r\nConnection: close\r\n\r\n";
            out.write(head.getBytes("ISO-8859-1"));
            if (first[0].equals("HEAD")) {
                return;
            }
            RandomAccessFile file = new RandomAccessFile(load.file, "r");
            try {
                byte[] buf = new byte[16384];
                file.seek(from);
                while (from <= last && load.await(from)) {
                    long ready;
                    synchronized (load) {
                        ready = Math.min(load.done, last + 1) - from;
                    }
                    int n = file.read(buf, 0, (int) Math.min(buf.length, ready));
                    if (n <= 0) {
                        break;
                    }
                    out.write(buf, 0, n);
                    from += n;
                }
            } finally {
                file.close();
            }
        } catch (Exception e) {
            // Плеер закрыл соединение: перемотал или перешёл на другой трек.
        } finally {
            try {
                s.close();
            } catch (IOException e) {
                // Уже закрыт.
            }
        }
    }
}
