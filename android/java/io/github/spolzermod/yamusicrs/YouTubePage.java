package io.github.spolzermod.yamusicrs;

import android.app.Activity;
import android.app.Dialog;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.webkit.CookieManager;
import android.webkit.JavascriptInterface;
import android.webkit.JsResult;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * Страница YouTube Music. Живёт без окна и так играет в фоне: пока WebView никуда не вставлен,
 * система считает его видимым. Окно он получает только на время входа в аккаунт.
 */
public class YouTubePage {
    private static final Handler main = new Handler(Looper.getMainLooper());
    private static WebView view;
    private static Dialog dialog;
    private static String script;
    private static volatile boolean ours;

    static native void message(String text);
    static native void closed();
    static native void failed(String why);

    /** Вызывается из Rust с любого потока: что сделать и с чем (адрес или скрипт). */
    public static void command(final Activity activity, final String what, final String arg) {
        main.post(new Runnable() {
            public void run() {
                try {
                    perform(activity, what, arg);
                } catch (RuntimeException e) {
                    // WebView на телефоне выключен или как раз обновляется.
                    failed(String.valueOf(e.getMessage()));
                }
            }
        });
    }

    private static void perform(Activity activity, String what, String arg) {
        if ("script".equals(what)) {
            script = arg;
        } else if ("run".equals(what)) {
            if (view != null) {
                view.evaluateJavascript(arg, null);
            }
        } else if ("hide".equals(what)) {
            if (dialog != null) {
                dialog.dismiss();
            }
        } else if ("home".equals(what)) {
            // Окно открыто — в нём входят в аккаунт: не сбивать.
            if (dialog == null) {
                page(activity).loadUrl(arg);
            }
        } else if ("show".equals(what)) {
            show(activity, arg);
        }
    }

    private static WebView page(Activity activity) {
        if (view != null) {
            return view;
        }
        WebView v = new WebView(activity);
        WebSettings s = v.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(false);
        v.setBackgroundColor(Color.BLACK);
        v.addJavascriptInterface(new Object() {
            @JavascriptInterface
            public void postMessage(String text) {
                if (ours) {
                    message(text);
                }
            }
        }, "ipc");
        v.setWebViewClient(new WebViewClient() {
            public void onPageStarted(WebView w, String url, Bitmap icon) {
                ours = url.startsWith("https://music.youtube.com/");
                w.evaluateJavascript(script, null);
            }

            public void onPageFinished(WebView w, String url) {
                w.evaluateJavascript(script, null);
            }

            // Ссылки «открыть в приложении» (intent:, vnd.youtube:) увели бы музыку из плеера.
            public boolean shouldOverrideUrlLoading(WebView w, WebResourceRequest r) {
                String scheme = r.getUrl().getScheme();
                return !"https".equals(scheme) && !"http".equals(scheme);
            }

            // Без ответа система закрыла бы всё приложение вместе со страницей.
            public boolean onRenderProcessGone(WebView w, RenderProcessGoneDetail detail) {
                if (dialog != null) {
                    dialog.dismiss();
                }
                w.destroy();
                view = null;
                message("{\"t\":\"state\",\"ready\":false}");
                return true;
            }
        });
        v.setWebChromeClient(new WebChromeClient() {
            // «Покинуть сайт?» спрашивать некого.
            public boolean onJsBeforeUnload(WebView w, String url, String text, JsResult result) {
                result.confirm();
                return true;
            }
        });
        view = v;
        detach();
        return v;
    }

    /** Без окна размер не назначит никто, а плееру на странице он нужен. */
    private static void detach() {
        if (view.getParent() != null) {
            ((ViewGroup) view.getParent()).removeView(view);
        }
        int w = 1080, h = 1920;
        view.measure(View.MeasureSpec.makeMeasureSpec(w, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(h, View.MeasureSpec.EXACTLY));
        view.layout(0, 0, w, h);
    }

    /** Показать страницу окном на весь экран; пустой адрес — то, что в ней сейчас. */
    private static void show(Activity activity, String url) {
        WebView v = page(activity);
        if (!url.isEmpty()) {
            v.loadUrl(url);
        }
        if (dialog != null) {
            return;
        }
        float dp = activity.getResources().getDisplayMetrics().density;
        final Dialog d = new Dialog(activity, android.R.style.Theme_DeviceDefault_NoActionBar);
        LinearLayout box = new LinearLayout(activity);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setBackgroundColor(Color.BLACK);
        box.setFitsSystemWindows(true);
        // На магнитоле жеста «Назад» может не быть.
        TextView close = new TextView(activity);
        close.setText("✕  Закрыть");
        close.setTextColor(Color.WHITE);
        close.setTextSize(18);
        close.setPadding((int) (20 * dp), (int) (14 * dp), (int) (20 * dp), (int) (14 * dp));
        close.setOnClickListener(new View.OnClickListener() {
            public void onClick(View b) {
                d.dismiss();
            }
        });
        box.addView(close);
        box.addView(v, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1));
        d.setContentView(box);
        d.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        d.setOnDismissListener(new android.content.DialogInterface.OnDismissListener() {
            public void onDismiss(android.content.DialogInterface x) {
                dialog = null;
                if (view != null) {
                    detach();
                }
                // Смахнутое приложение закрывается сразу, и вход не успел бы сохраниться.
                CookieManager.getInstance().flush();
                closed();
            }
        });
        dialog = d;
        d.show();
        v.requestFocus();
    }
}
