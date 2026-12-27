'use strict';
// Дым под бас за обложкой: та же симуляция, что в версии для ПК (`src/smoke.rs`). Скорости
// считает процессор на грубой сетке VW×VH, сам дым на частой W×H несёт и освещает видеочип.
const SmokeGrid = { VW: 128, VH: 72, K: 6, M: 8, JETS: 16 };

/** Плавный шум 0…1, одинаковый здесь и в шейдере. */
function smokeNoise(x, y) {
    const hash = (x, y) => {
        let n = Math.imul(x, 374761393) ^ Math.imul(y, 668265263);
        n = Math.imul(n ^ n >>> 13, 1274126177);
        return (n >>> 16) / 65535;
    };
    const ix = Math.floor(x), iy = Math.floor(y), s = t => t * t * (3 - 2 * t), tx = s(x - ix), ty = s(y - iy);
    const a = hash(ix, iy), b = hash(ix + 1, iy), c = hash(ix, iy + 1), d = hash(ix + 1, iy + 1);
    return a + (b - a) * tx + (c + (d - c) * tx - a - (b - a) * tx) * ty;
}

/** Движение: скорости, удары баса, струи и грубая копия дыма, от которой зависит тяга вверх. */
class SmokeFlow {
    constructor() {
        const { VW, VH } = SmokeGrid, n = () => new Float32Array(VW * VH);
        Object.assign(this, { u: n(), v: n(), p: n(), dye: n(), haze: n(), au: n(), av: n(), a: n(), b: n() });
        this.tune = { density: 1, kick: 1, speed: 1 };
        this.jets = [];
        this.sin = new Float32Array(VW); this.cos = new Float32Array(VW);
        /** Клубы, родившиеся за шаг: x, y, размер и сила. Их рисует видеочип. */
        this.puffs = [];
        Object.assign(this, { time: 0, peak: 0, mean: 0, level: 0, since: 1, push: 0, thickest: 0, amount: 0, seed: 0x9E3779B9 | 0 });
    }

    alive() { return this.thickest > 0.02; }

    rand() {
        let s = this.seed;
        s ^= s << 13; s ^= s >>> 17; s ^= s << 5;
        this.seed = s;
        return (s >>> 0) / 4294967295;
    }

    /** Шаг на `dt` секунд. `bass` — уровень баса, null на паузе; `cover` — середина обложки и половина её стороны в клетках скоростей. */
    step(dt, bass, cover) {
        dt = Math.min(Math.max(dt, 0), 0.05);
        this.puffs.length = 0;
        this.listen(dt, bass || 0, cover);
        dt *= this.tune.speed;
        this.time += dt;
        this.emit(dt, bass !== null, cover);
        this.forces(dt);
        this.project();
        this.advect(dt, cover);
        this.blur();
        return dt;
    }

    /** Громкость у треков разная, поэтому бас меряется от своего недавнего максимума, а удар — подъём над недавним средним. */
    listen(dt, bass, cover) {
        this.peak = Math.max(this.peak * Math.exp(-dt / 5), bass, 1e-3);
        this.level = bass / this.peak;
        const rise = this.level - this.mean;
        this.mean += rise * (1 - Math.exp(-dt / 0.3));
        this.since += dt;
        this.push *= Math.exp(-dt / 0.12);
        if (rise < 0.2 || this.since < 0.2) return;
        this.since = 0;
        const power = Math.min(0.4 + rise, 1) * this.tune.kick;
        this.push += power;
        for (let i = 0; i < SmokeGrid.JETS; i++) {
            const j = this.jet(i, power, cover);
            this.puff(j, 1.7);
            this.jets.push(j);
        }
    }

