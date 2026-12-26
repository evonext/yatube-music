'use strict';
// MD5 и HMAC-SHA256 для подписей Яндекса: crypto.subtle в приложении телевизора может не быть.
const Hash = (() => {
    const utf8 = s => Uint8Array.from(unescape(encodeURIComponent(s)), c => c.charCodeAt(0));
    const K = Array.from({ length: 64 }, (_, i) => Math.floor(Math.abs(Math.sin(i + 1)) * 4294967296) | 0);
    const R = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];

    /** Дополнить сообщение до целых блоков по 64 байта; `little` — порядок байт у MD5. */
    function pad(m, little) {
        const out = new Uint8Array((m.length + 72) >> 6 << 6);
        out.set(m);
        out[m.length] = 128;
        const v = new DataView(out.buffer);
        v.setUint32(out.length - (little ? 8 : 4), m.length * 8, little);
        return v;
    }

    function md5(s) {
        const v = pad(utf8(s), true);
        let [a0, b0, c0, d0] = [0x67452301, 0xefcdab89 | 0, 0x98badcfe | 0, 0x10325476];
        for (let at = 0; at < v.byteLength; at += 64) {
            let [a, b, c, d] = [a0, b0, c0, d0];
            for (let i = 0; i < 64; i++) {
                const n = i >> 4;
                const f = n === 0 ? (b & c) | (~b & d) : n === 1 ? (d & b) | (~d & c) : n === 2 ? b ^ c ^ d : c ^ (b | ~d);
                const g = n === 0 ? i : n === 1 ? (5 * i + 1) % 16 : n === 2 ? (3 * i + 5) % 16 : (7 * i) % 16;
                const x = (a + f + K[i] + v.getInt32(at + g * 4, true)) | 0, r = R[n * 4 + i % 4];
                [a, d, c, b] = [d, c, b, (b + (x << r | x >>> (32 - r))) | 0];
            }
            a0 = (a0 + a) | 0; b0 = (b0 + b) | 0; c0 = (c0 + c) | 0; d0 = (d0 + d) | 0;
        }
        const out = new DataView(new ArrayBuffer(16));
        [a0, b0, c0, d0].forEach((x, i) => out.setInt32(i * 4, x, true));
        return hex(new Uint8Array(out.buffer));
    }

    const hex = b => Array.from(b, x => x.toString(16).padStart(2, '0')).join('');

    // Постоянные SHA-256: дробные части корней из простых чисел.
    const primes = [];
    for (let n = 2; primes.length < 64; n++) if (primes.every(p => n % p)) primes.push(n);
    const frac = x => ((x - Math.floor(x)) * 4294967296) | 0;
    const S = primes.map(p => frac(Math.cbrt(p))), H = primes.slice(0, 8).map(p => frac(Math.sqrt(p)));

    function sha256(m) {
        const v = pad(m, false), h = H.slice(), w = new Int32Array(64);
        const rot = (x, n) => x >>> n | x << (32 - n);
        for (let at = 0; at < v.byteLength; at += 64) {
            for (let i = 0; i < 64; i++) {
                if (i < 16) { w[i] = v.getInt32(at + i * 4); continue; }
                const a = w[i - 15], b = w[i - 2];
                w[i] = w[i - 16] + (rot(a, 7) ^ rot(a, 18) ^ a >>> 3) + w[i - 7] + (rot(b, 17) ^ rot(b, 19) ^ b >>> 10);
            }
            let [a, b, c, d, e, f, g, k] = h;
            for (let i = 0; i < 64; i++) {
                const x = (k + (rot(e, 6) ^ rot(e, 11) ^ rot(e, 25)) + (e & f ^ ~e & g) + S[i] + w[i]) | 0;
                const y = ((rot(a, 2) ^ rot(a, 13) ^ rot(a, 22)) + (a & b ^ a & c ^ b & c)) | 0;
                [k, g, f, e, d, c, b, a] = [g, f, e, (d + x) | 0, c, b, a, (x + y) | 0];
            }
            [a, b, c, d, e, f, g, k].forEach((x, i) => { h[i] = (h[i] + x) | 0; });
        }
        const out = new DataView(new ArrayBuffer(32));
        h.forEach((x, i) => out.setInt32(i * 4, x));
        return new Uint8Array(out.buffer);
    }

    function hmac(key, s) {
        const k = new Uint8Array(64);
        k.set(utf8(key));
        const join = (x, m) => { const b = new Uint8Array(64 + m.length); b.set(k.map(v => v ^ x)); b.set(m, 64); return b; };
        return btoa(String.fromCharCode(...sha256(join(0x5c, sha256(join(0x36, utf8(s)))))));
    }

    return { md5, hmac, sha256: s => hex(sha256(utf8(s))) };
})();
