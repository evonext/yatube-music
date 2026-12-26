// Встроенная страница YouTube Music: команды от плеера и состояние обратно.
// Страница играет сама, своим плеером и под своим входом; звук отсюда не берётся: эффекты идут
// внутри страницы, наружу уходит только число — уровень баса.
(() => {
  if (window.top !== window || location.hostname !== "music.youtube.com" || window.__ya) return;
  const post = (m) => window.ipc.postMessage(JSON.stringify(m));
  // Страница новая и ничего не помнит: по этому сообщению программа повторит ей настройки.
  post({ t: "state", ready: false });
  const player = () => {
    const p = document.querySelector("#movie_player");
    return p && typeof p.getPlayerState === "function" ? p : null;
  };
  const cfg = (k) => (window.ytcfg && window.ytcfg.get ? window.ytcfg.get(k) : undefined);
  let video = null;
  let last = "";
  let same = 0;
  // В маленьком или скрытом окне плеер сам берёт мелкую картинку, а с картинкой ниже 240p и
  // самый слабый звук. Закрепляем хорошее качество: с ним звук идёт лучший из доступных. На
  // телефоне картинки не видно, а трафик мобильный, поэтому там хватает 480p.
  const best = (p) => {
    const levels = (p.getAvailableQualityLevels && p.getAvailableQualityLevels()) || [];
    const order = ["hd1080", "hd720", "large", "medium"].slice(/Android/.test(navigator.userAgent) ? 2 : 0);
    const q = order.find((x) => levels.includes(x));
    if (q && p.setPlaybackQualityRange) p.setPlaybackQualityRange(q, q);
    return levels.length > 0;
  };
  let pinned = "";
  let rated = { id: "", text: "", left: 0 };
  // Что играет на самом деле: «Opus 146 кбит/с, 1080p».
  const quality = (p) => {
    const st = (p.getVideoStats && p.getVideoStats()) || {};
    const itag = Number(st.afmt);
    if (!itag) return "";
    const r = (p.getPlayerResponse && p.getPlayerResponse()) || {};
    const f = ((r.streamingData && r.streamingData.adaptiveFormats) || []).find((x) => x.itag === itag) || {};
    const kbps = Math.round((f.averageBitrate || 0) / 1000) || { 139: 48, 140: 128, 141: 256, 249: 50, 250: 70, 251: 140, 774: 256 }[itag];
    if (!kbps) return "";
    const v = p.querySelector("video");
    const label = v && v.videoHeight && p.getPlaybackQualityLabel ? p.getPlaybackQualityLabel() : "";
    const size = label ? ", " + label : "";
    return ([139, 140, 141].includes(itag) ? "AAC " : "Opus ") + kbps + " кбит/с" + size;
  };

  // Стык треков. Плеер один, наложить два трека нельзя, поэтому старый уходит вверх под фильтр,
  // паузу на загрузку закрывает его эхо, а новый выходит из-под фильтра, и бас бьёт в долю.
  let mix = false;
  let listen = false;
  let react = "bass"; // на что откликается дым
  let ctx = null;
  let fx = null;
  let tapped = null;
  let stuck = 0;
  let phase = ""; // "out" — трек уходит, "gap" — ждём следующий, "in" — он входит
  let end = 0;
  let next = "";
  let began = 0;
  let env = [];
  let heard = 0;
  let beat = 0;
  let peak = 0;
  let level = 0;
  const pcm = new Float32Array(16384);
  const some = new Float32Array(2048);

  const build = () => {
    const filter = (type, hz) => {
      const f = ctx.createBiquadFilter();
      f.type = type;
      f.frequency.value = hz;
      f.Q.value = -3; // без горба на частоте среза
      return f;
    };
    const gain = (v) => {
      const g = ctx.createGain();
      g.gain.value = v;
      return g;
    };
    // В покое срез 0 Гц, полка 0 дБ и громкость 1: звук выходит таким же, каким вошёл.
    const [hp, shelf, dry] = [filter("highpass", 0), filter("lowshelf", 150), gain(1)];
    hp.connect(shelf).connect(dry).connect(ctx.destination);
    const [send, thin, soft, delay, back, wet] = [gain(0), filter("highpass", 350), filter("lowpass", 4500), ctx.createDelay(1), gain(0), gain(0)];
    send.connect(thin).connect(soft).connect(delay).connect(wet).connect(ctx.destination);
    delay.connect(back).connect(thin);
    const [low, ear] = [filter("lowpass", 130), ctx.createAnalyser()];
    ear.fftSize = pcm.length;
    low.connect(ear);
    // Для дыма, когда ему нужен не бас, а другая полоса.
    const [from, to, tone] = [filter("highpass", 0), filter("lowpass", 24000), ctx.createAnalyser()];
    tone.fftSize = 2048;
    from.connect(to).connect(tone);
    setInterval(hear, 40);
    return { hp, shelf, dry, send, delay, back, wet, low, ear, from, to, tone };
  };

  const wire = () => {
    if (!ctx) ctx = new AudioContext({ latencyHint: "playback" });
    if (ctx.state !== "running") {
      ctx.resume();
      // Подключённый звук идёт только через контекст: если тот не ожил, вернёт его лишь перезагрузка.
      if (tapped && !tapped.paused && ++stuck > 12) location.reload();
      return;
    }
    stuck = 0;
    if (tapped === video || !video || /^http/.test(video.currentSrc)) return; // чужой адрес Web Audio заглушил бы
    tapped = video;
    fx = fx || build();
    const src = ctx.createMediaElementSource(video);
    for (const n of [fx.hp, fx.send, fx.low, fx.from]) src.connect(n);
    tune();
  };

  const tune = () => {
    if (!fx) return;
    [fx.from.frequency.value, fx.to.frequency.value] = { voice: [300, 3000], high: [6000, 24000] }[react] || [0, 24000];
    peak = level = 0;
  };

  // Плавно: скачок щёлкнул бы.
  const turn = (param, v, sec) => {
    const from = param.value;
    param.cancelScheduledValues(0);
    param.setValueAtTime(from, ctx.currentTime);
    param.linearRampToValueAtTime(v, ctx.currentTime + sec);
  };
  const clean = () => {
    phase = "";
    if (!fx) return;
    for (const [param, v] of [[fx.hp.frequency, 0], [fx.shelf.gain, 0], [fx.dry.gain, 1], [fx.send.gain, 0], [fx.wet.gain, 0]]) turn(param, v, 0.03);
  };
  const leave = (left) => {
    phase = "out";
    const t = ctx.currentTime;
    end = t + left;
    const { hp, shelf, dry, send, delay, back, wet } = fx;
    for (const x of [hp.frequency, shelf.gain, dry.gain, send.gain]) x.cancelScheduledValues(0);
    hp.frequency.setValueCurveAtTime(Float32Array.from({ length: 65 }, (_, i) => 20 * Math.pow(45, Math.pow(i / 64, 2))), t, left);
    shelf.gain.setValueAtTime(0, end - Math.min(3, left));
    shelf.gain.linearRampToValueAtTime(-26, end - 1.8);
    send.gain.setValueAtTime(0, end - 1.5);
    send.gain.linearRampToValueAtTime(1, end - 0.9);
    for (const x of [dry.gain, send.gain]) {
      x.setValueAtTime(1, end - 0.05);
      x.linearRampToValueAtTime(0, end);
    }
    // Эхо через ¾ доли; в любом темпе гаснет на 12 дБ в секунду.
    delay.delayTime.value = beat ? beat * 0.75 : 0.375;
    back.gain.value = Math.pow(0.25, delay.delayTime.value);
    turn(wet.gain, 1, 0.03);
  };
  const enter = () => {
    phase = "in";
    const t = (began = ctx.currentTime);
    const { hp, shelf, dry } = fx;
    for (const x of [hp.frequency, shelf.gain, dry.gain]) x.cancelScheduledValues(0);
    hp.frequency.setValueAtTime(500, t);
    hp.frequency.exponentialRampToValueAtTime(20, t + 1.5);
    hp.frequency.linearRampToValueAtTime(0, t + 1.8);
    dry.gain.setValueAtTime(0.5, t);
    dry.gain.linearRampToValueAtTime(1, t + 1);
    // Бас вернёт первая сильная доля (см. hear), а не найдётся она — вернётся сам.
    shelf.gain.setValueAtTime(-26, t);
    shelf.gain.setValueAtTime(-26, t + 3);
    shelf.gain.linearRampToValueAtTime(0, t + 3.02);
  };
  const follow = (s) => {
    if (mix || listen || tapped) wire();
    if (!fx) return;
    const now = ctx.currentTime;
    const left = s.duration - s.pos;
    // Реклама, перемотка, пауза или затор посреди ухода; следующий трек так и не пришёл.
    const off = phase === "out" && now < end - 0.5 && Math.abs(end - now - left) > 0.7;
    if (phase && (s.ad || off || (phase !== "in" && now > end + 5))) clean();
    if (phase === "gap" && s.id === next && !video.paused && video.readyState > 2) enter();
    if (phase === "in" && now > began + 3) phase = "";
    if (mix && !phase && !s.ad && s.kind === 1 && left > 2 && left < 8) leave(left);
  };

  // Длина доли в секундах по энергии баса за каждые 10 мс; 0 — ритма не слышно.
  const tempo = () => {
    const mean = (a) => a.reduce((x, y) => x + y, 0) / a.length;
    const loud = mean(env) + 1e-12;
    const log = env.map((e) => Math.log(1 + (10 * e) / loud));
    const rise = log.map((x, i) => (i < 2 ? 0 : Math.max(0, x - log[i - 2])));
    const usual = mean(rise);
    const own = [];
    for (let lag = 0; lag < 350; lag++) {
      let sum = 0;
      for (let i = lag; i < rise.length; i++) sum += (rise[i] - usual) * (rise[i - lag] - usual);
      own.push(sum / (rise.length - lag));
    }
    const near = (lag) => Math.max(own[lag - 1], own[lag], own[lag + 1]);
    let [best, top] = [0, 0];
    // 180–70 ударов в минуту. Повторы через 2, 3, 4 доли отличают долю от синкопы, а из кратных
    // темпов берётся тот, что ближе к обычному.
    for (let lag = 33; lag <= 86; lag++) {
      const fit = near(lag) + 0.7 * near(lag * 2) + 0.7 * near(lag * 3) + 0.5 * near(lag * 4) + 0.5 * near(lag >> 1);
      const score = fit * Math.exp(-0.5 * Math.pow(Math.log2(6000 / lag / 122) / 0.6, 2));
      if (score > top) [best, top] = [lag, score];
    }
    if (!best || near(best) + near(best * 2) + near(best * 4) < 0.75 * own[0]) return 0;
    let four = best * 4;
    for (let lag = best * 4 - 2; lag <= best * 4 + 2; lag++) if (own[lag] > own[four]) four = lag;
    return four / 400;
  };
  const hear = () => {
    const now = ctx.currentTime;
    if (!(mix || listen) || tapped.paused) {
      heard = now;
      if (level) post({ t: "level", v: (level = 0) });
      return;
    }
    const [rate, hop] = [ctx.sampleRate, Math.floor(ctx.sampleRate / 100)];
    fx.ear.getFloatTimeDomainData(pcm);
    heard = Math.max(heard, now - pcm.length / rate + 0.001);
    for (; heard + 0.01 <= now; heard += 0.01) {
      const from = Math.floor(pcm.length - (now - heard) * rate);
      let sum = 0;
      for (let i = from; i < from + hop; i++) sum += pcm[i] * pcm[i];
      env.push(sum / hop);
    }
    const mean = (n) => env.slice(-n).reduce((x, y) => x + y, 0) / n;
    if (phase === "in" && now > began + 1.5 && mean(3) > 2 * mean(100)) {
      phase = "";
      turn(fx.shelf.gain, 0, 0.02);
    }
    if (listen) {
      // Громкость плеера не в счёт, а бас, убранный на стыке, — в счёт.
      let now = 0;
      let cut = fx.dry.gain.value;
      if (react === "bass") {
        now = Math.sqrt(mean(4));
        cut *= Math.pow(10, fx.shelf.gain.value / 20);
      } else if (react !== "none") {
        fx.tone.getFloatTimeDomainData(some);
        now = Math.sqrt(some.reduce((s, x) => s + x * x, 0) / some.length);
      }
      now /= tapped.volume || 1;
      peak = Math.max(now, peak * 0.9995, react === "bass" ? 0.1 : 0.01);
      level = Math.max((now / peak) * cut, level * 0.85);
      post({ t: "level", v: Math.round(level * 100) / 100 });
    }
    if (env.length >= 1600) {
      beat = tempo() || beat;
      env = [];
    }
  };

  const state = () => {
    const p = player();
    const el = document.querySelector("#movie_player video") || document.querySelector("video");
    if (el && el !== video) {
      video = el;
      for (const e of ["play", "playing", "pause", "seeked", "waiting", "ended", "durationchange", "loadeddata"]) el.addEventListener(e, state);
    }
    const s = { t: "state", ready: !!(cfg("INNERTUBE_CONTEXT") && document.querySelector("ytmusic-app")), login: !!cfg("LOGGED_IN"), id: "", kind: -1, pos: 0, duration: 0, ad: false };
    if (p) {
      const st = p.getPlayerState();
      s.id = (p.getVideoData && p.getVideoData().video_id) || "";
      s.kind = st === 1 ? 1 : st === 2 ? 0 : st === 0 ? 3 : 2;
      s.pos = p.getCurrentTime() || 0;
      s.duration = p.getDuration() || 0;
      // getDuration() округляет вниз до секунды, у самого видео длина точная.
      if (el && Math.abs(el.duration - s.duration) < 2) s.duration = el.duration;
      s.ad = p.classList.contains("ad-showing");
      if (!s.ad && s.id && s.id !== pinned && s.kind === 1 && best(p)) pinned = s.id;
      if (!s.ad && s.kind === 1) {
        // Поток меняется редко, а ответ плеера большой: спрашиваем раз в 5 секунд.
        if (s.id !== rated.id || rated.left-- <= 0) rated = { id: s.id, text: quality(p), left: 20 };
        s.quality = rated.text;
      }
    }
    try {
      follow(s);
    } catch (e) {
      // Без эффектов: музыка и команды важнее.
    }
    // Одно и то же повторяем раз в секунду: видно, что страница жива.
    const text = JSON.stringify(s);
    if (text !== last || ++same >= 4) {
      same = 0;
      last = text;
      post(s);
    }
  };

  const text = (c) => ((c && c.musicResponsiveListItemFlexColumnRenderer && c.musicResponsiveListItemFlexColumnRenderer.text.runs) || []).map((r) => r.text).join("");
  const rows = (o, out) => {
    if (!o || typeof o !== "object") return out;
    const r = o.musicResponsiveListItemRenderer;
    if (r) {
      const id = r.playlistItemData && r.playlistItemData.videoId;
      const by = (r.flexColumns || []).slice(1).map(text).join(" • ");
      const time = by.match(/(?:^|[^\d:])((?:\d+:)?\d?\d:\d\d)(?![\d:])/);
      if (id && time) {
        const seconds = time[1].split(":").reduce((a, b) => a * 60 + Number(b), 0);
        out.push({ id, title: text(r.flexColumns[0]), by, seconds, explicit: JSON.stringify(r.badges || []).includes("EXPLICIT") });
      }
      return out;
    }
    for (const k in o) rows(o[k], out);
    return out;
  };
  // Тот же запрос, что делает поиск этой страницы: раздел «Композиции» или «Видео».
  const find = async (q, video) => {
    const r = await fetch("/youtubei/v1/search?prettyPrint=false", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ context: cfg("INNERTUBE_CONTEXT"), query: q, params: video ? "EgWKAQIQAWoKEAkQBRAKEAMQBA==" : "EgWKAQIIAWoKEAkQBRAKEAMQBA==" }),
    });
    if (!r.ok) throw new Error("HTTP " + r.status);
    return rows(await r.json(), []);
  };

  window.__ya = (m) => {
    const p = player();
    if (m.c === "open") {
      // Стык — только если прошлый трек доиграл, а новый идёт с начала.
      if (phase === "out" && ctx.currentTime > end - 1.5 && !(m.at > 1)) {
        [phase, next] = ["gap", m.id];
        turn(fx.dry.gain, 0, 0.03);
        turn(fx.send.gain, 0, 0.03);
      } else clean();
      [env, beat] = [[], 0];
      // С нужной секунды, если трек перешёл сюда из Яндекса: перемотка до начала игры теряется.
      const go = { endpoint: { watchEndpoint: { videoId: m.id, startTimeSeconds: Math.floor(m.at || 0) } } };
      if (document.querySelector("ytmusic-app")) document.dispatchEvent(new CustomEvent("yt-navigate", { detail: go }));
      else location.href = "/watch?v=" + encodeURIComponent(m.id) + "&t=" + Math.floor(m.at || 0);
    } else if (m.c === "find") {
      find(m.q, m.video).then((items) => post({ t: "found", n: m.n, items }), (e) => post({ t: "found", n: m.n, error: String(e.message || e) }));
    } else if (m.c === "mix") {
      if (!(mix = m.v)) clean();
    } else if (m.c === "listen") {
      listen = m.v;
      if (m.to !== react) {
        react = m.to;
        tune();
      }
    } else if (p) {
      if (m.c !== "volume") clean();
      if (m.c === "play") p.playVideo();
      if (m.c === "pause") p.pauseVideo();
      if (m.c === "seek") p.seekTo(m.v, true);
      if (m.c === "volume") {
        p.unMute();
        p.setVolume(m.v);
      }
      if (m.c === "volume" || m.c === "seek") state();
    }
  };
  setInterval(state, 250);
})();