    /** Струя `i` со своего отрезка края обложки. Снизу подпись, туда дыма идёт меньше. */
    jet(i, power, [cx, cy, half]) {
        const way = (i + this.rand()) * 4 / SmokeGrid.JETS, side = Math.floor(way) % 4;
        const along = way % 1 * 2 - 1, tilt = this.rand() * 1.4 - 0.7, size = 2.5 + 4 * this.rand();
        const nx = [0, 1, 0, -1][side], ny = [-1, 0, 1, 0][side], edge = half - 0.6 * size;
        return {
            x: cx + nx * edge + ny * along * half, y: cy + ny * edge + nx * along * half,
            dx: nx - ny * tilt, dy: ny + nx * tilt - 0.1, size,
            power: power * (0.3 + 0.7 * this.rand()) * (ny > 0.7 ? 0.2 : 1),
        };
    }

    emit(dt, playing, cover) {
        for (const j of this.jets) {
            this.blow(j, 1000 * dt);
            j.power *= Math.exp(-dt / 0.1);
        }
        this.jets = this.jets.filter(j => j.power > 0.02);
        if (!playing) return;
        // Между ударами у краёв тлеет: тонкие пряди там, где медленно бродят источники.
        for (let i = 0; i < 6; i++) {
            const a = this.time * (0.21 + 0.05 * i) + i * 1.7, s = Math.sin(a), c = Math.cos(a);
            const m = (cover[2] - 1) / Math.max(Math.abs(s), Math.abs(c));
            const j = { x: cover[0] + c * m, y: cover[1] + s * m, dx: c, dy: s, size: 3, power: (0.2 + 0.8 * this.level) * (1 - 0.7 * Math.max(s, 0)) };
            this.blow(j, 60 * dt);
            this.puff(j, 5 * dt);
        }
    }

    /** Клетки вокруг струи, не заходя на край сетки: колокол по строке и столбцу считается порознь. */
    spot(j, f) {
        const { VW, VH } = SmokeGrid, r = j.size * 2, k = 1 / (j.size * j.size), bell = this.sin;
        const x0 = Math.max(j.x - r, 1) | 0, x1 = Math.min(j.x + r, VW - 1) | 0, y0 = Math.max(j.y - r, 1) | 0, y1 = Math.min(j.y + r, VH - 1) | 0;
        for (let x = x0; x < x1; x++) bell[x] = Math.exp(-(x - j.x) * (x - j.x) * k);
        for (let y = y0; y < y1; y++) f(y * VW, x0, x1, bell, j.power * Math.exp(-(y - j.y) * (y - j.y) * k), y);
    }

    blow(j, speed) {
        const { u, v } = this, dx = j.dx * speed, dy = j.dy * speed;
        this.spot(j, (row, x0, x1, bell, k) => {
            for (let x = x0; x < x1; x++) { const p = bell[x] * k; u[row + x] += dx * p; v[row + x] += dy * p; }
        });
    }

    /** Дым рождается неровным, поэтому сразу тянется прядями. Мелкий узор рисует видеочип, здесь хватает крупного. */
    puff(j, smoke) {
        const density = this.tune.density, t = this.time * 3, dye = this.dye;
        smoke *= density / (1 + (this.amount * 3.2 / Math.max(density, 0.1)) ** 2);
        this.puffs.push(j.x, j.y, j.size, j.power * smoke);
        // Шум плавный: считается в каждой четвёртой клетке, между ними по прямой.
        this.spot(j, (row, x0, x1, bell, k, y) => {
            const at = x => smokeNoise((x * 3 + 1.5) * 0.05 + t, (y * 3 + 1.5) * 0.05);
            k *= smoke * 7 * 0.35;
            for (let x = x0, a = at(x0); x < x1; x += 4) {
                const b = at(x + 4);
                for (let i = 0; i < 4 && x + i < x1; i++) dye[row + x + i] += k * bell[x + i] * (a + (b - a) * i / 4);
                a = b;
            }
        });
    }

    /** Тёплый дым тянет вверх, сквозняк водит его из стороны в сторону, а потерянные на грубой сетке завитки подкручиваются обратно. */
    forces(dt) {
        const { VW, VH } = SmokeGrid, { u, v, dye, a: curl, time: t, sin, cos } = this, drag = Math.exp(-dt * 2);
        for (const [len, amp, sx, sy] of [[58, 34, 0.21, -0.13], [31, 38, -0.33, 0.27], [17, 26, 0.47, 0.39], [9, 16, -0.61, 0.53]]) {
            const k = 2 * Math.PI / len;
            for (let x = 0; x < VW; x++) { sin[x] = amp * dt * Math.sin(x * k + t * sx + len); cos[x] = amp * dt * Math.cos(x * k + t * sx + len); }
            for (let y = 0, i = 0; y < VH; y++) {
                const s = Math.sin(y * k + t * sy + 2 * len), c = Math.cos(y * k + t * sy + 2 * len);
                for (let x = 0; x < VW; x++, i++) { u[i] += sin[x] * c; v[i] -= cos[x] * s; }
            }
        }
        for (let y = 1; y < VH - 1; y++) for (let i = y * VW + 1, e = i + VW - 2; i < e; i++) curl[i] = 0.5 * (v[i + 1] - v[i - 1] - u[i + VW] + u[i - VW]);
        for (let y = 1; y < VH - 1; y++) for (let i = y * VW + 1, e = i + VW - 2; i < e; i++) {
            const gx = Math.abs(curl[i + 1]) - Math.abs(curl[i - 1]), gy = Math.abs(curl[i + VW]) - Math.abs(curl[i - VW]);
            const k = 10 * dt * curl[i] / Math.sqrt(gx * gx + gy * gy + 1e-4);
            u[i] += gy * k;
            v[i] -= gx * k + Math.min(dye[i], 1.5) * 46 * dt;
        }
        // Трение нужно и крайним клеткам, а общий снос не нужен вовсе: иначе сквозняк копится и сдувает дым вбок.
        let mean = 0;
        for (let i = 0; i < u.length; i++) mean += u[i];
        mean /= u.length;
        for (let i = 0; i < u.length; i++) { u[i] = (u[i] - mean) * drag; v[i] *= drag; }
    }

    /** Убрать расхождение скоростей: дым не сжимается, а закручивается. */
    project() {
        const { VW, VH } = SmokeGrid, { u, v, p, a: div } = this;
        for (let y = 1; y < VH - 1; y++) for (let i = y * VW + 1, e = i + VW - 2; i < e; i++) div[i] = 0.5 * (u[i + 1] - u[i - 1] + v[i + VW] - v[i - VW]);
        // Давление остаётся с прошлого кадра, а клетки обходятся в шахматном порядке с перелётом:
        // шести проходов хватает там, где подряд нужно шестнадцать.
        for (let n = 0; n < 12; n++) {
            for (let y = 1; y < VH - 1; y++) for (let i = y * VW + 1 + (y + n & 1), e = y * VW + VW - 1; i < e; i += 2) p[i] += 1.6 * (0.25 * (p[i - 1] + p[i + 1] + p[i - VW] + p[i + VW] - div[i]) - p[i]);
        }
        for (let y = 1; y < VH - 1; y++) for (let i = y * VW + 1, e = i + VW - 2; i < e; i++) { u[i] -= 0.5 * (p[i + 1] - p[i - 1]); v[i] -= 0.5 * (p[i + VW] - p[i - VW]); }
    }

    advect(dt, [cx, cy, half]) {
        const { VW, VH } = SmokeGrid, { u, v, dye, au, av, a, b, haze: d } = this, fade = Math.exp(-dt / 2);
        // Удар ещё и раздвигает весь дым от обложки, как хлопок динамика.
        const push = (this.push * 110 + 11) * half;
        for (let y = 0, i = 0; y < VH; y++) for (let x = 0; x < VW; x++, i++) {
            const dx = x - cx, dy = y - cy, k = push / (dx * dx + dy * dy + half * half);
            au[i] = u[i] + dx * k; av[i] = v[i] + dy * k;
            const sx = Math.min(Math.max(x - au[i] * dt, 0), VW - 1.001), sy = Math.min(Math.max(y - av[i] * dt, 0), VH - 1.001);
            const ix = sx | 0, iy = sy | 0, tx = sx - ix, ty = sy - iy, o = iy * VW + ix;
            const w0 = (1 - tx) * (1 - ty), w1 = tx * (1 - ty), w2 = (1 - tx) * ty, w3 = tx * ty;
            a[i] = u[o] * w0 + u[o + 1] * w1 + u[o + VW] * w2 + u[o + VW + 1] * w3;
            b[i] = v[o] * w0 + v[o + 1] * w1 + v[o + VW] * w2 + v[o + VW + 1] * w3;
            d[i] = x && y && x < VW - 1 && y < VH - 1 ? (dye[o] * w0 + dye[o + 1] * w1 + dye[o + VW] * w2 + dye[o + VW + 1] * w3) * fade : 0;
        }
        Object.assign(this, { u: a, v: b, a: u, b: v, dye: d, haze: dye });
    }

    /** Размытый дым: мягкое тело облака под прядями. */
    blur() {
        const { VW, VH } = SmokeGrid, h = this.haze, S = 0.72;
        h.set(this.dye);
        let top = 0, sum = 0;
        for (let i = 0; i < h.length; i++) if (h[i] > top) top = h[i];
        for (let y = 0; y < VH; y++) {
            const a = y * VW;
            for (let i = a + 1; i < a + VW; i++) h[i] += (h[i - 1] - h[i]) * S;
            for (let i = a + VW - 2; i >= a; i--) h[i] += (h[i + 1] - h[i]) * S;
        }
        for (let i = 0; i < h.length; i++) sum += h[i];
        for (let i = VW; i < h.length; i++) h[i] += (h[i - VW] - h[i]) * S;
        for (let i = h.length - VW - 1; i >= 0; i--) h[i] += (h[i + VW] - h[i]) * S;
        this.thickest = top;
        this.amount = sum / h.length;
    }
}

class Smoke {
    constructor(canvas, slow = 0) {
        this.canvas = canvas;
        this.flow = new SmokeFlow();
        /** Что на экране: середина обложки и половина её стороны в точках окна 1920×1080, цвет обложки (оттенок 0…360, насыщенность 0…1). */
        this.view = { cover: [960, 420, 210], tint: [265, 0.5], kind: 0, playing: false };
        this.off = false;
        this.last = 0;
        /** Ступень качества 0…3 и куда её запомнить: на следующем запуске подбирать заново не надо. */
        this.slow = slow;
        this.settle = () => {};
        this.gaps = [];
        this.shown = '';
        canvas.addEventListener('webglcontextlost', e => { e.preventDefault(); this.gl = null; });
        canvas.addEventListener('webglcontextrestored', () => this.start());
        this.start();
    }

    /** false — видеочип не умеет: останется просто тёмный фон. */
    get works() { return !!this.gl; }

    start() {
        const { VW, VH } = SmokeGrid, gl = this.canvas.getContext('webgl2', { alpha: false, antialias: false, depth: false, powerPreference: 'high-performance' });
        if (!gl || !(gl.getExtension('EXT_color_buffer_float') || gl.getExtension('EXT_color_buffer_half_float'))) return;
        const COMMON = `#version 300 es
            precision highp float; precision highp int; precision highp sampler2D;
            uniform vec2 SIZE; uniform float K, M;`;
        // Кубическая выборка по 16 клеткам девятью билинейными.
        const CUBIC = `vec4 tap(sampler2D t, vec2 s, vec2 w0, vec2 w1, vec2 w2, vec2 w3) {
            vec2 i = floor(s), w12 = w1 + w2;
            vec2 a = (i - .5) / SIZE, b = (i + .5 + w2 / w12) / SIZE, c = (i + 2.5) / SIZE;
            return (texture(t, a) * w0.x + texture(t, vec2(b.x, a.y)) * w12.x + texture(t, vec2(c.x, a.y)) * w3.x) * w0.y
                + (texture(t, vec2(a.x, b.y)) * w0.x + texture(t, b) * w12.x + texture(t, vec2(c.x, b.y)) * w3.x) * w12.y
                + (texture(t, vec2(a.x, c.y)) * w0.x + texture(t, vec2(b.x, c.y)) * w12.x + texture(t, c) * w3.x) * w3.y;
        }`;
        const FULL = '#version 300 es\nvoid main() { gl_Position = vec4(vec2(gl_VertexID & 1, gl_VertexID >> 1) * 4. - 1., 0, 1); }';
        const program = (vs, fs) => {
            const p = gl.createProgram();
            for (const [type, src] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
                const s = gl.createShader(type);
                gl.shaderSource(s, src); gl.compileShader(s);
                if (!gl.getShaderParameter(s, gl.COMPILE_STATUS) && !gl.isContextLost()) throw new Error(gl.getShaderInfoLog(s));
                gl.attachShader(p, s);
            }
            gl.linkProgram(p);
            const at = {};
            return { p, at: name => at[name] || (at[name] = gl.getUniformLocation(p, name)) };
        };
        // Новые клубы: по квадрату на каждый, дым прибавляется к уже летящему.
        this.puffP = program(`${COMMON}
            layout(location = 0) in vec4 puff; flat out vec4 j; out vec2 cell;
            void main() {
                j = puff;
                vec2 q = vec2(gl_VertexID & 1, gl_VertexID >> 1) * 2. - 1.;
                cell = clamp(puff.xy + q * puff.z * 2., vec2(1), SIZE / K - 1.);
                gl_Position = vec4(cell * K / SIZE * 2. - 1., 0, 1);
            }`, `${COMMON}
            uniform float t; uniform sampler2D grain; flat in vec4 j; in vec2 cell; out vec4 o;
            float noise(vec2 p) {
                vec2 i = floor(p), f = p - i;
                return texture(grain, (i + f * f * (3. - 2. * f) + .5) / 256.).r;
            }
            void main() {
                vec2 d = cell - j.xy, p = cell * 3.;
                float n = noise(p * .05 + vec2(t, 0)) * noise(p * .13 - vec2(0, t)) * (.4 + .6 * noise(p * .31 + vec2(0, t)));
                o = vec4(j.w * exp(-dot(d, d) / (j.z * j.z)) * n * 7.);
            }`);
        // Перенос: Катмулл — Ром с каплей B-сплайна, линейная выборка за секунду размывает дым в туман.
        this.moveP = program(FULL, `${COMMON} ${CUBIC}
            uniform sampler2D dye, vel; uniform float dt, fade; out vec4 o;
            void main() {
                vec2 c = gl_FragCoord.xy - .5;
                if (any(lessThan(c, vec2(M * .5))) || any(greaterThanEqual(c, SIZE - M * .5))) { o = vec4(0); return; }
                vec2 s = clamp(c - texture(vel, gl_FragCoord.xy / SIZE).xy * dt * K, vec2(1), SIZE - 2.5), f = fract(s);
                const float B = .1, C = .9;
                vec2 w0 = B / 6. + f * (-.5 * C - .5 * B + f * (C + .5 * B + f * (-.5 * C - B / 6.)));
                vec2 w1 = C + B * 4. / 6. + f * f * (-2.5 * C - B + f * (1.5 * C + .5 * B));
                vec2 w3 = f * f * (-.5 * C + f * (.5 * C + B / 6.));
                o = vec4(max(tap(dye, s, w0, w1, 1. - w0 - w1 - w3, w3).r, 0.) * fade);
            }`);
        // Свет идёт из-за обложки: склоны клубов, обращённые к ней, светлее. Выход: свет и плотность.
        this.lightP = program(FULL, `${COMMON}
            uniform sampler2D dye, haze; uniform vec3 cover; uniform float glow; out vec4 o;
            void main() {
                ivec2 p = ivec2(gl_FragCoord.xy); int D = int(K) / 3 * 2;
                vec2 d = cover.xy - gl_FragCoord.xy + .5;
                float mid = texelFetch(dye, p, 0).r, soft = texture(haze, gl_FragCoord.xy / SIZE).r, r2 = dot(d, d) + 1.;
                float sx = texelFetch(dye, max(p - ivec2(D, 0), 0), 0).r - texelFetch(dye, min(p + ivec2(D, 0), ivec2(SIZE) - 1), 0).r;
                float sy = texelFetch(dye, max(p - ivec2(0, D), 0), 0).r - texelFetch(dye, min(p + ivec2(0, D), ivec2(SIZE) - 1), 0).r;
                float slope = (sx * d.x + sy * d.y) / sqrt(r2);
                float body = (mid * .9 + soft * .5) / (1. + soft * .6);
                float near = .55 + glow / (.6 + r2 * .4 / (cover.z * cover.z));
                float l = clamp((.5 - .14 * slope / (.3 + body)) * near, 0., 1.);
                float thick = body + .6 * body * body, a = .8 * thick / (1. + thick);
                o = vec4(l * a, a, 0, 1);
            }`);
        // В точки экрана: кубически, поверх фона и с дрожанием последнего бита, чтобы не было полос.
        this.showP = program(FULL, `${COMMON} ${CUBIC}
            uniform sampler2D light; uniform vec2 px; uniform vec3 deep, lit, back; uniform vec2 at; out vec4 o;
            void main() {
                vec2 q = vec2(gl_FragCoord.x, px.y - gl_FragCoord.y) / px;
                vec2 s = M + q * (SIZE - 2. * M) - .5, f = fract(s);
                vec2 w0 = (((-7. * f + 21.) * f - 21.) * f + 7.) / 18. - f * f * 0., w1, w3;
                w0 = (1. + f * (-9. + f * (15. - 7. * f))) / 18.;
                w1 = (16. + f * f * (-36. + 21. * f)) / 18.;
                w3 = f * f * (-6. + 7. * f) / 18.;
                vec2 la = clamp(tap(light, s, w0, w1, 1. - w0 - w1 - w3, w3).xy, 0., 1.);
                vec2 r = (q - at) * vec2(1.2, 1);
                vec3 c = back * mix(1., .35, smoothstep(.1, .95, length(r)));
                c = c * (1. - la.y) + deep * la.y + (lit - deep) * min(la.x, la.y);
                o = vec4(c + (fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(.06711056, .00583715)))) - .5) / 255., 1);
            }`);

        const tex = (w, h, inner, format, wrap = gl.CLAMP_TO_EDGE) => {
            const t = gl.createTexture();
            gl.bindTexture(gl.TEXTURE_2D, t);
            gl.texStorage2D(gl.TEXTURE_2D, 1, inner, w, h);
            for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, wrap], [gl.TEXTURE_WRAP_T, wrap]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
            return { t, w, h, format };
        };
        this.target = (inner, format) => {
            const x = tex(this.W, this.H, inner, format);
            x.f = gl.createFramebuffer();
            gl.bindFramebuffer(gl.FRAMEBUFFER, x.f);
            gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, x.t, 0);
            this.ok = this.ok && gl.checkFramebufferStatus(gl.FRAMEBUFFER) === gl.FRAMEBUFFER_COMPLETE;
            gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT);
            return x;
        };
        this.ok = true;
        this.dye = null;
        // Зерно для шума клубов: картинкой видеочип достаёт его в разы быстрее, чем считает.
        this.grain = tex(256, 256, gl.R8, gl.RED, gl.REPEAT);
        gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 256, 256, gl.RED, gl.UNSIGNED_BYTE, Uint8Array.from({ length: 65536 }, () => Math.random() * 256));
        this.vel = tex(VW, VH, gl.RG16F, gl.RG); this.haze = tex(VW, VH, gl.R16F, gl.RED);
        this.fit(gl);
        this.both = new Float32Array(VW * VH * 2);
        this.puffs = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, this.puffs);
        gl.vertexAttribPointer(0, 4, gl.FLOAT, false, 0, 0);
        gl.vertexAttribDivisor(0, 1);
        gl.blendFunc(gl.ONE, gl.ONE);
        gl.disable(gl.DITHER);
        this.shown = '';
        this.gl = this.ok ? gl : null;
    }

    /** Холсты под ступень качества: сторона клетки дыма и размер картинки. Дым, что уже на экране, переезжает на новый холст. */
    fit(gl) {
        const { VW, VH } = SmokeGrid, [k, w, h] = [[6, 1280, 720], [6, 960, 540], [4, 960, 540], [3, 640, 360]][this.slow];
        [this.canvas.width, this.canvas.height] = [w, h];
        const old = this.dye && [this.dye, this.next, this.light], from = [this.W, this.H];
        this.K = k; this.W = VW * k; this.H = VH * k; this.M = SmokeGrid.M * k / SmokeGrid.K;
        this.dye = this.target(gl.R16F, gl.RED); this.next = this.target(gl.R16F, gl.RED); this.light = this.target(gl.RG16F, gl.RG);
        if (!old) return;
        gl.bindFramebuffer(gl.READ_FRAMEBUFFER, old[0].f);
        gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, this.dye.f);
        gl.blitFramebuffer(0, 0, ...from, 0, 0, this.W, this.H, gl.COLOR_BUFFER_BIT, gl.LINEAR);
        old.forEach(x => { gl.deleteFramebuffer(x.f); gl.deleteTexture(x.t); });
    }

    /** Обложка из точек окна в клетки: дым растянут на весь экран. */
    cover(k) {
        const { M } = SmokeGrid, { VW, VH, K } = SmokeGrid, [x, y, half] = this.view.cover, s = (VW * K - 2 * M) / 1920;
        return [(x * s + M) / K, (y * ((VH * K - 2 * M) / 1080) + M) / K, half * s / K].map(v => v * k);
    }

    /** Тёмный и освещённый дым и фон, 0…1. */
    colors() {
        const { tint: [h, s], kind } = this.view;
        const hsl = (h, s, l) => [0, 8, 4].map(n => { const k = (n + h / 30) % 12; return l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1)); });
        const [dh, ds] = kind === 1 ? [0, 0] : kind === 2 ? [performance.now() / 50 % 360, 1] : [h, s];
        return { deep: hsl(dh, ds * 0.7, 0.4), lit: hsl(dh, ds * 0.6, 0.84), back: hsl(h, s * 0.55, 0.17) };
    }

    /** Кадр. `bass` — уровень баса сейчас. */
    frame(now, bass) {
        if (this.off !== this.canvas.hidden) this.canvas.hidden = this.off;
        if (this.off || !this.gl || now - this.last < 30) return;
        const dt = (now - this.last) / 1000, { gl, flow, view } = this;
        this.last = now;
        this.pace(dt);
        if (!this.gl) return;
        // Без дыма кадр нужен, только если поменялся сам фон.
        const key = view.tint.join() + view.cover.join();
        if (!view.playing && !flow.alive() && this.shown === key) return;
        this.shown = key;

        const real = flow.step(dt, view.playing ? bass : null, this.cover(1)), { VW, VH } = SmokeGrid;
        for (let i = 0; i < VW * VH; i++) { this.both[2 * i] = flow.au[i]; this.both[2 * i + 1] = flow.av[i]; }
        for (const [t, data] of [[this.vel, this.both], [this.haze, flow.haze]]) {
            gl.bindTexture(gl.TEXTURE_2D, t.t);
            gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, t.w, t.h, t.format, gl.FLOAT, data);
        }
        const into = (target, w, h, prog, textures) => {
            gl.bindFramebuffer(gl.FRAMEBUFFER, target);
            gl.viewport(0, 0, w, h);
            gl.useProgram(prog.p);
            gl.uniform2f(prog.at('SIZE'), this.W, this.H); gl.uniform1f(prog.at('K'), this.K); gl.uniform1f(prog.at('M'), this.M);
            textures.forEach(([name, t], i) => { gl.activeTexture(gl.TEXTURE0 + i); gl.bindTexture(gl.TEXTURE_2D, t.t); gl.uniform1i(prog.at(name), i); });
        };
        const { W, H } = this;
        if (flow.puffs.length) {
            into(this.dye.f, W, H, this.puffP, [['grain', this.grain]]);
            gl.uniform1f(this.puffP.at('t'), flow.time * 3 % 256);
            gl.enable(gl.BLEND);
            gl.enableVertexAttribArray(0);
            gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(flow.puffs), gl.DYNAMIC_DRAW);
            gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, flow.puffs.length / 4);
            gl.disableVertexAttribArray(0);
            gl.disable(gl.BLEND);
        }
        into(this.next.f, W, H, this.moveP, [['dye', this.dye], ['vel', this.vel]]);
        gl.uniform1f(this.moveP.at('dt'), real);
        gl.uniform1f(this.moveP.at('fade'), Math.exp(-real / 2));
        gl.drawArrays(gl.TRIANGLES, 0, 3);
        [this.dye, this.next] = [this.next, this.dye];

        into(this.light.f, W, H, this.lightP, [['dye', this.dye], ['haze', this.haze]]);
        gl.uniform3fv(this.lightP.at('cover'), this.cover(this.K));
        gl.uniform1f(this.lightP.at('glow'), 0.4 + 1.2 * Math.min(flow.push, 1));
        gl.drawArrays(gl.TRIANGLES, 0, 3);

        const { deep, lit, back } = this.colors(), p = this.showP;
        into(null, this.canvas.width, this.canvas.height, p, [['light', this.light]]);
        gl.uniform2f(p.at('px'), this.canvas.width, this.canvas.height);
        gl.uniform2f(p.at('at'), view.cover[0] / 1920, view.cover[1] / 1080);
        gl.uniform3fv(p.at('deep'), deep); gl.uniform3fv(p.at('lit'), lit); gl.uniform3fv(p.at('back'), back);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
    }

    /** Дым рисуется через кадр экрана. Опаздывает чаще, чем раз в десять кадров, — рисовать проще: среднее тут обманчиво, глаз видит рывки. */
    pace(dt) {
        if (dt > 0.5) { this.gaps = []; return; }
        this.gaps.push(dt);
        if (this.gaps.length < 90) return;
        const usual = this.gaps.slice().sort((a, b) => a - b)[30], late = this.gaps.filter(x => x > Math.max(usual, 0.03) * 1.3).length / 90;
        /** Для строки в настройках: кадров в секунду, доля опоздавших и самая долгая пауза, мс. */
        this.stats = { fps: Math.round(1 / usual), late: Math.round(late * 100), worst: Math.round(Math.max(...this.gaps) * 1000) };
        this.gaps = [];
        // Один плохой отрезок — смена трека или запуск, два подряд — видеочип не успевает.
        this.bad = late < 0.1 && usual < 0.045 ? 0 : (this.bad || 0) + 1;
        if (this.bad < 2 || this.slow === 3) return;
        this.bad = 0;
        this.slow++;
        this.fit(this.gl);
        this.settle(this.slow);
    }
}
