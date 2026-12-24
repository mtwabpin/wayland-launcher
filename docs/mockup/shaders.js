/* GLSL ES 3.00 shaders for the mockup, converted by script from Kolahal's shared shaders.

MIT License

Copyright (c) 2026 the authors of the scripts in this repository

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
*/
window.SHADERS = {

"mountains": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Mountains
// @description Mountain ridges in mist, after woodblock prints, that breathe slowly and follow the hour. The sun or the moon is over them
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.16.0
// @tags scene, nature, sky
// @suits dark good, light good, wallpaper poor
// @param birds 0..7 = 5 Birds
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
// @animated
// @fps 20
//
// Flat shapes with one soft gradient each, far ones pale and near ones deep. Over the log they give
// way to the page lower down, where the newest lines are, as much as 'fade' says.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform float time;
uniform vec4 date;
uniform vec2 tilt;
uniform float dark;
uniform float wallpaper;
uniform float birds;
uniform float fade;
uniform vec4 bg;
uniform vec4 fg;
uniform vec4 dim;

// A number from 0 to 1 that looks random for each n or p (Dave Hoskins' hashes without sine).
float hash(float n) {
    float p = fract(n * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

float hash2(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// One octave of value noise, 0 to 1. Five of them make a ridge's outline, broad shapes with fine edges: each
// is float the size of the one before, from 0.516, and taken at x * 2 + 7.3 of the one before.
float octave(float x, float seed) {
    float at = floor(x);
    float f = fract(x);
    f = f * f * (3.0 - 2.0 * f);
    return mix(hash(at + seed), hash(at + 1.0 + seed), f);
}

// A slow breath: four seconds in, six out.
float breath(float t) {
    float p = mod(t, 10.0);
    return p < 4.0 ? 0.5 - 0.5 * cos(p * 0.7854) : 0.5 + 0.5 * cos((p - 4.0) * 0.5236);
}

// How much of morning, day, evening and night there is at hour h.
vec4 hours(float h) {
    float morning = smoothstep(5.0, 6.3, h) * (1.0 - smoothstep(9.3, 10.7, h));
    float day = smoothstep(9.3, 10.7, h) * (1.0 - smoothstep(16.2, 17.3, h));
    float evening = smoothstep(16.2, 17.3, h) * (1.0 - smoothstep(18.9, 20.0, h));
    vec4 w = vec4(morning, day, evening, 0.0);
    w.w = 1.0 - w.x - w.y - w.z;
    return w;
}

// The hour's colors for the theme. A dark one keeps its light text readable: each hour is a night with
// that hour's color, darkened, in it. A light one has no dark sky: its night is a pale, moonlit one.
vec4 themed(vec4 w) {
    vec4 deep = vec4(w.xyz * 0.19, 1.0 - 0.60 * (w.x + w.y + w.z));
    vec4 pale = vec4(w.x + 0.50 * w.w, w.y + 0.10 * w.w, w.z + 0.32 * w.w, 0.08 * w.w);
    return dark > 0.5 ? deep : pale;
}

// A color of the scene at this hour: its morning, day, evening and night colors, weighed by w.
vec3 tint(vec4 w, vec3 morning, vec3 day, vec3 evening, vec3 night) {
    return morning * w.x + day * w.y + evening * w.z + night * w.w;
}

vec3 hazeColor(vec4 w) {
    return tint(w, vec3(0.980, 0.925, 0.886), vec3(0.941, 0.965, 0.933), vec3(0.965, 0.839, 0.769), vec3(0.235, 0.314, 0.471));
}

vec3 nearColor(vec4 w) {
    return tint(w, vec3(0.278, 0.416, 0.447), vec3(0.267, 0.439, 0.361), vec3(0.259, 0.275, 0.404), vec3(0.051, 0.090, 0.165));
}

// The color of ridge i, from far to near. Text is dark on a light theme: the nearest ridges are paler there.
vec3 ridgeColor(int i, vec4 w, vec3 haze) {
    if (i == 0) return tint(w, vec3(0.765, 0.796, 0.867), vec3(0.706, 0.804, 0.827), vec3(0.784, 0.667, 0.714), vec3(0.169, 0.227, 0.361));
    if (i == 1) return tint(w, vec3(0.643, 0.702, 0.800), vec3(0.580, 0.722, 0.714), vec3(0.651, 0.549, 0.643), vec3(0.133, 0.192, 0.314));
    if (i == 2) return tint(w, vec3(0.506, 0.600, 0.702), vec3(0.463, 0.635, 0.592), vec3(0.514, 0.435, 0.576), vec3(0.102, 0.157, 0.263));
    if (i == 3) return mix(tint(w, vec3(0.373, 0.502, 0.576), vec3(0.353, 0.541, 0.471), vec3(0.373, 0.345, 0.498), vec3(0.075, 0.122, 0.212)), haze, mix(0.30, 0.0, dark));
    return mix(nearColor(w), haze, mix(0.40, 0.0, dark));
}

// The page is this shader's where it is the background, and the theme's own lower down, where the log ends,
// as much as fade says. As a live wallpaper, with no log over it, it is this shader's all the way down.
float ground(float y) {
    return clamp(fade, 0.0, 1.0) * (y < 0.64 ? 0.80 * clamp((y - 0.42) / 0.22, 0.0, 1.0) : 0.80 + 0.20 * clamp((y - 0.64) / 0.20, 0.0, 1.0));
}

// How much c, a pixel of what is drawn on the page, belongs to a picture rather than to text: 0 on the way
// from the page to the text's color or the dim text's, 1 away from both.
float picture(vec3 c, vec3 page, vec3 ink, vec3 faint) {
    vec3 o = c - page;
    vec3 a = ink - page;
    vec3 b = faint - page;
    float off = min(length(o - a * clamp(dot(o, a) / max(dot(a, a), 0.0001), 0.0, 1.0)),
                    length(o - b * clamp(dot(o, b) / max(dot(b, b), 0.0001), 0.0, 1.0)));
    return smoothstep(0.015, 0.045, off);
}

vec4 sk_main(vec2 xy) {
    // The wallpaper shows less of the scene's height, so less of its flat foot.
    vec2 res = vec2(resolution.x, resolution.y / mix(1.0, 0.80, wallpaper));
    vec4 here = vec4(sk_eval_content(xy));
    float y = xy.y / res.y;
    if (y > 0.84 && wallpaper < 0.5 && fade >= 1.0) return vec4(here);

    // Not over text: a pixel that differs from the background is text or a line. Faint text over the
    // scene gets more of its own contrast, up to the full text's, as the page behind it is busier now.
    vec3 page = vec3(bg.rgb) * here.a;
    float ink = length(here.rgb - page);
    float full = length(vec3(fg.rgb) - vec3(bg.rgb));
    float gain = 1.0 + (clamp(full * 0.85 / max(ink, 0.001), 1.0, 2.1) - 1.0) * (1.0 - ground(y) * (1.0 - wallpaper));
    // A picture keeps its own colors: only text, on the way from the page to its color, gets more
    // contrast. Where the gain is 1, and on the bare page, there is nothing to check.
    if (gain > 1.0 && ink > 0.008) gain = mix(gain, 1.0, picture(here.rgb, page, vec3(fg.rgb) * here.a, vec3(dim.rgb) * here.a));
    vec3 letters = clamp(page + (here.rgb - page) * gain, 0.0, 1.0);
    // Text and pictures (icons, photos, emoji) are opaque, and Kolahal draws the page a step under
    // opaque: a pixel at full alpha is covered, whatever its color, and the scene stays behind it.
    float amount = (1.0 - clamp(ink * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, here.a));
    if (amount <= 0.0) return vec4(vec4(letters, here.a));

    vec4 raw = hours(date.w / 3600.0);
    vec4 w = themed(raw);
    vec3 haze = hazeColor(w);
    float small = min(res.x, res.y);

    // Five ridges from far to near, with a band of mist behind each nearer one. They are laid from the
    // nearest back: what each lets through of the ones behind is seen, so the ridges behind one that covers
    // a pixel, and the sky behind them, are not worked out there.
    vec3 color = vec3(0.0);
    float through = 1.0;
    float mist = dot(w, vec4(0.45, 0.4, 0.4, 0.35));
    float x = xy.x / max(res.x, 1.3 * res.y);
    float pixel = 1.0 / res.y;
    for (int k = 0; k < 5; k++) {
        int i = 4 - k;
        float n = float(i);
        float t = n / 4.0;
        float base = 0.42 + 0.18 * t;
        float amp = 0.22 - 0.12 * t;
        float b = breath(time - 0.3 * n);
        float rise = (0.003 + 0.009 * t) * b * 0.7;

        if (i < 4 && y > base - 0.6 * amp) {
            float u = (xy.x + time * (2.0 + 0.5 * n)) / res.x * 6.2832 + n * 1.7;
            float sides = (sin(u) + 0.5 * sin(2.0 * u + 1.0) + 0.333 * sin(3.0 * u + 2.1) + 0.2 * sin(5.0 * u + 4.0)) / 2.033;
            float band = clamp((y - (base - 0.6 * amp)) / (0.6 * amp + 0.06), 0.0, 1.0);
            float veil = band * mist * (0.78 + 0.22 * sides) * (0.8 + 0.2 * b);
            color += haze * (veil * through);
            through *= 1.0 - veil;
        }

        // Only a pixel between the highest crest and the foot needs the noise.
        float top = base - 1.40 * amp;
        float cover = step(base - rise, y);
        if (y > top - 0.012 && y < base) {
            // The crest is base - rise - 1.9 amp (shape - 0.2)^1.4. With a shape of clear or less the pixel shows
            // none of the ridge, and with under or more it is all ridge. The first two octaves are always added, the
            // other three only if they can still change which: those add at most 0.516 * (1/4 + 1/8 + 1/16).
            float clear = (base - rise - y - 0.5 * pixel) / (1.9 * amp);
            float under = (base - rise - y + 0.5 * pixel) / (1.9 * amp);
            clear = clear >= 0.0 ? 0.2 + pow(clear, 0.714286) : -1.0;
            under = under > 0.0 ? 0.2 + pow(under, 0.714286) : -1.0;
            float seed = 37.0 + 61.0 * n;
            float at = (x + tilt.x * 0.0016 * (1.0 + 3.0 * t)) * (2.2 + 2.5 * t);
            float shape = 0.0;
            float size = 0.516;
            for (int j = 0; j < 2; j++) {
                shape += size * octave(at, seed);
                at = at * 2.0 + 7.3;
                size *= 0.5;
            }
            if (shape + 0.22575 <= clear) {
                cover = 0.0;
            } else if (shape >= under) {
                cover = 1.0;
            } else {
                for (int j = 2; j < 5; j++) {
                    shape += size * octave(at, seed);
                    at = at * 2.0 + 7.3;
                    size *= 0.5;
                }
                float crest = base - amp * 1.9 * pow(max(0.0, shape - 0.2), 1.4) - rise;
                cover = clamp((y - crest) / pixel + 0.5, 0.0, 1.0);
            }
        }
        if (cover > 0.0) {
            float down = clamp((y - (base - amp)) / (amp + 0.06), 0.0, 1.0);
            float pale = down < 0.5 ? 0.30 * down : 0.15 + 0.80 * (down - 0.5);
            color += mix(ridgeColor(i, w, haze), haze, pale) * (cover * through);
            through *= 1.0 - cover;
        }
        if (through <= 0.0) break;
    }

    if (through > 0.0) {
        vec3 sky = tint(w, vec3(0.788, 0.847, 0.902), vec3(0.663, 0.796, 0.878), vec3(0.604, 0.627, 0.769), vec3(0.043, 0.071, 0.149));
        vec3 mid = tint(w, vec3(0.902, 0.875, 0.894), vec3(0.812, 0.886, 0.902), vec3(0.890, 0.718, 0.706), vec3(0.086, 0.129, 0.239));
        vec3 horizonSky = tint(w, vec3(0.973, 0.863, 0.784), vec3(0.933, 0.941, 0.875), vec3(0.965, 0.812, 0.624), vec3(0.145, 0.212, 0.353));
        float s = y / 0.5;
        vec3 behind = s < 0.55 ? mix(sky, mid, s / 0.55) : mix(mid, horizonSky, clamp((s - 0.55) / 0.45, 0.0, 1.0));

        // The sun by day and the moon by night, each on its own arc, from left to right.
        float h = date.w / 3600.0;
        bool moon = h < 5.5 || h > 19.5;
        float arc = moon ? (h > 12.0 ? h - 19.5 : h + 4.5) / 10.0 : (h - 5.5) / 14.0;
        float up = sin(3.1416 * clamp(arc, 0.0, 1.0));
        float low = moon ? 0.0 : 1.0 - smoothstep(0.25, 0.75, up);
        float r = small * mix(0.050, 0.064, low);
        vec2 sunAt = vec2(mix(0.60, 0.84, arc) * res.x, mix(0.37, 0.13, pow(max(up, 0.0), 0.8)) * res.y);
        float there = smoothstep(0.0, 0.10, up);
        vec3 disc = tint(raw, vec3(1.000, 0.953, 0.863), vec3(1.000, 0.992, 0.949), vec3(1.000, 0.902, 0.753), vec3(0.910, 0.925, 0.957));
        vec3 glow = tint(raw, vec3(1.000, 0.886, 0.722), vec3(1.000, 0.965, 0.847), vec3(1.000, 0.788, 0.541), vec3(0.616, 0.706, 0.847));

        vec2 off = xy - sunAt;
        float far = length(off);
        float wide = exp(-(off.x * off.x / 6.76 + off.y * off.y) / (res.y * res.y * 0.0110));
        float peak = moon ? 0.16 : mix(0.40, 0.62, low);
        float halo = max(0.0, 1.0 - far / (4.5 * r));
        float shine = (peak * wide + 0.35 * halo * halo * (moon ? 0.6 : 1.0)) * there * mix(1.0, 0.45, dark);
        behind = mix(behind, glow, clamp(shine, 0.0, 1.0));
        if (moon && dark > 0.5) {
            // Small stars, fewer near the moon and the horizon. A cell has one only if its number is 0.62 or more.
            vec2 cellAt = xy / (small * 0.052);
            vec2 id = floor(cellAt);
            float s = hash2(id);
            if (s >= 0.62) {
                vec2 star = fract(cellAt) - (0.2 + 0.6 * vec2(hash2(id + 7.1), hash2(id + 3.7)));
                float dot1 = 1.0 - smoothstep(0.012, 0.036 + 0.02 * s, length(star));
                behind += disc * dot1 * 0.45 * (1.0 - smoothstep(0.5, 1.0, y / 0.5)) * (1.0 - halo);
            }
        }
        float face = clamp(r - far + 0.5, 0.0, 1.0) * there;
        if (face > 0.0) {
            vec3 facing = disc;
            if (moon) {
                // Very faint patches.
                vec2 m = off / r;
                float patches = (1.0 - smoothstep(0.10, 0.62, length((m - vec2(-0.26, -0.22)) * vec2(0.8, 1.2)))) + (1.0 - smoothstep(0.06, 0.40, length((m - vec2(0.12, 0.02)) * vec2(1.3, 0.9))))
                    + 0.7 * (1.0 - smoothstep(0.05, 0.40, length((m - vec2(0.34, 0.40)) * vec2(0.9, 1.4))));
                facing *= 1.0 - 0.022 * clamp(patches, 0.0, 1.0);
            }
            behind = mix(behind, facing, face * mix(1.0, moon ? 0.92 : 0.75, dark));
        }

        // A small flock now and then, level with the sun, flapping and gliding: 'birds' of them, at most 7.
        // The third bird is the highest and the others step down from it on each side; a sixth and a
        // seventh are at the two ends. The loop goes to 7 and stops at 'birds', and past five the box
        // around the flock is one step wider and lower.
        float slot = floor(time / 46.0);
        float when = time - slot * 46.0;
        float side = hash(slot + 11.0) < 0.5 ? 1.0 : -1.0;
        float across = when / 27.0 * 1.4 - 0.2;
        vec2 flock = vec2((side > 0.0 ? across : 1.0 - across) * res.x,
            sunAt.y + (hash(slot + 3.0) - 0.3) * 0.06 * res.y - 0.02 * res.y * sin(across * 2.4));
        float wing = small * 0.017;
        float longer = birds > 5.5 ? 1.0 : 0.0;
        if (birds > 0.5 && hash(slot + 29.0) < 0.75 && abs(xy.x - flock.x) < wing * (11.0 + 3.4 * longer)
            && abs(xy.y - flock.y) < wing * (7.0 + 1.7 * longer)) {
            float ink = 0.0;
            for (int i = 0; i < 7; i++) {
                float n = float(i);
                if (n > birds - 0.5) {
                    break;
                }
                // Its place from one end to the other, -3 to 3; the third bird's is 0.
                float k = n < 4.5 ? n - 2.0 : (n < 5.5 ? -3.0 : 3.0);
                float own = hash(slot * 7.0 + n);
                vec2 b = (xy - flock - vec2(k * 3.4 + own * 1.6, abs(k) * 1.7 + own * 2.2) * wing * vec2(-side, 1.0))
                    / (wing * (0.75 + 0.35 * own));
                float a = abs(b.x);
                float flap = smoothstep(-0.1, 0.6, sin(time * 0.9 + n * 1.3)) * sin(time * (6.0 + own) + n * 2.0);
                float line = -(0.42 + 0.42 * flap) * (1.7 * a - 1.0 * a * a) + 0.18;
                float thick = 0.13 * (1.0 - 0.8 * a);
                ink = max(ink, step(a, 1.0) * (1.0 - smoothstep(thick * 0.6, thick + 0.06, abs(b.y - line))));
            }
            behind = mix(behind, nearColor(w), ink * 0.75);
        }
        color += behind * through;
    }

    // The foot: a quiet one of the scene's own, in the wallpaper and over the log where fade is under 1, and
    // over the log the theme's color as much as fade says. The upper part of the page has none of it.
    float own = mix(1.0 - clamp(fade, 0.0, 1.0), 1.0, wallpaper) * 0.92 * smoothstep(0.52, 0.84, y);
    if (own > 0.0) {
        vec3 near = mix(nearColor(w), haze, mix(0.40, 0.0, dark));
        color = mix(color, mix(mix(haze, vec3(0.94, 0.92, 0.89), 0.6), mix(vec3(0.059, 0.086, 0.149), near, 0.55), dark), own);
    }
    color = mix(color, vec3(bg.rgb), ground(y) * (1.0 - wallpaper));
    // Dither, so the long gradients have no bands.
    color += (hash2(xy) - 0.5) / 255.0;

    return vec4(vec4(mix(letters, color, amount), mix(here.a, 1.0, amount)));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"pond": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Pond
// @description A still pond under far hills, after woodblock prints, with rings of rain and a path of light that follows the hour
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.16.0
// @tags scene, nature, water
// @suits dark good, light good, wallpaper poor
// @param birds 0..7 = 5 Birds
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
// @animated
// @fps 20
// @still 41.5
//
// Flat shapes with one soft gradient each, and their reflections. Over the log the water gives way to
// the page lower down, where the newest lines are, as much as 'fade' says.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform float time;
uniform vec4 date;
uniform float dark;
uniform float wallpaper;
uniform float birds;
uniform float fade;
// The arrangement of the hills and the woods: 0 on home and as the live wallpaper, another number in a picture.
uniform float seed;
uniform vec4 bg;
uniform vec4 fg;
uniform vec4 dim;

// A number from 0 to 1 that looks random for each n or p (Dave Hoskins' hashes without sine).
float hash(float n) {
    float p = fract(n * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

float hash2(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Five octaves of value noise, 0 to 1: broad shapes with fine edges.
float noise(float x, float salt) {
    float sum = 0.0;
    float size = 0.516;
    for (int i = 0; i < 5; i++) {
        float at = floor(x);
        float f = fract(x);
        f = f * f * (3.0 - 2.0 * f);
        sum += size * mix(hash(at + salt), hash(at + 1.0 + salt), f);
        x = x * 2.0 + 7.3;
        size *= 0.5;
    }
    return sum;
}

// A slow breath: four seconds in, six out.
float breath(float t) {
    float p = mod(t, 10.0);
    return p < 4.0 ? 0.5 - 0.5 * cos(p * 0.7854) : 0.5 + 0.5 * cos((p - 4.0) * 0.5236);
}

// How much of morning, day, evening and night there is at hour h.
vec4 hours(float h) {
    float morning = smoothstep(5.0, 6.3, h) * (1.0 - smoothstep(9.3, 10.7, h));
    float day = smoothstep(9.3, 10.7, h) * (1.0 - smoothstep(16.2, 17.3, h));
    float evening = smoothstep(16.2, 17.3, h) * (1.0 - smoothstep(18.9, 20.0, h));
    vec4 w = vec4(morning, day, evening, 0.0);
    w.w = 1.0 - w.x - w.y - w.z;
    return w;
}

// The hour's colors for the theme. A dark one keeps its light text readable: each hour is a night with
// that hour's color, darkened, in it. A light one has no dark sky: its night is a pale, moonlit one.
vec4 themed(vec4 w) {
    vec4 deep = vec4(w.xyz * 0.19, 1.0 - 0.60 * (w.x + w.y + w.z));
    vec4 pale = vec4(w.x + 0.50 * w.w, w.y + 0.10 * w.w, w.z + 0.32 * w.w, 0.08 * w.w);
    return dark > 0.5 ? deep : pale;
}

// A color of the scene at this hour: its morning, day, evening and night colors, weighed by w.
vec3 tint(vec4 w, vec3 morning, vec3 day, vec3 evening, vec3 night) {
    return morning * w.x + day * w.y + evening * w.z + night * w.w;
}

// The colors used in more than one place. Each is made only where a pixel needs it.
vec3 discColor(vec4 raw) {
    return tint(raw, vec3(1.000, 0.953, 0.863), vec3(1.000, 0.992, 0.949), vec3(1.000, 0.902, 0.753), vec3(0.910, 0.925, 0.957));
}

vec3 glowColor(vec4 raw) {
    return tint(raw, vec3(1.000, 0.886, 0.722), vec3(1.000, 0.965, 0.847), vec3(1.000, 0.788, 0.541), vec3(0.616, 0.706, 0.847));
}

vec3 hazeColor(vec4 w) {
    return tint(w, vec3(0.980, 0.925, 0.886), vec3(0.941, 0.965, 0.933), vec3(0.965, 0.839, 0.769), vec3(0.235, 0.314, 0.471));
}

vec3 hillsColor(vec4 w) {
    return tint(w, vec3(0.643, 0.702, 0.800), vec3(0.580, 0.722, 0.714), vec3(0.651, 0.549, 0.643), vec3(0.133, 0.192, 0.314));
}

// Text is dark on a light theme: the woods are paler there.
vec3 woodsColor(vec4 w) {
    vec3 r3 = tint(w, vec3(0.373, 0.502, 0.576), vec3(0.353, 0.541, 0.471), vec3(0.373, 0.345, 0.498), vec3(0.075, 0.122, 0.212));
    return mix(r3, hazeColor(w), mix(0.38, 0.0, dark));
}

vec3 nearColor(vec4 w) {
    return tint(w, vec3(0.278, 0.416, 0.447), vec3(0.267, 0.439, 0.361), vec3(0.259, 0.275, 0.404), vec3(0.051, 0.090, 0.165));
}

// The far hills' height above the shore, as a part of the page's height, at x across.
float hillAt(float x) {
    return 0.03 + 0.085 * smoothstep(0.25, 0.85, noise(x * 3.4, 17.0 + seed));
}

// The woods' height, with two rows of round crowns along their top.
float woodAt(vec2 xy, float x, float small, float pixel, float b) {
    float crowns = 0.0;
    for (int i = 0; i < 2; i++) {
        float n = float(i);
        float width = small * (0.026 - 0.009 * n);
        float at = xy.x / width + n * 0.5;
        float id = floor(at);
        float f = at - id;
        for (int j = -1; j <= 1; j++) {
            // A crown is at most 0.9 of a cell wide each way from its middle, which is 0.3 to 0.7 into its cell.
            if ((j < 0 && f >= 0.6) || (j > 0 && f <= 0.4)) continue;
            float c = id + float(j);
            float radius = width * (0.55 + 0.35 * hash(c + 71.0 * n + seed));
            float dx = (at - c - 0.5 - 0.4 * (hash(c * 1.7 + 5.0 + seed) - 0.5)) * width;
            crowns = max(crowns, sqrt(max(0.0, radius * radius - dx * dx)));
        }
    }
    return (0.006 + 0.030 * smoothstep(0.3, 0.8, noise(x * 9.0, 91.0 + seed)) + crowns * pixel * 0.8) * (1.0 + 0.14 * b);
}

// The page is this shader's where it is the background, and the theme's own lower down, where the log ends,
// as much as fade says. As a live wallpaper, with no log over it, it is this shader's all the way down.
float ground(float y) {
    return clamp(fade, 0.0, 1.0) * (y < 0.64 ? 0.80 * clamp((y - 0.42) / 0.22, 0.0, 1.0) : 0.80 + 0.20 * clamp((y - 0.64) / 0.20, 0.0, 1.0));
}

// How much c, a pixel of what is drawn on the page, belongs to a picture rather than to text: 0 on the way
// from the page to the text's color or the dim text's, 1 away from both.
float picture(vec3 c, vec3 page, vec3 ink, vec3 faint) {
    vec3 o = c - page;
    vec3 a = ink - page;
    vec3 b = faint - page;
    float off = min(length(o - a * clamp(dot(o, a) / max(dot(a, a), 0.0001), 0.0, 1.0)),
                    length(o - b * clamp(dot(o, b) / max(dot(b, b), 0.0001), 0.0, 1.0)));
    return smoothstep(0.015, 0.045, off);
}

vec4 sk_main(vec2 xy) {
    // The wallpaper shows less of the scene's height, so less of its flat foot.
    vec2 res = vec2(resolution.x, resolution.y / mix(1.0, 0.74, wallpaper));
    vec4 here = vec4(sk_eval_content(xy));
    float y = xy.y / res.y;
    if (y > 0.84 && wallpaper < 0.5 && fade >= 1.0) return vec4(here);

    // Not over text: a pixel that differs from the background is text or a line. Faint text over the
    // scene gets more of its own contrast, up to the full text's, as the page behind it is busier now.
    vec3 page = vec3(bg.rgb) * here.a;
    float ink = length(here.rgb - page);
    float full = length(vec3(fg.rgb) - vec3(bg.rgb));
    float gain = 1.0 + (clamp(full * 0.85 / max(ink, 0.001), 1.0, 2.1) - 1.0) * (1.0 - ground(y) * (1.0 - wallpaper));
    // A picture keeps its own colors: only text, on the way from the page to its color, gets more
    // contrast. Where the gain is 1, and on the bare page, there is nothing to check.
    if (gain > 1.0 && ink > 0.008) gain = mix(gain, 1.0, picture(here.rgb, page, vec3(fg.rgb) * here.a, vec3(dim.rgb) * here.a));
    vec3 letters = clamp(page + (here.rgb - page) * gain, 0.0, 1.0);
    // Text and pictures (icons, photos, emoji) are opaque, and Kolahal draws the page a step under
    // opaque: a pixel at full alpha is covered, whatever its color, and the scene stays behind it.
    float amount = (1.0 - clamp(ink * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, here.a));
    if (amount <= 0.0) return vec4(vec4(letters, here.a));

    vec4 raw = hours(date.w / 3600.0);
    vec4 w = themed(raw);
    const float SHORE = 0.33;

    // The sun by day and the moon by night, each on its own arc, from left to right.
    float h = date.w / 3600.0;
    bool moon = h < 5.5 || h > 19.5;
    float arc = moon ? (h > 12.0 ? h - 19.5 : h + 4.5) / 10.0 : (h - 5.5) / 14.0;
    float up = sin(3.1416 * clamp(arc, 0.0, 1.0));
    float low = moon ? 0.0 : 1.0 - smoothstep(0.25, 0.75, up);
    float small = min(res.x, res.y);
    float r = small * mix(0.050, 0.064, low);
    vec2 sunAt = vec2(mix(0.60, 0.84, arc) * res.x, mix(0.315, 0.13, pow(max(up, 0.0), 0.8)) * res.y);
    float there = smoothstep(0.0, 0.10, up);
    float pixel = 1.0 / res.y;
    float night = dark > 0.5 ? 1.0 : 0.0;
    float b = breath(time) * 0.7;

    // The hills and the woods are needed only near the shore, for themselves and for their reflections. The
    // hills are at most 0.115 of the page tall and the woods at most woodTop, less a pixel of soft edge.
    float above = SHORE - y;
    float x = xy.x / max(res.x, 1.3 * res.y);
    float hillTop = 0.116 + pixel;
    float woodTop = (0.037 + 0.019 * small * pixel) * 1.1 + pixel;
    // Above the shore, how far up the pixel is; below it, how far up its reflection is, flipped and three
    // quarters as tall.
    float mirrored = -above / 0.75;
    float reach = y < SHORE ? above : mirrored;
    float wood = 0.0;
    if (reach < woodTop) wood = woodAt(xy, x, small, pixel, b);
    // How much the woods and the hills cover a pixel above the shore. Where either covers it all, nothing
    // behind it shows: the hills aren't needed where the woods cover them.
    float woodCover = y < SHORE ? clamp((wood - above) / pixel + 0.5, 0.0, 1.0) : 0.0;
    float hill = 0.0;
    if (reach < hillTop && woodCover < 1.0) hill = hillAt(x);
    float hillCover = clamp((hill - above) / pixel + 0.5, 0.0, 1.0);

    vec3 color;
    if (y < SHORE) {
        float s = y / SHORE;
        vec3 sky = tint(w, vec3(0.788, 0.847, 0.902), vec3(0.663, 0.796, 0.878), vec3(0.604, 0.627, 0.769), vec3(0.043, 0.071, 0.149));
        vec3 mid = tint(w, vec3(0.902, 0.875, 0.894), vec3(0.812, 0.886, 0.902), vec3(0.890, 0.718, 0.706), vec3(0.086, 0.129, 0.239));
        vec3 horizonSky = tint(w, vec3(0.973, 0.863, 0.784), vec3(0.933, 0.941, 0.875), vec3(0.965, 0.812, 0.624), vec3(0.145, 0.212, 0.353));
        color = s < 0.55 ? mix(sky, mid, s / 0.55) : mix(mid, horizonSky, clamp((s - 0.55) / 0.45, 0.0, 1.0));

        if (hillCover < 1.0 && woodCover < 1.0) {
            vec2 off = xy - sunAt;
            float far = length(off);
            float wide = exp(-(off.x * off.x / 6.76 + off.y * off.y) / (res.y * res.y * 0.0110));
            float peak = moon ? 0.16 : mix(0.40, 0.62, low);
            float halo = max(0.0, 1.0 - far / (4.5 * r));
            float shine = (peak * wide + 0.35 * halo * halo * (moon ? 0.6 : 1.0)) * there * mix(1.0, 0.45, dark);
            color = mix(color, glowColor(raw), clamp(shine, 0.0, 1.0));
            if (moon && dark > 0.5) {
                // Small stars, fewer near the moon and the horizon. A cell has one only if its number is 0.62 or more.
                vec2 cellAt = xy / (small * 0.052);
                vec2 id = floor(cellAt);
                float s = hash2(id);
                if (s >= 0.62) {
                    vec2 star = fract(cellAt) - (0.2 + 0.6 * vec2(hash2(id + 7.1), hash2(id + 3.7)));
                    float dot1 = 1.0 - smoothstep(0.012, 0.036 + 0.02 * s, length(star));
                    color += discColor(raw) * dot1 * 0.45 * (1.0 - smoothstep(0.5, 1.0, y / SHORE)) * (1.0 - halo);
                }
            }
            float face = clamp(r - far + 0.5, 0.0, 1.0) * there;
            if (face > 0.0) {
                vec3 facing = discColor(raw);
                if (moon) {
                    // Very faint patches.
                    vec2 m = off / r;
                    float patches = (1.0 - smoothstep(0.10, 0.62, length((m - vec2(-0.26, -0.22)) * vec2(0.8, 1.2)))) + (1.0 - smoothstep(0.06, 0.40, length((m - vec2(0.12, 0.02)) * vec2(1.3, 0.9))))
                        + 0.7 * (1.0 - smoothstep(0.05, 0.40, length((m - vec2(0.34, 0.40)) * vec2(0.9, 1.4))));
                    facing *= 1.0 - 0.022 * clamp(patches, 0.0, 1.0);
                }
                color = mix(color, facing, face * mix(1.0, moon ? 0.92 : 0.75, dark));
            }

            // A small flock now and then, level with the sun, flapping and gliding: 'birds' of them, at most 7.
            // The third bird is the highest and the others step down from it on each side; a sixth and a
            // seventh are at the two ends. The loop goes to 7 and stops at 'birds', and past five the box
            // around the flock is one step wider and lower.
            float slot = floor(time / 46.0);
            float when = time - slot * 46.0;
            float side = hash(slot + 11.0) < 0.5 ? 1.0 : -1.0;
            float across = when / 27.0 * 1.4 - 0.2;
            vec2 flock = vec2((side > 0.0 ? across : 1.0 - across) * res.x,
                sunAt.y + (hash(slot + 3.0) - 0.3) * 0.06 * res.y - 0.02 * res.y * sin(across * 2.4));
            float wing = small * 0.017;
            float longer = birds > 5.5 ? 1.0 : 0.0;
            if (birds > 0.5 && hash(slot + 29.0) < 0.75 && abs(xy.x - flock.x) < wing * (11.0 + 3.4 * longer)
                && abs(xy.y - flock.y) < wing * (7.0 + 1.7 * longer)) {
                float ink = 0.0;
                for (int i = 0; i < 7; i++) {
                    float n = float(i);
                    if (n > birds - 0.5) {
                        break;
                    }
                    // Its place from one end to the other, -3 to 3; the third bird's is 0.
                    float k = n < 4.5 ? n - 2.0 : (n < 5.5 ? -3.0 : 3.0);
                    float own = hash(slot * 7.0 + n);
                    vec2 b = (xy - flock - vec2(k * 3.4 + own * 1.6, abs(k) * 1.7 + own * 2.2) * wing * vec2(-side, 1.0))
                        / (wing * (0.75 + 0.35 * own));
                    float a = abs(b.x);
                    float flap = smoothstep(-0.1, 0.6, sin(time * 0.9 + n * 1.3)) * sin(time * (6.0 + own) + n * 2.0);
                    float line = -(0.42 + 0.42 * flap) * (1.7 * a - 1.0 * a * a) + 0.18;
                    float thick = 0.13 * (1.0 - 0.8 * a);
                    ink = max(ink, step(a, 1.0) * (1.0 - smoothstep(thick * 0.6, thick + 0.06, abs(b.y - line))));
                }
                color = mix(color, nearColor(w), ink * 0.75);
            }
        }

        if (hillCover > 0.0) {
            color = mix(color, mix(hazeColor(w), hillsColor(w), mix(0.55, 1.0, clamp(above / max(hill, 0.001), 0.0, 1.0))), hillCover);
        }
        if (woodCover > 0.0) {
            color = mix(color, mix(hazeColor(w), woodsColor(w), mix(0.70, 1.0, clamp(above / max(wood, 0.001), 0.0, 1.0))), woodCover);
        }
    } else {
        float deep = (y - SHORE) / (1.0 - SHORE);
        vec3 water1 = tint(w, vec3(0.941, 0.863, 0.816), vec3(0.875, 0.914, 0.875), vec3(0.941, 0.804, 0.690), vec3(0.133, 0.188, 0.310));
        vec3 water2 = tint(w, vec3(0.812, 0.859, 0.890), vec3(0.725, 0.827, 0.847), vec3(0.788, 0.706, 0.741), vec3(0.063, 0.102, 0.188));
        vec3 water3 = tint(w, vec3(0.718, 0.792, 0.847), vec3(0.639, 0.765, 0.800), vec3(0.663, 0.639, 0.741), vec3(0.047, 0.078, 0.157));
        color = deep < 0.3 ? mix(water1, water2, deep / 0.3) : mix(water2, water3, (deep - 0.3) / 0.7);

        // Reflections.
        if (mirrored < hillTop) {
            color = mix(color, hillsColor(w), 0.30 * clamp((hill - mirrored) / pixel * 0.5 + 0.5, 0.0, 1.0));
        }
        if (mirrored < woodTop) {
            color = mix(color, woodsColor(w), 0.50 * clamp((wood - mirrored) / pixel * 0.5 + 0.5, 0.0, 1.0));
        }

        // Fine streaks of light: short and packed far off, longer nearby.
        float rows = sqrt(deep) * 46.0;
        float row = floor(rows);
        float middle = (row + 0.2 + 0.6 * hash(row * 3.1)) / 46.0;
        float rowY = SHORE + middle * middle * (1.0 - SHORE);
        float reach = res.x * mix(0.03, 0.30, clamp(middle * 1.3, 0.0, 1.0));
        float line = 1.0 - smoothstep(0.4, 1.3, abs(y - rowY) / pixel);
        if (line > 0.0) {
            float streaks = 0.0;
            for (int i = 0; i < 2; i++) {
                float n = float(i);
                float mid2 = hash(row * 5.3 + n * 17.0) * res.x + 3.0 * sin(time * 0.25 + row);
                streaks = max(streaks, 1.0 - smoothstep(0.6, 1.0, abs(xy.x - mid2) / reach));
            }
            color = mix(color, vec3(1.0), line * streaks * mix(0.35, 0.06, night));
        }

        // The path of light under the sun or the moon: a soft glow, and glints that twinkle and sway.
        // A glint is a short line on its row: a pixel farther from the row's middle than thick has none.
        float path = 1.0 - smoothstep(0.54, 0.66, y);
        if (path > 0.0 && there > 0.0) {
            float spread = r * (1.0 + 7.0 * deep);
            float away = (xy.x - sunAt.x) / spread;
            float shine = exp(-away * away * 0.7) * path * there;
            color = mix(color, glowColor(raw), shine * mix(0.30, 0.10, night) * (moon ? 0.7 : 1.0));
            float grow = sqrt(deep) * 34.0;
            float step1 = floor(grow);
            float at = (step1 + 0.5) / 34.0;
            float glintY = SHORE + at * at * (1.0 - SHORE);
            float thick = 1.2 + 5.0 * deep;
            if (abs(y - glintY) / pixel < thick) {
                float own = hash(step1 * 2.3 + 40.0);
                float twinkle = 0.5 + 0.5 * sin(time * 6.2832 / mix(3.5, 10.0, own) + own * 40.0);
                float sway = (1.0 + 5.0 * own) * sin(time * 0.5 + own * 20.0);
                float half1 = spread * mix(0.25, 0.85, hash(step1 * 7.7 + 2.0));
                vec2 g = vec2(max(0.0, abs(xy.x - sunAt.x - sway - (hash(step1 * 4.1) - 0.5) * spread * 0.9) - half1), (y - glintY) / pixel);
                float glint = 1.0 - smoothstep(thick * 0.6, thick, length(g));
                color = mix(color, discColor(raw), glint * twinkle * exp(-away * away * 0.5) * path * there * mix(0.85, 0.45, night) * (1.0 - 0.5 * deep));
            }
        }

        // Rings of rain, in perspective. A drop falls no lower than 0.632 of the page, and its rings reach at most
        // 0.052 of the page's smaller side above and below it. A drop is tested first for its row, then for
        // its age, then for its place across.
        if (y < 0.64 + 0.052 * small / res.y) {
            float rings = 0.0;
            for (int i = 0; i < 5; i++) {
                float id = floor(time / 0.82) - float(i);
                float e = mod(id, 4096.0);
                float dropY = SHORE + 0.012 + (0.62 - SHORE) * pow(hash(e + 9.0), 1.4);
                float dropDeep = (dropY - SHORE) / (1.0 - SHORE);
                float flat1 = 0.16 + 0.30 * dropDeep;
                vec2 q = vec2(0.0, (y - dropY) * res.y);
                q.y /= flat1;
                if (abs(q.y) >= small * mix(0.035, 0.13, dropDeep + 0.3) * 1.1) continue;
                float age = time - (id + 0.8 * hash(e + 5.0)) * 0.82;
                if (age <= 0.0 || age >= 3.72) continue;
                float most = small * mix(0.035, 0.13, dropDeep + 0.3 * hash(e + 33.0));
                q.x = xy.x - hash(e + 21.0) * res.x;
                float l = length(q);
                if (l < most * 1.1) {
                    for (int j = 0; j < 3; j++) {
                        float a = age - 0.26 * float(j);
                        if (a > 0.0 && a < 3.2) {
                            float thin = mix(1.0, flat1, abs(q.y) / max(l, 1.0));
                            rings += (1.0 - smoothstep(0.5, 1.5, abs(l - most * sqrt(a / 3.2)) * thin)) * (1.0 - a / 3.2) * (1.0 - 0.25 * float(j));
                        }
                    }
                }
            }
            if (rings > 0.0) {
                color = mix(color, night > 0.5 ? vec3(0.66, 0.75, 0.92) : nearColor(w), clamp(rings, 0.0, 1.0) * mix(0.30, 0.38, night));
            }
        }

        // The hairline of light along the shore.
        color = mix(color, vec3(1.0), (1.0 - smoothstep(0.5, 1.8, (y - SHORE) / pixel)) * mix(0.45, 0.08, night));
    }

    // The foot: a quiet one of the scene's own, in the wallpaper and over the log where fade is under 1, and
    // over the log the theme's color as much as fade says. The upper part of the page has none of it.
    float own = mix(1.0 - clamp(fade, 0.0, 1.0), 1.0, wallpaper) * mix(0.70, 0.80, dark) * smoothstep(0.50, 1.0, xy.y / resolution.y);
    if (own > 0.0) color = mix(color, mix(mix(hazeColor(w), vec3(0.94, 0.92, 0.89), 0.4), mix(vec3(0.059, 0.086, 0.149), nearColor(w), 0.55), dark), own);
    color = mix(color, vec3(bg.rgb), ground(y) * (1.0 - wallpaper));
    // Dither, so the long gradients have no bands.
    color += (hash2(xy) - 0.5) / 255.0;

    return vec4(vec4(mix(letters, color, amount), mix(here.a, 1.0, amount)));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"koi": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Koi
// @description Koi from above in clear dark water, among lily pads and a lotus bud. The longer the phone rested, the more of them swim in the open. It follows the hour
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.16.0
// @tags scene, nature, water
// @suits dark good, light good, wallpaper poor
// @param rest 0..480 = 480 Time away @follow away * 1
// @param speed 0.0..2.0 = 1.0 Speed
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
// @animated
// @fps 20
//
// A pond from straight above. rest is how many minutes the phone was left alone before the last unlock. After a
// short while one shy koi is out, clearest near the lily pads; after some hours a second is up with it, and after a
// night three swim near the surface. Each fish always swims its own loop, whatever rest is. rest only says how deep:
// a fish sinks out of sight, darker, softer and smaller, and rises again further along its way.
//
// How a fish is drawn: its loop gives a place, a direction and a bend. The pixel is turned into the fish's own
// space along that bend: x from 0 at the nose to 1 at the root of the tail, y to its side. There a fish is a
// straight, simple shape, so its patches, scales and fins bend and travel with it.
//
// Every motion is a whole number of turns in ten minutes, so the clock starts again there without a jump. The pads
// are worked out first: a pixel under one needs no water and no fish. A pixel looks at a fish only when it is near
// it. Over the log the pond sits higher, fades into the page low down as much as 'fade' says, and the fish are pale
// shapes in the water.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform float time;
uniform vec4 date;
uniform float dark;
uniform float wallpaper;
uniform float rest;
uniform float speed;
uniform float fade;
uniform vec4 bg;
uniform vec4 fg;
uniform vec4 link;
uniform vec4 info;
uniform vec4 good;
uniform vec4 warn;
uniform vec4 error;

// Places are in screen widths from the middle of the bottom edge, y up. The light falls from the upper left, so
// shadows lie down and to the right.
const vec2 SHADOW = vec2(0.045, -0.065);
const vec2 LIT = vec2(-0.6, 0.8);
// One turn in the ten minutes after which the clock starts again.
const float TURN = 0.01047198;
const float HALF_BODY = 0.108;

// A number from 0 to 1 that looks random for each p (Dave Hoskins' hash without sine).
float hash2(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

float noise(vec2 p) {
    vec2 at = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash2(at), hash2(at + vec2(1.0, 0.0)), f.x),
        mix(hash2(at + vec2(0.0, 1.0)), hash2(at + vec2(1.0, 1.0)), f.x), f.y);
}

// About the distance from p to the edge of an ellipse of the float sizes r, less than 0 inside.
float oval(vec2 p, vec2 r) {
    float a = length(p / r);
    float b = length(p / (r * r));
    return b > 0.001 ? a * (a - 1.0) / b : -min(r.x, r.y);
}

// The web of light that ripples throw on the bottom, 0 to 1: the soft borders between cells whose middles wander,
// brightest where three cells meet. Bending the plane first keeps the borders from being straight.
float web(vec2 q, float t) {
    vec2 p = q * 5.0 + 0.42 * vec2(sin(q.y * 9.0 + t * TURN * 13.0), sin(q.x * 8.0 - t * TURN * 11.0));
    vec2 at = floor(p);
    vec2 f = p - at;
    float sum = 0.0;
    float most = 0.0;
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            vec2 cell = vec2(float(x), float(y));
            float n = hash2(at + cell + 40.0);
            float a = 6.2832 * n + t * TURN * (n > 0.5 ? 26.0 : -21.0);
            vec2 d = cell + 0.5 + 0.34 * vec2(cos(a), sin(a + 2.0 * n)) - f;
            float w = exp(-9.0 * dot(d, d));
            sum += w;
            most = max(most, w);
        }
    }
    float shared = 1.0 - most / max(sum, 0.000001);
    return smoothstep(0.16, 0.62, shared);
}

// ---- The fish -----------------------------------------------------------------------------------

// The loop a fish swims: its middle, its float sizes, how far it strays from an ellipse, and which way round.
struct Loop {
    vec2 c;
    vec2 r;
    float w;
    float way;
};

// A fish: its middle, where it heads, how it bends, what the bend misses (a, b), its length and its tail's beat.
struct Fish {
    vec2 m;
    vec2 t;
    float k;
    float a;
    float b;
    float size;
    float beat;
};

// How deep fish i swims at height y, from 0, near the surface, to 1, out of sight.
float depthOf(int i, float y) {
    if (i == 0) return 0.62 * (1.0 - smoothstep(0.0, 180.0, rest)) * smoothstep(0.25, 0.70, y);
    if (i == 1) return 1.0 - smoothstep(30.0, 300.0, rest);
    return 1.0 - smoothstep(180.0, 420.0, rest);
}

Loop loopOf(int i) {
    Loop o;
    if (i == 0) {
        o.c = vec2(0.06, 0.52);
        o.r = vec2(0.31, 0.34);
        o.w = 0.007;
        o.way = 1.0;
    } else if (i == 1) {
        o.c = vec2(-0.03, 0.59);
        o.r = vec2(0.31, 0.35);
        o.w = 0.012;
        o.way = 1.0;
    } else {
        o.c = vec2(0.0, 1.06);
        o.r = vec2(0.31, 0.29);
        o.w = 0.007;
        o.way = -1.0;
    }
    return o;
}

vec2 along(Loop o, float h) {
    return o.c + o.r * vec2(cos(h), sin(h)) + o.w * vec2(sin(2.0 * h), cos(2.0 * h));
}

// From a pixel to the distance along an arc that starts at m toward t and bends by k, and the distance beside it.
vec2 arcSpace(vec2 q, vec2 m, vec2 t, float k) {
    vec2 d = q - m;
    float x = dot(d, t);
    float y = dot(d, vec2(-t.y, t.x));
    float c = 1.0 - k * y;
    float r = sqrt(max(k * k * x * x + c * c, 0.00000001));
    return vec2(atan(k * x, c) / k, (2.0 * y - k * (x * x + y * y)) / (1.0 + r));
}

// How far the fish's middle line lies beside its arc, s along it. The tail swings the widest.
float spine(Fish f, float s) {
    float a = clamp(0.5 - s / f.size, 0.0, 1.5);
    return s * s * (f.a + f.b * s) + f.size * (0.006 + 0.040 * a * a) * sin(5.0 * a - f.beat);
}

// From a pixel to the fish's own space: x from the nose to the tail, y to the side, both in its lengths.
vec2 fishSpace(vec2 q, Fish f) {
    vec2 c = arcSpace(q, f.m, f.t, f.k);
    if (abs(c.y) > 0.42 * f.size || c.x > 0.6 * f.size || c.x < -1.1 * f.size) return vec2(9.0, 9.0);
    float e = 0.02 * f.size;
    float y = c.y - spine(f, c.x);
    float g = (spine(f, c.x + e) - spine(f, c.x - e)) / (2.0 * e);
    // One step toward the nearest point of the middle line.
    float s = c.x + g * y / (1.0 + g * g);
    y = (c.y - spine(f, s) - g * (c.x - s)) / sqrt(1.0 + g * g);
    return vec2(0.5 - s / f.size, y / f.size);
}

float bodyHalf(float a) {
    return HALF_BODY * (1.0 - 0.80 * smoothstep(0.32, 1.06, a));
}

float tailHalf(float a) {
    return 0.022 + 0.108 * smoothstep(0.96, 1.46, a);
}

float bodyEdge(vec2 b) {
    if (b.x < 0.32) return oval(b - vec2(0.32, 0.0), vec2(0.32, HALF_BODY));
    return max(abs(b.y) - bodyHalf(b.x), b.x - 1.05);
}

// The fish's soft shadow on the bottom.
float fishShadow(vec2 b) {
    if (b.x > 1.5) return 0.0;
    float d = b.x < 1.0 ? bodyEdge(b) : abs(b.y) - tailHalf(b.x);
    d = max(d, b.x - 1.32);
    d = min(d, oval(vec2(b.x - 0.41, abs(b.y) - 0.13), vec2(0.08, 0.05)));
    return 1.0 - smoothstep(-0.055, 0.055, d);
}

// A pair of fins that open like fans from root: how much they cover, thin as film, with rays.
float fan(vec2 b, vec2 root, float angle, vec2 r, float soft) {
    vec2 d = vec2(b.x, abs(b.y)) - root;
    vec2 dir = vec2(cos(angle), sin(angle));
    vec2 o = vec2(dot(d, dir), dot(d, vec2(-dir.y, dir.x)));
    if (o.x < -0.02 || o.x > 2.1 * r.x) return 0.0;
    float u = clamp(o.x / (2.0 * r.x), 0.0, 1.0);
    // The rays run from the root; the front edge is the firmest.
    float ray = 0.5 + 0.5 * cos(atan(o.y, o.x + 0.02) * 26.0);
    float front = smoothstep(0.35, 1.0, -o.y / r.y);
    o.x -= r.x * 0.92;
    o.y /= 0.62 + 0.62 * u;
    float d2 = oval(o, r);
    float cover = 1.0 - smoothstep(-soft, soft, d2);
    float film = mix(0.72, 0.26, u) + 0.16 * ray * u + 0.22 * front;
    return cover * (film + 0.12 * smoothstep(-0.010, 0.0, d2));
}

// One fish, its color already multiplied by how much it covers. px: a pixel's size.
vec4 drawFish(vec2 b, Fish f, int i, float px, vec3 white, vec3 red, vec3 film, vec3 deep, vec3 light, float shine) {
    if (b.x < -0.03 || b.x > 1.5 || abs(b.y) > 0.32) return vec4(0.0);
    float soft = px / f.size;
    float edge = bodyEdge(b);
    // The body thins out into the tail.
    float body = (1.0 - smoothstep(-soft, soft, edge)) * (1.0 - smoothstep(0.95, 1.05, b.x));
    vec4 made = vec4(0.0);

    if (body < 1.0) {
        float cover = 0.0;
        if (b.x > 0.94) {
            // The tail: two lobes that part and end in points, thinner and clearer toward the tips.
            float o = tailHalf(b.x);
            float u = clamp((b.x - 1.0) / 0.45, 0.0, 1.0);
            float parted = 0.127 * pow(clamp((b.x - 1.13) / 0.32, 0.0, 1.0), 1.5);
            float side = abs(b.y);
            cover = smoothstep(-soft, soft, o - side) * smoothstep(-soft, soft, side - parted + 2.0 * soft)
                * smoothstep(0.95, 1.0, b.x) * (1.0 - smoothstep(1.41, 1.45, b.x));
            float ray = 0.5 + 0.5 * cos(b.y / max(o, 0.01) * 27.0);
            float rim = smoothstep(0.76, 0.98, side / max(o, 0.01));
            cover *= mix(0.86, 0.30, sqrt(u)) + 0.16 * ray * u + 0.24 * rim * u;
        } else {
            // The paired fins open and close a little, slower than the tail.
            float sway = 0.10 * sin(f.beat * 0.5);
            cover = max(fan(b, vec2(0.28, 0.080), 0.80 + sway, vec2(0.098, 0.048), soft),
                fan(b, vec2(0.62, 0.060), 0.55 - sway, vec2(0.058, 0.026), soft));
        }
        cover = min(cover, 1.0);
        made = vec4(film * cover, cover);
    }
    if (body <= 0.0) return made;

    // The red patches, each fish its own three. They are fixed in the fish's space, so they bend with it.
    vec4 s1;
    vec4 s2;
    vec4 s3;
    if (i == 0) {
        s1 = vec4(0.17, 0.015, 0.09, 0.060);
        s2 = vec4(0.47, -0.030, 0.13, 0.090);
        s3 = vec4(0.82, 0.015, 0.09, 0.070);
    } else if (i == 1) {
        s1 = vec4(0.26, -0.030, 0.17, 0.085);
        s2 = vec4(0.60, 0.035, 0.15, 0.080);
        s3 = vec4(0.93, 0.0, 0.06, 0.060);
    } else {
        s1 = vec4(0.15, 0.000, 0.062, 0.048);
        s2 = vec4(0.56, 0.070, 0.10, 0.050);
        s3 = vec4(0.76, -0.045, 0.09, 0.045);
    }
    float patches = min(oval(b - s1.xy, s1.zw), min(oval(b - s2.xy, s2.zw), oval(b - s3.xy, s3.zw)));
    patches += (noise(b * vec2(13.0, 17.0) + float(i) * 9.0) - 0.5) * (i == 2 ? 0.022 : 0.045);
    float inked = 1.0 - smoothstep(-0.007 - soft, 0.007 + soft, patches);
    // Deeper in the middle of a patch than at its edge.
    vec3 skin = mix(white, red * (1.0 - 0.14 * smoothstep(0.0, 0.05, -patches)), inked);

    // A round back. v goes from -1 at one flank to 1 at the other.
    float v = clamp(b.y / max(bodyHalf(b.x), 0.01), -1.0, 1.0);
    float v2 = v * v;
    float toLight = dot(vec2(-f.t.y, f.t.x), LIT) * v;
    skin = mix(skin, deep, 0.40 * v2 * v2 + 0.08 * v2);
    skin *= 0.95 + 0.13 * toLight;

    // The scales: a fine net behind the head, faint at the flanks.
    float net = abs(sin((b.x / 0.034 + b.y / 0.040) * 1.5708) * sin((b.x / 0.034 - b.y / 0.040) * 1.5708));
    float scaly = smoothstep(0.28, 0.40, b.x) * (1.0 - v2) * (1.0 - smoothstep(0.006, 0.014, soft));
    skin *= 1.0 + (0.12 * net - 0.05) * scaly;

    // The edge of the gills, and a soft dip behind the head.
    float gill = abs(b.x - 0.255 + 0.045 * v2);
    skin = mix(skin, deep, 0.18 * (1.0 - smoothstep(0.0, 0.014 + soft, gill)) * smoothstep(0.3, 0.8, abs(v)));

    // The wet sheen: a narrow light along the back on the side of the light, broken by the scales.
    float up = sqrt(max(1.0 - v2, 0.0));
    float sheen = pow(clamp(0.42 * toLight + 0.908 * up, 0.0, 1.0), 36.0);
    sheen *= smoothstep(0.03, 0.16, b.x) * (1.0 - smoothstep(0.70, 1.0, b.x)) * (0.62 + 0.55 * net * scaly);
    skin = mix(skin, light, 0.34 * shine * sheen);

    // The back fin from above: a thin leaf that leans with the stroke.
    float lean = 0.012 * sin(f.beat - 2.6);
    float leaf = oval(b - vec2(0.55, lean * smoothstep(0.38, 0.72, b.x)), vec2(0.17, 0.011));
    skin = mix(skin, mix(skin, white, 0.50) * 0.86, 1.0 - smoothstep(-soft, soft + 0.004, leaf));

    float eye = length(vec2(b.x - 0.115, abs(b.y) - 0.066));
    skin = mix(skin, deep * 0.45, 0.85 * (1.0 - smoothstep(0.009 - soft, 0.010 + soft, eye)));
    return vec4(skin * body, body) + made * (1.0 - body);
}

// ---- The pads -----------------------------------------------------------------------------------

// Pad i: its middle, its radius, and where its slit points. The first six are all a phone shows; the rest lie at
// the sides of a wider screen.
vec4 padAt(int i) {
    if (i == 0) return vec4(0.43, 0.12, 0.240, 0.62);
    if (i == 1) return vec4(0.03, -0.01, 0.190, 3.05);
    if (i == 2) return vec4(-0.41, 0.05, 0.172, -0.75);
    if (i == 3) return vec4(0.47, 0.47, 0.122, 4.35);
    if (i == 4) return vec4(0.215, 0.335, 0.074, 3.90);
    if (i == 5) return vec4(-0.185, 0.185, 0.048, 0.10);
    if (i == 6) return vec4(-0.79, 0.00, 0.215, 1.10);
    if (i == 7) return vec4(-0.66, 0.27, 0.085, 2.60);
    if (i == 8) return vec4(0.84, 0.02, 0.190, 5.00);
    if (i == 9) return vec4(0.80, 0.33, 0.130, 4.30);
    if (i == 10) return vec4(-1.20, 0.10, 0.200, 3.60);
    return vec4(1.22, 0.10, 0.215, 2.75);
}

// How pad i looks: how wide its slit is, its tone (-1 young and bronze, 1 old and yellow), where its rim is folded
// over (9 for nowhere), and where it is worn (9 for nowhere).
vec4 padLook(int i) {
    if (i == 0) return vec4(0.13, 0.10, 9.0, 2.30);
    if (i == 1) return vec4(0.24, 0.55, 1.05, 9.0);
    if (i == 2) return vec4(0.07, -0.15, 9.0, 1.15);
    if (i == 3) return vec4(0.30, 0.20, 2.35, 9.0);
    if (i == 4) return vec4(0.16, -0.55, 9.0, 9.0);
    if (i == 5) return vec4(0.38, -1.00, 9.0, 9.0);
    if (i == 6) return vec4(0.18, 0.30, 9.0, 0.50);
    if (i == 7) return vec4(0.28, -0.70, 9.0, 9.0);
    if (i == 8) return vec4(0.10, 0.65, 1.90, 9.0);
    if (i == 9) return vec4(0.22, -0.20, 9.0, 1.80);
    if (i == 10) return vec4(0.26, 0.05, 0.80, 9.0);
    return vec4(0.12, 0.35, 9.0, 1.40);
}

// The distance to a pad's edge, less than 0 inside: round, a little wavy, with a slit to its middle and, where it
// is worn, a ragged piece out of its rim.
float padEdge(vec2 d, float r, float slit, float turn, float worn, float ang) {
    float l = length(d);
    float rim = l - r * (1.0 + 0.012 * sin(ang * 5.0 + turn) + 0.010 * sin(ang * 3.0 - 2.0 * turn));
    if (worn < 8.0) {
        // Torn: the rim draws back between two angles, raggedly.
        float a = ang - worn;
        float torn = max(1.0 - a * a * 9.0, 0.0);
        rim += r * torn * (0.045 + 0.075 * noise(vec2(ang * 9.0, turn)) + 0.02 * noise(vec2(ang * 31.0, turn)));
    }
    float x = l * cos(ang);
    float y = abs(l * sin(ang));
    // The slit's lips curve, and its corners at the rim are rounded off.
    float gap = x > 0.0 ? slit * x * (0.75 + 0.5 * x / r) + 0.004 + 0.10 * r * smoothstep(0.84, 1.04, x / r) - y : -l;
    return max(rim, gap);
}

// The angle of d from the slit, from -pi to pi: 0 is the slit.
float padAngle(vec2 d, float turn) {
    float c = cos(turn);
    float s = sin(turn);
    return atan(-s * d.x + c * d.y, c * d.x + s * d.y + 0.000001);
}

vec4 sk_main(vec2 xy) {
    vec4 under = vec4(sk_eval_content(xy));
    float down = xy.y / resolution.y;
    float home = 1.0 - wallpaper;
    if (home > 0.5 && down > 0.84 && fade >= 1.0) return vec4(under);

    // Page or text? Kolahal draws the page a step under opaque, so a pixel at full alpha is text or a picture, and
    // so is one unlike the background. open is 1 on the page and 0 there. Text stays as it is.
    float ink = length(under.rgb - vec3(bg.rgb) * under.a);
    float open = (1.0 - clamp(ink * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, under.a));
    open *= 1.0 - home * clamp(fade, 0.0, 1.0) * smoothstep(0.52, 0.84, down);
    if (open <= 0.0) return vec4(under);

    float unit = max(min(resolution.x, resolution.y * 0.62), 1.0);
    float px = 1.0 / unit;
    // Over the log the pond's lower edge is higher up, above the newest lines.
    float foot = resolution.y * (1.0 - 0.16 * home);
    vec2 q = vec2(xy.x - 0.5 * resolution.x, foot - xy.y) * px;
    float high = q.y / (foot * px);
    float t = mod(time * speed, 600.0);

    // The light: by day, and low and warm in the morning and the evening.
    float h = date.w / 3600.0;
    float day = smoothstep(5.5, 8.0, h) * (1.0 - smoothstep(17.5, 20.0, h));
    float low = 0.7 * smoothstep(5.0, 6.6, h) * (1.0 - smoothstep(6.6, 9.0, h))
        + smoothstep(16.0, 18.4, h) * (1.0 - smoothstep(18.4, 20.5, h));
    vec3 page = vec3(bg.rgb);
    vec3 blue = mix(vec3(link.rgb), vec3(0.13, 0.40, 0.45), 0.60);
    vec3 deep = dark > 0.5 ? page * 0.45 : mix(blue * 0.45, vec3(fg.rgb), 0.15);
    vec3 light = mix(mix(vec3(info.rgb), vec3(0.86, 0.93, 0.90), 0.5),
        mix(vec3(warn.rgb), vec3(1.0, 0.82, 0.62), 0.5), 0.75 * low);
    if (dark < 0.5) light = mix(light, vec3(1.0, 0.99, 0.95), 0.72);

    // The pads and their shadows, from the lowest to the highest. pads is what they show, multiplied by how much
    // they cover.
    vec4 pads = vec4(0.0);
    float shaded = 0.0;
    if (q.y < 0.70) {
        vec3 leaf = mix(vec3(good.rgb), vec3(0.20, 0.42, 0.27), 0.60);
        leaf = mix(page, leaf, dark > 0.5 ? mix(0.36, 0.60, day) : mix(0.62, 0.56, day));
        float wide = 0.5 * resolution.x * px;
        for (int i = 0; i < 12; i++) {
            if (i > 5 && wide < 0.56) break;
            vec4 at = padAt(i);
            float n = float(i);
            float r = at.z;
            vec2 d = q - at.xy - 0.006 * vec2(sin(t * TURN * 16.0 + n * 1.9), cos(t * TURN * 12.0 + n * 2.7));
            if (dot(d, d) > (r + 0.13) * (r + 0.13)) continue;
            float thrown = 1.0 - smoothstep(-0.035, 0.045, length(d - SHADOW * 0.8) - r);
            shaded = max(shaded, thrown);
            // A higher pad's shadow on the ones below it, close to it.
            pads.rgb = mix(pads.rgb, deep * pads.a, 0.45 * (1.0 - smoothstep(-0.02, 0.018, length(d - SHADOW * 0.2) - r)));
            if (dot(d, d) > r * r * 1.10) continue;

            vec4 look = padLook(i);
            float turn = at.w + 0.05 * sin(t * TURN * 10.0 + n);
            float ang = padAngle(d, turn);
            float e = padEdge(d, r, look.x, turn, look.w, ang);
            float flap = 1.0;
            float crease = 9.0;
            if (look.z < 8.0) {
                // The folded rim: beyond a straight crease the pad is gone, and its mirror image lies on this side.
                vec2 dir = vec2(cos(look.z), sin(look.z));
                crease = 0.74 * r - dot(d, dir) + 0.05 * r * sin(dot(d, vec2(-dir.y, dir.x)) / r * 2.2);
                vec2 back = d + 2.0 * crease * dir;
                flap = length(back) - r * (1.0 + 0.015 * sin(7.0 * dot(back, vec2(-dir.y, dir.x)) / r));
                e = max(e, -crease);
            }
            float cover = 1.0 - smoothstep(-px, px, e);
            if (cover <= 0.0) continue;

            float l = length(d) / r;
            float toLight = dot(d / r, LIT);
            float tone = look.y;
            vec3 color = tone < 0.0 ? mix(leaf, mix(page, vec3(0.58, 0.29, 0.22), 0.66), -0.72 * tone)
                : mix(leaf, mix(page, vec3(0.50, 0.55, 0.24), 0.60), 0.55 * tone);
            float mottle = noise(d * 26.0 + n * 7.0);
            color *= 0.90 + 0.14 * toLight + 0.12 * (mottle - 0.5);
            // It dips toward the middle, and swells between its veins.
            color = mix(color, deep, 0.24 * (1.0 - smoothstep(0.0, 0.55, l)));
            float space = i == 0 ? 0.3696 : (i == 5 ? 0.6981 : 0.4833);
            float a = abs(fract(ang / space) - 0.5) * space;
            color *= 1.0 + 0.10 * (0.25 - a / space) * smoothstep(0.1, 0.5, l);
            // The veins run from the middle, and each forks before the rim.
            float fork = max(l - 0.52, 0.0) * 0.30;
            float vein = abs(a - fork) * l * r;
            float line = (1.0 - smoothstep(0.0, 0.0026 + px, vein)) * smoothstep(0.04, 0.2, l) * (1.0 - smoothstep(0.55, 0.97, l));
            color = mix(color, light, 0.17 * line);
            // An old rim is brown, and a worn one too. The raised edge takes the light on its side.
            float brown = smoothstep(-0.10 * r, 0.0, e) * smoothstep(0.35, 0.75, mottle + 0.35 * max(tone, 0.0));
            color = mix(color, mix(page, vec3(0.48, 0.34, 0.20), 0.6), (look.w < 8.0 ? 0.55 : 0.30) * brown);
            color = mix(color, light, 0.26 * smoothstep(-0.010, 0.0, e) * smoothstep(-0.1, 0.9, toLight));
            color = mix(color, deep, 0.25 * smoothstep(-0.014, 0.0, e) * smoothstep(0.1, 0.9, -toLight));
            if (crease < 8.0) {
                // The flap's shadow, then its paler underside, lightest along the crease.
                color = mix(color, deep, 0.40 * (1.0 - smoothstep(-0.004, 0.022, flap)));
                vec3 belly = mix(leaf, mix(page, vec3(0.62, 0.56, 0.42), 0.66), 0.62);
                belly = mix(belly, light, 0.22 * (1.0 - smoothstep(0.0, 0.10 * r, crease)));
                belly = mix(belly, deep, 0.12 * smoothstep(0.10 * r, 0.40 * r, crease));
                color = mix(color, belly, 1.0 - smoothstep(-px, px, flap));
            }
            pads = vec4(color * cover, cover) + pads * (1.0 - cover);
        }

        // A closed lotus bud between the pads, its tip toward the light.
        vec2 d = q - vec2(0.196, 0.115);
        if (abs(d.x + 0.03) < 0.14 && abs(d.y - 0.05) < 0.17) {
            vec2 dir = vec2(-0.422, 0.906);
            for (int i = 0; i < 2; i++) {
                vec2 o = i == 0 ? d - SHADOW * 0.45 : d;
                float s = dot(o, dir) / 0.150;
                float y = dot(o, vec2(-dir.y, dir.x));
                float in1 = clamp(s, 0.0, 1.0);
                float w = 0.092 * sqrt(in1) * pow(1.0 - in1, 0.82);
                float e = max(abs(y) - w, max(-s, s - 1.0) * 0.150);
                if (i == 0) {
                    float thrown = 1.0 - smoothstep(-0.016, 0.016, e);
                    pads.rgb = mix(pads.rgb, deep * pads.a, 0.5 * thrown);
                    shaded = max(shaded, 0.7 * thrown);
                    continue;
                }
                float cover = 1.0 - smoothstep(-px, px, e * 0.85);
                if (cover <= 0.0) continue;
                float across = clamp(y / max(w, 0.001), -1.0, 1.0);
                float dim1 = dark > 0.5 ? mix(0.42, 0.74, day) : 1.0;
                vec3 pink = mix(vec3(0.95, 0.80, 0.80), vec3(0.86, 0.40, 0.50), smoothstep(0.15, 1.0, s));
                pink = mix(page, pink, dim1);
                vec3 color = pink;
                // Three petals: one in front, whose edges meet at the tip, and one behind it at each side.
                float front = abs(across + 0.10) - 0.62 * sqrt(max(1.0 - s * s, 0.0));
                color *= front > 0.0 ? 0.84 : 1.0;
                color = mix(color, deep, 0.28 * smoothstep(0.0, 0.03, front) * (1.0 - smoothstep(0.03, 0.30, front)));
                color = mix(color, light, 0.35 * (1.0 - smoothstep(0.0, 0.10, abs(front + 0.06))));
                // Fine lines along it, and a round body.
                color *= 1.0 + 0.035 * cos(across * 24.0);
                color = mix(color, deep, 0.36 * across * across * across * across);
                color *= 1.0 + 0.12 * across;
                // The green leaves at its foot.
                float cup = s - 0.20 - 0.13 * abs(cos(across * 2.6));
                color = mix(color, leaf * (1.0 + 0.15 * across), 1.0 - smoothstep(-0.02, 0.02, cup));
                pads = vec4(color * cover, cover) + pads * (1.0 - cover);
            }
        }
    }

    vec3 color = vec3(0.0);
    if (pads.a < 0.999) {
        // The water: one graded color, with light falling in from the upper left and slow clouds in it.
        vec3 water = dark > 0.5 ? mix(page * 0.85, blue, mix(0.09, 0.24, day)) : mix(page, blue, mix(0.34, 0.20, day));
        vec2 off = q - vec2(-0.38, 0.92);
        float fall = exp(-1.3 * dot(off, off));
        vec2 slow = 0.25 * vec2(cos(t * TURN), sin(t * TURN));
        float murk = 0.62 * noise(q * vec2(2.1, 2.6) + 3.0 + slow) + 0.38 * noise(q * vec2(4.9, 5.7) + 19.0 - 2.0 * slow);
        water = mix(water, deep, 0.20 * (1.0 - smoothstep(0.0, 0.55, high)) + 0.13 * smoothstep(0.72, 1.0, high));
        water = mix(water, light, fall * mix(0.05, 0.13, max(day, 0.7 * low)) * (dark > 0.5 ? 1.0 : 2.6));
        water *= 1.0 + 0.10 * (murk - 0.5);
        float rays = mix(0.12, 1.0, max(day, 0.6 * low)) * (0.12 + 0.88 * fall) * smoothstep(0.22, 0.70, murk);
        if (rays > 0.01) {
            water = mix(water, light, web(q + 0.14 * murk, t) * rays * (dark > 0.5 ? 0.13 : 0.42));
        }
        float sun = mix(0.62, 1.0, day);
        color = mix(water, deep, sun * (dark > 0.5 ? 0.50 : 0.27) * shaded);

        // The fish, the highest swimmer last, so each throws its shadow on the ones below it.
        float glow = dark > 0.5 ? mix(0.66, 0.92, day) : 1.0;
        vec3 white = mix(vec3(0.95, 0.92, 0.86), dark > 0.5 ? vec3(fg.rgb) : page, 0.22);
        white = mix(white, white * mix(vec3(1.0), light, 0.5), low) * glow;
        vec3 red = mix(vec3(0.88, 0.29, 0.13), mix(vec3(error.rgb), vec3(warn.rgb), 0.4), 0.18) * glow;
        float shine = mix(0.55, 1.0, max(day, low));
        // The fins are clear: paler than dark water, and a little darker than pale water.
        vec3 film = dark > 0.5 ? mix(mix(white, deep, 0.10), light, 0.18 * shine) : mix(white, blue * 0.75, mix(0.62, 0.46, day));
        for (int n = 0; n < 3; n++) {
            int i = 2 - n;
            Loop o = loopOf(i);
            float a = i == 2 ? -1.5708 - t * TURN * 11.0 : t * TURN * 11.0 + 0.55 + 3.14159 * float(i);
            vec2 turn = vec2(cos(a), sin(a));
            vec2 twice = vec2(turn.x * turn.x - turn.y * turn.y, 2.0 * turn.x * turn.y);
            Fish f;
            f.m = o.c + o.r * turn + o.w * twice.yx;
            f.size = i == 0 ? 0.345 : (i == 1 ? 0.37 : 0.32);
            float sunk = depthOf(i, f.m.y);
            if (sunk >= 0.999) continue;
            vec2 v = o.way * (o.r * vec2(-turn.y, turn.x) + 2.0 * o.w * vec2(twice.x, -twice.y));
            float pace = max(length(v), 0.02);
            f.t = v / pace;
            vec2 near1 = q - f.m + 0.22 * f.size * f.t;
            float reach = 0.82 * f.size + 0.08;
            if (dot(near1, near1) > reach * reach) continue;
            vec2 w = -o.r * turn - 4.0 * o.w * twice.yx;
            f.k = (v.x * w.y - v.y * w.x) / (pace * pace * pace);
            if (abs(f.k) < 0.02) f.k = 0.02;
            // What the arc misses: a cubic through the loop's points at the nose and at the tail.
            vec2 head = arcSpace(along(o, a + o.way * 0.45 * f.size / pace), f.m, f.t, f.k);
            vec2 end = arcSpace(along(o, a - o.way * 0.80 * f.size / pace), f.m, f.t, f.k);
            float s1 = max(head.x, 0.2 * f.size);
            float s2 = min(end.x, -0.4 * f.size);
            float r1 = head.y / (s1 * s1);
            float r2 = end.y / (s2 * s2);
            f.b = (r1 - r2) / (s1 - s2);
            f.a = r1 - f.b * s1;
            f.beat = t * TURN * 182.0 + float(i) * 2.1;

            float dim1;
            // A deep fish is smaller and softer, and closer to the bottom, so its shadow is nearer and fainter.
            float small = 1.0 / (1.0 - 0.16 * sunk);
            dim1 = fishShadow(fishSpace(f.m + (q - SHADOW * (1.0 - 0.6 * sunk) - f.m) * small * (1.0 + 0.1 * sunk), f));
            dim1 *= (1.0 - 0.45 * home) * (1.0 - sunk) * (1.0 - sunk);
            color = mix(color, deep, sun * (dark > 0.5 ? 0.58 : 0.32) * dim1 * (1.0 - 0.6 * shaded));
            vec4 fish = drawFish(fishSpace(f.m + (q - f.m) * small, f), f, i, px + 0.014 * sunk, white, red, film, deep, light, shine);
            if (fish.a > 0.0) {
                // The deeper a fish swims, the more of the water's color it takes. Over the log it takes most.
                float clear = (i == 0 ? 0.95 : (i == 1 ? 0.92 : 0.87)) * mix(1.0, dark > 0.5 ? 0.30 : 0.42, home);
                clear *= 1.0 - sunk;
                vec3 seen = mix(fish.rgb * (1.0 - 0.38 * shaded), deep * fish.a, 0.35 * sunk);
                color = mix(color, color * (1.0 - fish.a) + seen, clear);
            }
        }
    }
    color = color * (1.0 - pads.a) + pads.rgb;

    // Over the log a light page stays light under dark text, and a dark one dark under light text.
    color = mix(color, page, home * (dark > 0.5 ? 0.30 : 0.38));
    // Less than a step of noise, so the slow shades have no bands.
    color = clamp(color + (hash2(xy) - 0.5) / 255.0, 0.0, 1.0);
    return vec4(vec4(mix(under.rgb, color, open), mix(under.a, 1.0, open)));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"dunes": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Dunes
// @description A long dune crest after woodblock prints, with ranges of dunes and far mesas behind it and a caravan that climbs it once an hour. It follows the hour
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.16.0
// @tags scene, nature
// @suits dark good, light good, wallpaper poor
// @param camels 0..7 = 5 Camels in the caravan
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
//
// Flat shapes with one soft gradient each. Every dune has a long side against the wind and a short one
// behind it; one is in the light and the other in the shade, and they change places as the sun or the moon
// crosses the sky. The scene is measured by the screen's height, so a wider screen shows more of the
// desert. Over the log it gives way to the page lower down, where the newest lines are, as much as 'fade' says.
//
// It stands still: it has no 'time', so it is drawn again once a minute, for the date, and when something it
// shows changes. The caravan's place is the minute of the hour.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform vec4 date;
uniform float dark;
uniform float wallpaper;
uniform float camels;
uniform float fade;
// The arrangement of the dunes: 0 on home and as the live wallpaper, another number in a picture.
uniform float seed;
uniform vec4 bg;
uniform vec4 fg;
uniform vec4 dim;

// Where the plain begins, as a part of the height.
const float PLAIN = 0.392;

// The top of the long dune: across from the middle, in heights, and down from the top.
const vec2 PEAK = vec2(0.075, 0.318);

// A number from 0 to 1 that looks random for each n or p (Dave Hoskins' hashes without sine).
float hash(float n) {
    float p = fract(n * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

float hash2(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Smooth noise along a line, 0 to 1.
float noise1(float x) {
    float at = floor(x);
    float f = fract(x);
    return mix(hash(at), hash(at + 1.0), f * f * (3.0 - 2.0 * f));
}

// How much of morning, day, evening and night there is at hour h.
vec4 hours(float h) {
    float morning = smoothstep(5.0, 6.3, h) * (1.0 - smoothstep(9.3, 10.7, h));
    float day = smoothstep(9.3, 10.7, h) * (1.0 - smoothstep(16.2, 17.3, h));
    float evening = smoothstep(16.2, 17.3, h) * (1.0 - smoothstep(18.9, 20.0, h));
    vec4 w = vec4(morning, day, evening, 0.0);
    w.w = 1.0 - w.x - w.y - w.z;
    return w;
}

// The hour's color, from those of morning, day, evening and night. For most of the day one of the four counts
// alone: then it is that one, and nothing is multiplied for the pixel.
vec3 pick(vec4 w, vec3 a, vec3 b, vec3 c, vec3 d) {
    if (w.y >= 1.0) return b;
    if (w.w >= 1.0) return d;
    if (w.x >= 1.0) return a;
    if (w.z >= 1.0) return c;
    return a * w.x + b * w.y + c * w.z + d * w.w;
}

// The page is this shader's where it is the background, and the theme's own lower down, where the log ends,
// as much as fade says. As a live wallpaper, with no log over it, it is this shader's all the way down.
float ground(float y) {
    return clamp(fade, 0.0, 1.0) * (y < 0.64 ? 0.80 * clamp((y - 0.42) / 0.22, 0.0, 1.0) : 0.80 + 0.20 * clamp((y - 0.64) / 0.20, 0.0, 1.0));
}

// A dune's outline from its foot against the wind (0) over its top (at) to its foot behind it (1), 0 to 1:
// long and round on the way up, short and hollow on the way down.
float profile(float t, float at) {
    float a = t / at;
    float b = (t - at) / (1.0 - at);
    return t < at ? mix(a * a * (3.0 - 2.0 * a), a, 0.25) : (1.0 - b) * (1.0 - b);
}

// The way up a dune against the wind, from its foot (0) to its top (1): long and round.
float climb(float a) {
    return mix(a * a * (3.0 - 2.0 * a), a, 0.25);
}

// How near p is to the line from a to b.
float stroke(vec2 p, vec2 a, vec2 b) {
    vec2 ab = b - a;
    return length(p - a - ab * clamp(dot(p - a, ab) / dot(ab, ab), 0.0, 1.0));
}

// The line from a dune's top towards the viewer, which parts its two sides: how far it has swung at depth v,
// whose square root is root. n is the line's number.
float swing(float v, float root, float n) {
    float turn = 6.2832 * hash(n + 5.0);
    return sin(root * (3.2 + 2.0 * hash(n + 2.0)) + turn) * (0.35 + v) - sin(turn) * 0.35;
}

// Where a dune's top is between its two hollows (0 to 1), for dune number id of a row.
float topAt(float id, float salt) {
    return 0.52 + 0.22 * hash(id * 7.0 + salt);
}

// Where the top line of a row of dunes is at x = qx. base is the row's top line and tall its height, in parts of the
// screen's height; width is one dune's. Returns the line, the dune's number, where this place is between the
// dune's two hollows (0 to 1) and where the dune's top is.
vec4 rowTop(float qx, float n, float base, float tall, float width) {
    float salt = n * 17.0 + seed;
    float x = qx / width + 3.93 * n + 40.0;
    float id = floor(x);
    float t = x - id;
    float at = topAt(id, salt);
    float high = (0.45 + 0.55 * hash(id * 3.0 + salt + 11.0)) * profile(t, at);
    return vec4(base - tall * high - 0.35 * tall * (noise1(x * 0.37 + n) - 0.5), id, t, at);
}

// The sand of a row of dunes whose top line is top ([rowTop]). reach is how far down the row goes before it has
// faded into the haze; near is how much of the near colors it has, and ripples how clear the lines in its sand
// are. from is where the light is (1 from the right, -1 from the left).
vec3 rowSand(vec3 color, vec2 q, float y, vec4 top, float n, float width, float reach, float near,
    float ripples, float from, float px, vec3 lit, vec3 shade, vec3 haze, vec4 warm, vec4 under) {
    float topLine = top.x;
    float cover = clamp((y - topLine) / px + 0.5, 0.0, 1.0);
    if (cover > 0.0) {
        float salt = n * 17.0 + seed;
        float id = top.y;
        float t = top.z;
        float at = top.w;
        float v = (y - topLine) / reach;
        float root = sqrt(max(v, 0.0));
        // The crest's line swings as it comes towards the viewer, and so do the lines in the two hollows.
        float crest = at + (0.10 + 0.12 * near) * swing(v, root, id + n * 31.0);
        float left = 0.12 * swing(v, root, id + n * 31.0 + 0.5);
        float right = 1.0 + 0.12 * swing(v, root, id + 1.0 + n * 31.0 + 0.5);
        // Which side this is, and how far from its hollow (0) towards its crest (1). Past a hollow's line the
        // place belongs to the next dune's side.
        float lee, toCrest;
        if (t < left) {
            float before = topAt(id - 1.0, salt) + (0.10 + 0.12 * near) * swing(v, root, id - 1.0 + n * 31.0) - 1.0;
            lee = 1.0;
            toCrest = (left - t) / max(left - before, 0.001);
        } else if (t < crest) {
            lee = 0.0;
            toCrest = (t - left) / max(crest - left, 0.001);
        } else if (t < right) {
            lee = 1.0;
            toCrest = (right - t) / max(right - crest, 0.001);
        } else {
            float after = 1.0 + topAt(id + 1.0, salt) + (0.10 + 0.12 * near) * swing(v, root, id + 1.0 + n * 31.0);
            lee = 0.0;
            toCrest = (t - right) / max(after - right, 0.001);
        }
        toCrest = clamp(toCrest, 0.0, 1.0);
        // Each side is at its own color at the crest; the two meet in the hollow and grow alike down the dune.
        float apart = toCrest * toCrest * (1.0 - smoothstep(0.30, 0.95, v));
        float bright = 0.5 + mix(-0.5, 0.5, lee) * from * (0.22 + 0.78 * apart) * (lee > 0.5 ? smoothstep(0.0, 0.05, toCrest) : 1.0);
        // The edge of the crest's line, one pixel soft.
        float edge = abs(t - crest) * width / px;
        if (edge < 1.5) bright = mix(0.5 + 0.5 * from * (t < crest ? -1.0 : 1.0), bright, 0.5 + edge / 3.0);
        if (ripples > 0.0 && v > 0.03 && v < 0.95) {
            // Lines across the wind on the side against it, near each other far off and wider apart nearby.
            float rows = 40.0 * sqrt(v + 0.02) + 1.1 * sin(q.x * 21.0 + 6.0 * v) + 0.5 * sin(q.x * 53.0 - 9.0 * v);
            float line = 0.4 - smoothstep(0.0, 0.20, abs(fract(rows) - 0.35)) + 0.6 * smoothstep(0.0, 0.30, abs(fract(rows + 0.32) - 0.35));
            float where = smoothstep(-0.6, 0.8, sin(q.x * 11.0 + 2.2 * sin(v * 9.0 + q.x * 6.0)));
            bright += line * where * ripples * smoothstep(0.03, 0.14, v) * (1.0 - smoothstep(0.55, 0.95, v)) * (1.0 - 0.8 * lee);
        }
        vec3 sand = mix(mix(shade, lit, clamp(bright, 0.0, 1.15)), haze, mix(0.60, 0.34, near) * smoothstep(0.0, 1.0, v) + 0.22 * (1.0 - near));
        // A far row runs out into what is behind it. The nearest one ends in the ground's own color (under).
        float gone = smoothstep(0.60, 1.0, v);
        sand = mix(mix(sand, warm.rgb, 0.35 * warm.a * (1.0 - near)), under.rgb, under.a * gone);
        color = mix(color, sand, cover * (1.0 - gone * (1.0 - under.a)));
    }
    return color;
}

// One row of dunes far off, between y = base - tall and base + reach.
vec3 row(vec3 color, vec2 q, float y, float n, float base, float tall, float width, float reach, float near,
    float from, float px, vec3 lit, vec3 shade, vec3 haze, vec4 warm) {
    if (y > base - tall - 0.02 && y < base + reach) {
        color = rowSand(color, q, y, rowTop(q.x, n, base, tall, width), n, width, reach, near, 0.0, from, px, lit, shade, haze, warm, vec4(0.0));
    }
    return color;
}

// Mist in a long bar around y = at, from one x to another, with soft ends: where it is, from 0 to 1.
float mist(vec2 q, float at, float thick, float from, float to) {
    float dy = (q.y - at) / thick;
    float sum = 0.0;
    if (abs(dy) < 1.6) {
        float ends = min(q.x - from, to - q.x) / (thick * 6.0);
        sum = exp(-dy * dy * 3.5) * smoothstep(0.0, 1.0, ends - dy * dy);
    }
    return sum;
}

// How much c, a pixel of what is drawn on the page, belongs to a picture rather than to text: 0 on the way
// from the page to the text's color or the dim text's, 1 away from both.
float picture(vec3 c, vec3 page, vec3 ink, vec3 faint) {
    vec3 o = c - page;
    vec3 a = ink - page;
    vec3 b = faint - page;
    float off = min(length(o - a * clamp(dot(o, a) / max(dot(a, a), 0.0001), 0.0, 1.0)),
                    length(o - b * clamp(dot(o, b) / max(dot(b, b), 0.0001), 0.0, 1.0)));
    return smoothstep(0.015, 0.045, off);
}

// The scene at xy, without what is over it. It reads neither content nor a touch, so Kolahal can keep it as a
// picture and work it out again only when something it shows changes.
vec4 scene(vec2 xy) {
    // The wallpaper shows less of the scene's height, so less of its flat foot.
    vec2 res = vec2(resolution.x, resolution.y / mix(1.0, 0.78, wallpaper));
    float y = xy.y / res.y;
    float h = date.w / 3600.0;
    vec4 w = hours(h);

    // The scene is measured in heights from the middle of the screen, so a wider screen shows more of it.
    float small = min(res.x, res.y);
    float wide = res.x / res.y;
    vec2 q = vec2((xy.x - 0.5 * res.x) / res.y, y);
    float px = 1.0 / res.y;

    // The sun by day and the moon by night, each on its own arc, from left to right.
    bool moon = h < 5.5 || h > 19.5;
    float arc = moon ? (h > 12.0 ? h - 19.5 : h + 4.5) / 10.0 : (h - 5.5) / 14.0;
    float up = sin(3.1416 * clamp(arc, 0.0, 1.0));
    float low = moon ? 0.0 : 1.0 - smoothstep(0.25, 0.75, up);
    float r = 0.021 * mix(1.0, 1.28, low) * mix(1.0, 1.25, smoothstep(0.6, 1.6, wide));
    float span = min(0.36 * wide, 0.46);
    vec2 sunAt = vec2(mix(-span, span, arc), mix(0.365, 0.13, pow(max(up, 0.0), 0.8)));
    float there = smoothstep(0.0, 0.10, up);
    vec2 off = q - sunAt;
    float far = length(off);
    float halo = max(0.0, 1.0 - far / (4.5 * r));
    float shine = 0.0;
    if (y < 0.56) {
        float around = exp(-(off.x * off.x / 6.76 + off.y * off.y) / 0.0110);
        float peak = moon ? 0.16 : mix(0.40, 0.62, low);
        shine = clamp((peak * around + 0.35 * halo * halo * (moon ? 0.6 : 1.0)) * there * mix(1.0, 0.45, dark), 0.0, 1.0);
    }

    // The scene is worked out from the front: what a nearer dune hides is not drawn. First the nearest range's
    // top line, then the long dune's outline. It climbs from the left to its top and falls away behind it.
    // Where the page doesn't fade all the way, the range's own ground goes on to the foot.
    bool nearHere = y > 0.422 && (y < 0.832 || fade < 1.0);
    vec4 nearTop = vec4(0.0);
    bool behind = false;
    if (nearHere) {
        nearTop = rowTop(q.x, 2.0, 0.532, 0.090, 0.740);
        behind = (y - nearTop.x) / px + 0.5 >= 1.0;
    }
    float dx = q.x - PEAK.x;
    float side = dx < 0.0 ? dx / 0.62 : dx / 0.33;
    float outline = PEAK.y + (dx < 0.0 ? 0.150 * (1.0 - climb(1.0 + max(side, -1.0))) : 0.132 * (1.0 - (1.0 - min(side, 1.0)) * (1.0 - min(side, 1.0))));
    float cover = clamp((y - outline) * res.y + 0.5, 0.0, 1.0);
    float shown = cover * (1.0 - smoothstep(0.78, 1.0, abs(side)));
    // Open: neither of the two hides this place, so the sky or the far dunes show here.
    bool open = !behind && shown < 1.0;

    // The hour's colors. A dark theme's hours are all dark, so its light text is readable. A light one's night
    // is a pale, moonlit one. The sky's own colors are worked out only where the sky can show.
    vec3 sky = vec3(0.0);
    vec3 mid = vec3(0.0);
    vec3 horizonSky = vec3(0.0);
    vec3 haze, litFar, litNear, shadeFar, shadeNear;
    bool skyHere = open && y < PLAIN + 0.004;
    if (dark > 0.5) {
        if (skyHere) {
            sky = pick(w, vec3(0.102, 0.141, 0.220), vec3(0.086, 0.137, 0.180), vec3(0.098, 0.102, 0.188), vec3(0.039, 0.063, 0.137));
            mid = pick(w, vec3(0.173, 0.173, 0.247), vec3(0.129, 0.188, 0.220), vec3(0.200, 0.149, 0.227), vec3(0.086, 0.122, 0.227));
            horizonSky = pick(w, vec3(0.294, 0.224, 0.239), vec3(0.192, 0.227, 0.235), vec3(0.318, 0.200, 0.200), vec3(0.180, 0.231, 0.373));
        }
        haze = pick(w, vec3(0.251, 0.227, 0.251), vec3(0.204, 0.231, 0.235), vec3(0.290, 0.188, 0.204), vec3(0.220, 0.271, 0.404));
        litFar = pick(w, vec3(0.294, 0.251, 0.251), vec3(0.271, 0.255, 0.220), vec3(0.345, 0.220, 0.192), vec3(0.259, 0.318, 0.475));
        litNear = pick(w, vec3(0.310, 0.243, 0.220), vec3(0.286, 0.247, 0.204), vec3(0.361, 0.220, 0.169), vec3(0.235, 0.298, 0.455));
        shadeFar = pick(w, vec3(0.165, 0.161, 0.212), vec3(0.145, 0.173, 0.184), vec3(0.188, 0.133, 0.180), vec3(0.102, 0.141, 0.251));
        shadeNear = pick(w, vec3(0.090, 0.094, 0.141), vec3(0.075, 0.098, 0.110), vec3(0.106, 0.075, 0.122), vec3(0.047, 0.071, 0.141));
    } else {
        if (skyHere) {
            sky = pick(w, vec3(0.722, 0.792, 0.871), vec3(0.596, 0.761, 0.847), vec3(0.557, 0.545, 0.718), vec3(0.651, 0.706, 0.796));
            mid = pick(w, vec3(0.906, 0.843, 0.859), vec3(0.773, 0.867, 0.882), vec3(0.863, 0.620, 0.627), vec3(0.776, 0.780, 0.839));
            horizonSky = pick(w, vec3(0.980, 0.851, 0.737), vec3(0.945, 0.925, 0.835), vec3(0.984, 0.757, 0.522), vec3(0.886, 0.851, 0.847));
        }
        haze = pick(w, vec3(0.980, 0.894, 0.827), vec3(0.965, 0.933, 0.851), vec3(0.965, 0.792, 0.675), vec3(0.894, 0.863, 0.855));
        litFar = pick(w, vec3(0.969, 0.847, 0.737), vec3(0.953, 0.886, 0.757), vec3(0.957, 0.729, 0.557), vec3(0.863, 0.824, 0.804));
        litNear = pick(w, vec3(0.957, 0.780, 0.596), vec3(0.933, 0.820, 0.604), vec3(0.922, 0.604, 0.396), vec3(0.827, 0.765, 0.722));
        shadeFar = pick(w, vec3(0.808, 0.741, 0.773), vec3(0.855, 0.769, 0.659), vec3(0.745, 0.573, 0.612), vec3(0.682, 0.690, 0.757));
        shadeNear = pick(w, vec3(0.612, 0.557, 0.655), vec3(0.757, 0.612, 0.478), vec3(0.573, 0.475, 0.612), vec3(0.510, 0.533, 0.639));
    }
    vec3 glow = pick(w, vec3(1.000, 0.871, 0.682), vec3(1.000, 0.957, 0.816), vec3(1.000, 0.741, 0.463), vec3(0.616, 0.706, 0.847));
    vec3 disc = vec3(0.0);
    if (!behind) disc = pick(w, vec3(1.000, 0.949, 0.847), vec3(1.000, 0.992, 0.949), vec3(1.000, 0.890, 0.722), vec3(0.910, 0.925, 0.957));

    // The light comes from the sun's or the moon's side: 1 from the right of a place, -1 from the left.
    float moonlight = moon ? 0.75 : 1.0;
    float from = (sunAt.x - q.x) / (abs(sunAt.x - q.x) + 0.06) * there * moonlight;
    vec4 warm = vec4(glow, shine);
    vec3 ground1 = mix(haze, mix(shadeNear, litNear, 0.6), clamp((y - PLAIN) / 0.22, 0.0, 1.0) * 0.55);
    vec3 color = haze;

    if (open) {
        // The sky: three colors from the top to the plain, and a deeper band along the very top, as prints have.
        float s = y / PLAIN;
        if (y < PLAIN + 0.002) {
            color = s < 0.55 ? mix(sky, mid, s / 0.55) : mix(mid, horizonSky, clamp((s - 0.55) / 0.45, 0.0, 1.0));
            color = mix(color, sky * mix(0.84, 0.66, dark), 0.42 * (1.0 - smoothstep(0.0, 0.16, y)) * (1.0 - smoothstep(0.0, 0.16, y)));
        }
        if (y < 0.56) color = mix(color, glow, shine);
        if (moon && dark > 0.5 && y < PLAIN) {
            // Small stars, fewer near the moon and the horizon.
            vec2 cellAt = xy / (small * 0.052);
            vec2 id = floor(cellAt);
            float bright = hash2(id);
            vec2 star = fract(cellAt) - (0.2 + 0.6 * vec2(hash2(id + 7.1), hash2(id + 3.7)));
            float dot1 = 1.0 - smoothstep(0.012, 0.036 + 0.02 * bright, length(star));
            color += disc * dot1 * step(0.62, bright) * 0.45 * (1.0 - smoothstep(0.5, 1.0, y / PLAIN)) * (1.0 - halo);
        }
        float face = clamp((r - far) * res.y + 0.5, 0.0, 1.0) * there;
        // The moon is a sickle: a part of its disc is the sky's.
        if (moon) face *= 1.0 - clamp((r * 0.92 - length(off - vec2(r * 0.42, -r * 0.16))) * res.y + 0.5, 0.0, 1.0);
        color = mix(color, disc, face * mix(1.0, moon ? 0.86 : 0.66, dark));

        // Far off, mesas: flat-topped rock, pale, that only a wide screen has room for.
        if (y > 0.300 && y < PLAIN + 0.004) {
            float top = PLAIN;
            // Each: where it is, float its width at the top, how high.
            vec3 rock1 = vec3(-0.640, 0.105, 0.052);
            vec3 rock2 = vec3(-0.418, 0.020, 0.064);
            vec3 rock3 = vec3(0.705, 0.070, 0.040);
            vec3 rock4 = vec3(1.020, 0.150, 0.058);
            for (int i = 0; i < 4; i++) {
                vec3 rock = i == 0 ? rock1 : i == 1 ? rock2 : i == 2 ? rock3 : rock4;
                float d = abs(q.x - rock.x) - rock.y;
                // A wall that leans a little, with an uneven top, and a slope of fallen rock at its foot.
                float wall = 1.0 - smoothstep(0.0, 0.10, d / rock.z);
                float foot = 1.0 - clamp(d / (rock.z * 2.4), 0.0, 1.0);
                float high = rock.z * max(wall * (0.94 + 0.06 * noise1(q.x * 34.0 + rock.x * 9.0)), 0.36 * foot * foot);
                top = min(top, PLAIN - high);
            }
            float rockHere = clamp((y - top) * res.y + 0.5, 0.0, 1.0);
            if (rockHere > 0.0) {
                float deep = clamp((y - top) / 0.06, 0.0, 1.0);
                vec3 stone = mix(mix(horizonSky, shadeFar, 0.80), haze, 0.12 + 0.62 * deep);
                color = mix(color, mix(stone, glow, shine * 0.5), rockHere);
            }
        }

        // The plain.
        if (y > PLAIN - 0.004) color = mix(color, ground1, clamp((y - PLAIN) * res.y + 0.5, 0.0, 1.0));

        // Two ranges of dunes far off, each with bars of mist before it.
        if (y > 0.34 && y < 0.56) {
            color = row(color, q, y, 0.0, 0.401, 0.026, 0.150, 0.045, 0.12, from, px,
                mix(litFar, litNear, 0.12), mix(shadeFar, shadeNear, 0.12), haze, warm);
            float bar = mist(q, 0.4110, 0.0075, -0.56, -0.02) + mist(q, 0.4150, 0.0065, 0.18, 0.80);
            color = mix(color, mix(haze, glow, 0.25 * shine), 0.42 * clamp(bar, 0.0, 1.0));
            color = row(color, q, y, 1.0, 0.434, 0.056, 0.300, 0.110, 0.45, from, px,
                mix(litFar, litNear, 0.45), mix(shadeFar, shadeNear, 0.45), haze, warm);
            bar = mist(q, 0.4580, 0.0100, -0.06, 0.66) + mist(q, 0.4500, 0.0085, -0.98, -0.32);
            color = mix(color, mix(haze, glow, 0.25 * shine), 0.40 * clamp(bar, 0.0, 1.0));
        }

        // A caravan on its way up the long dune, against the sky: from its foot to near its top in an hour.
        float camel = 0.0062;
        if (camels > 0.5 && y < outline + 0.004 && y > outline - 0.030 && dx < 0.0) {
            float way = PEAK.x - 0.275 + fract(date.w / 3600.0) * 0.255;
            float box = (q.x - way) / camel;
            if (box < 4.0 && box > 1.2 - 5.2 * camels) {
                float n = clamp(floor(0.5 - box / 5.2), 0.0, camels - 1.0);
                float at = way - n * 5.2 * camel;
                float foot = PEAK.y + 0.150 * (1.0 - climb(1.0 + max((at - PEAK.x) / 0.62, -1.0)));
                vec2 c = vec2(q.x - at, foot - y) / (camel * (0.9 + 0.2 * hash(n + 4.0)));
                if (c.y > -0.5 && c.y < 2.4) {
                    // Each camel is in mid step, and in another one where the caravan is a minute later.
                    float gait = 0.22 * sin(way * 900.0 + n * 2.0);
                    float body = (length((c - vec2(0.0, 1.08)) / vec2(0.68, 0.36)) - 1.0) * 0.36;
                    body = min(body, (length((c - vec2(-0.04, 1.42)) / vec2(0.32, 0.28)) - 1.0) * 0.28);
                    body = min(body, stroke(c, vec2(0.50, 1.08), vec2(0.88, 1.14)) - 0.13);
                    body = min(body, stroke(c, vec2(0.88, 1.14), vec2(1.02, 1.70)) - 0.09);
                    body = min(body, stroke(c, vec2(1.02, 1.70), vec2(1.28, 1.64)) - 0.09);
                    body = min(body, stroke(c, vec2(0.44, 0.95), vec2(0.42 + gait, 0.0)) - 0.07);
                    body = min(body, stroke(c, vec2(0.36, 0.95), vec2(0.34 - gait, 0.0)) - 0.07);
                    body = min(body, stroke(c, vec2(-0.46, 0.95), vec2(-0.46 + gait, 0.0)) - 0.07);
                    body = min(body, stroke(c, vec2(-0.54, 0.95), vec2(-0.54 - gait, 0.0)) - 0.07);
                    color = mix(color, shadeNear, 0.92 * clamp(0.5 - body * camel * res.y, 0.0, 1.0));
                }
            }
        }
    }

    if (!behind) {
        // The long dune: its crest comes down from the top towards the viewer in a long bend.
        float vh = (y - PEAK.y) / 0.30;
        if (shown > 0.002) {
            // The crest: first away from the wind, then back across.
            float crest = PEAK.x - 0.20 * vh + 0.050 * sin(5.6 * sqrt(max(vh, 0.0))) * (0.3 + vh);
            float e = q.x - crest;
            float lee = smoothstep(-1.5 * px, 1.5 * px, e);
            float toSun = (sunAt.x - PEAK.x) / (abs(sunAt.x - PEAK.x) + 0.05) * there * moonlight;
            float light = clamp(0.5 + mix(-0.56, 0.56, lee) * toSun, 0.0, 1.0);
            float apart = exp(-abs(e) * mix(9.0, 4.0, clamp(vh, 0.0, 1.0))) * (1.0 - smoothstep(0.50, 1.0, vh));
            float bright = mix(0.50, light, 0.30 + 0.70 * apart);
            // Ripples against the wind: lines across it, near each other far off and wider apart nearby. Behind the
            // crest the sand has slid, and is smooth.
            float row1 = 44.0 * sqrt(vh + 0.02) + 1.1 * sin(q.x * 21.0 + 6.0 * vh) + 0.5 * sin(q.x * 53.0 - 9.0 * vh) + 4.0 * exp(-abs(e) * 16.0);
            float line = 0.4 - smoothstep(0.0, 0.20, abs(fract(row1) - 0.35)) + 0.6 * smoothstep(0.0, 0.30, abs(fract(row1 + 0.32) - 0.35));
            float where = smoothstep(-0.6, 0.8, sin(q.x * 11.0 + 2.2 * sin(vh * 9.0 + q.x * 6.0)));
            bright += line * where * 0.045 * smoothstep(0.04, 0.16, vh) * (1.0 - smoothstep(0.55, 0.95, vh)) * (1.0 - 0.8 * lee);
            vec3 sand = mix(mix(mix(shadeFar, shadeNear, 0.7), mix(litFar, litNear, 0.7), clamp(bright, 0.0, 1.15)), haze, 0.62 * smoothstep(0.0, 0.9, vh));
            color = mix(color, sand, shown);
        }
    }

    // The nearest range, before the long dune's foot. It ends in the ground's own color.
    if (nearHere) {
        color = rowSand(color, q, y, nearTop, 2.0, 0.740, 0.300, 0.90, 0.07, from, px,
            mix(litFar, litNear, 0.92), mix(shadeFar, shadeNear, 0.92), haze, warm, vec4(ground1, 1.0));
    }

    color = mix(color, vec3(bg.rgb), ground(y) * (1.0 - wallpaper));
    // Dither, so the long gradients have no bands.
    color += (hash2(xy) - 0.5) / 255.0;
    return vec4(vec3(color), 1.0);
}

vec4 sk_main(vec2 xy) {
    vec2 res = vec2(resolution.x, resolution.y / mix(1.0, 0.78, wallpaper));
    vec4 here = vec4(sk_eval_content(xy));
    float y = xy.y / res.y;
    if (y > 0.84 && wallpaper < 0.5 && fade >= 1.0) return vec4(here);

    // Not over text: a pixel that differs from the background is text or a line. Faint text over the
    // scene gets more of its own contrast, up to the full text's, as the page behind it is busier now.
    vec3 page = vec3(bg.rgb) * here.a;
    float ink = length(here.rgb - page);
    float full = length(vec3(fg.rgb) - vec3(bg.rgb));
    float gain = 1.0 + (clamp(full * 0.85 / max(ink, 0.001), 1.0, 2.1) - 1.0) * (1.0 - ground(y) * (1.0 - wallpaper));
    // A picture keeps its own colors: only text, on the way from the page to its color, gets more
    // contrast. Where the gain is 1, and on the bare page, there is nothing to check.
    if (gain > 1.0 && ink > 0.008) gain = mix(gain, 1.0, picture(here.rgb, page, vec3(fg.rgb) * here.a, vec3(dim.rgb) * here.a));
    vec3 letters = clamp(page + (here.rgb - page) * gain, 0.0, 1.0);
    // Text and pictures (icons, photos, emoji) are opaque, and Kolahal draws the page a step under
    // opaque: a pixel at full alpha is covered, whatever its color, and the scene stays behind it.
    float amount = (1.0 - clamp(ink * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, here.a));
    if (amount <= 0.0) return vec4(vec4(letters, here.a));

    vec3 color = vec3(scene(xy).rgb);
    return vec4(vec4(mix(letters, color, amount), mix(here.a, 1.0, amount)));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"lanterns": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Lanterns
// @description Paper lanterns let go into a festival night over dark water: seven for the week's unlocks, each as high as its day, today's in the accent color and still rising
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.16.0
// @tags scene, night, unlocks
// @suits dark good, light good, wallpaper poor
// @param d1 0.0..1.0 = 0.35 Six days ago @follow unlocks.d1
// @param d2 0.0..1.0 = 0.6 Five days ago @follow unlocks.d2
// @param d3 0.0..1.0 = 0.2 Four days ago @follow unlocks.d3
// @param d4 0.0..1.0 = 0.75 Three days ago @follow unlocks.d4
// @param d5 0.0..1.0 = 0.45 Two days ago @follow unlocks.d5
// @param d6 0.0..1.0 = 0.9 Yesterday @follow unlocks.d6
// @param d7 0.0..1.0 = 0.4 Today @follow unlocks.d7
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
// @animated
// @fps 10
//
// Seven sky lanterns, the oldest day on the left and today on the right, each as high as that day's
// unlocks: the week's busiest day is near the top, a day without any is low over the water. Each is a
// bag of paper lit from inside by a flame at its open foot, so it is brightest there and deeper in color
// at its top and sides, with the frame's seams showing through. Each throws its light on the air and a
// long broken streak of it on the water. Far lanterns, smaller, dimmer and softer the farther they are,
// rise slowly from the far shore, most of them along the stream that leaves the bank on the left, where
// a few people stand and watch. In a light theme the night is a pale dusk.
//
// What it costs: a pixel works out at most two of the seven, the ones on either side of it, and in the
// sky only those whose light reaches it; paper and frame only inside a lantern's own small box. The far
// lanterns are one cell of a grid, each at its own depth, the water a row of ripples. The hour's colors are
// picked at once for the plain hours. Over the log the scene gives way to the page lower down,
// where the newest lines are, as much as 'fade' says. About 0.8 of pond's time.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform float time;
uniform vec4 date;
uniform float dark;
uniform float wallpaper;
uniform float d1;
uniform float d2;
uniform float d3;
uniform float d4;
uniform float d5;
uniform float d6;
uniform float d7;
uniform float fade;
uniform vec4 bg;
uniform vec4 fg;
uniform vec4 dim;
uniform vec4 accent;

// A number from 0 to 1 that looks random for each n or p (Dave Hoskins' hashes without sine).
float hash(float n) {
    float p = fract(n * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

float hash2(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Smooth noise over the plane, 0 to 1.
float noise2(vec2 p) {
    vec2 at = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash2(at), hash2(at + vec2(1.0, 0.0)), f.x),
        mix(hash2(at + vec2(0.0, 1.0)), hash2(at + vec2(1.0, 1.0)), f.x), f.y);
}

// How much of morning, day, evening and night there is at hour h. For most of the day one of the four counts
// alone, and it is returned at once.
vec4 hours(float h) {
    if (h >= 10.7 && h <= 16.2) return vec4(0.0, 1.0, 0.0, 0.0);
    if (h >= 20.0 || h <= 5.0) return vec4(0.0, 0.0, 0.0, 1.0);
    if (h >= 6.3 && h <= 9.3) return vec4(1.0, 0.0, 0.0, 0.0);
    if (h >= 17.3 && h <= 18.9) return vec4(0.0, 0.0, 1.0, 0.0);
    float morning = smoothstep(5.0, 6.3, h) * (1.0 - smoothstep(9.3, 10.7, h));
    float day = smoothstep(9.3, 10.7, h) * (1.0 - smoothstep(16.2, 17.3, h));
    float evening = smoothstep(16.2, 17.3, h) * (1.0 - smoothstep(18.9, 20.0, h));
    vec4 w = vec4(morning, day, evening, 0.0);
    w.w = 1.0 - w.x - w.y - w.z;
    return w;
}

// The hour's color, from those of morning, day, evening and night.
vec3 pick(vec4 w, vec3 a, vec3 b, vec3 c, vec3 d) {
    if (w.w >= 1.0) return d;
    if (w.y >= 1.0) return b;
    if (w.x >= 1.0) return a;
    if (w.z >= 1.0) return c;
    return a * w.x + b * w.y + c * w.z + d * w.w;
}

// The page is this shader's where it is the background, and the theme's own lower down, where the log ends,
// as much as fade says.
float ground(float y) {
    return clamp(fade, 0.0, 1.0) * (y < 0.64 ? 0.80 * clamp((y - 0.42) / 0.22, 0.0, 1.0) : 0.80 + 0.20 * clamp((y - 0.64) / 0.20, 0.0, 1.0));
}

// The unlocks of days i and i + 1 (i from 0, the oldest, to 5).
vec2 unlocks(float i) {
    if (i < 2.5) return i < 0.5 ? vec2(d1, d2) : (i < 1.5 ? vec2(d2, d3) : vec2(d3, d4));
    return i < 3.5 ? vec2(d4, d5) : (i < 4.5 ? vec2(d5, d6) : vec2(d6, d7));
}

// Lit paper: deep where little light comes through, the lantern's own color, and nearly white by the flame.
vec3 paperColor(float l, vec3 hue) {
    vec3 deep = hue * hue * 0.48;
    vec3 pale = mix(hue, vec3(1.0, 0.97, 0.87), 0.74);
    return l < 0.55 ? mix(deep, hue, l / 0.55) : mix(hue, pale, clamp((l - 0.55) / 0.55, 0.0, 1.0));
}

// How near p is to the line from a to b.
float stroke(vec2 p, vec2 a, vec2 b) {
    vec2 ab = b - a;
    return length(p - a - ab * clamp(dot(p - a, ab) / dot(ab, ab), 0.0, 1.0));
}

// A sky lantern seen from a little below, at p in units of its size (y down, 0 at its middle): a bag of
// paper, with a round top, narrower at its open foot. Through the opening the inside shows,
// with the burning cell on its two crossed wires. px is a pixel in those units, turn how far the lantern
// has spun, heat how strong its flame is now. Returns the color and how much of the pixel it covers.
vec4 lantern(vec2 p, float px, float turn, float heat, vec3 hue, float seed) {
    const float SHOULDER = -0.38;
    const float RIM = 0.84;
    const float WIDE = 0.64;
    const float NARROW = 0.45;
    const float LIP = 0.11;
    float ax = abs(p.x);
    float t = clamp((p.y - SHOULDER) / (RIM - SHOULDER), 0.0, 1.0);
    float side = WIDE - (WIDE - NARROW) * t * (0.55 + 0.45 * t);
    float cover = clamp((side - ax) / px + 0.5, 0.0, 1.0);
    if (p.y < SHOULDER) {
        // The top: a round dome.
        vec2 k = vec2(ax / WIDE, (SHOULDER - p.y) / (SHOULDER + 1.0));
        float g = pow(k.x, 2.3) + pow(k.y, 2.3);
        cover = clamp((1.0 - pow(g, 0.4348)) * 0.62 / px + 0.5, 0.0, 1.0);
    }
    float arc = sqrt(max(0.0, 1.0 - (p.x / NARROW) * (p.x / NARROW)));
    float nearRim = RIM - LIP * arc;
    float farRim = RIM + LIP * arc;
    cover *= clamp((farRim - p.y) / px + 0.5, 0.0, 1.0);
    if (cover <= 0.0) return vec4(0.0);

    float across = clamp(p.x / side, -1.0, 1.0);
    vec3 color;
    if (p.y < nearRim) {
        // The paper, lit by the flame just above the opening, and seen at a slant at its sides.
        vec2 fd = (p - vec2(0.0, RIM - 0.20)) * vec2(1.15, 0.72);
        float l = 0.26 + 0.98 * heat * exp(-dot(fd, fd) * 1.5) + 0.10 * t;
        l *= 1.0 - 0.32 * across * across;
        l *= 0.95 + 0.09 * noise2(p * vec2(7.0, 11.0) + seed * 13.0);
        // Six seams of the frame around it, spinning slowly: the near ones darker, the far ones faint
        // through the paper.
        float seams = 0.0;
        for (int k = 0; k < 6; k++) {
            float a = turn + float(k) * 1.0472;
            float d = abs(across - sin(a)) * side;
            float line = 1.0 - smoothstep(0.016, 0.04 + px, d);
            seams = max(seams, line * (cos(a) > 0.0 ? 0.24 : 0.10));
        }
        // The paper is glued over a ring at its foot: a darker band just above the opening.
        float band = 1.0 - smoothstep(0.0, 0.06 + px, nearRim - p.y);
        l *= 1.0 - seams;
        color = paperColor(l, hue) * (1.0 - 0.28 * band);
    } else {
        // The inside, seen through the opening: the far wall, lit strongly, and the burning cell on its
        // wires.
        vec2 c = (p - vec2(0.0, RIM)) / vec2(NARROW, LIP);
        color = paperColor(1.05 + 0.15 * heat - 0.35 * length(c), hue);
        float wires = min(abs(p.y - RIM), abs(p.x) * 2.0);
        color *= 1.0 - 0.55 * (1.0 - smoothstep(0.008, 0.02 + px, wires));
        vec2 e = (p - vec2(0.0, RIM)) / vec2(0.11, 0.06);
        float cellGlow = exp(-dot(e, e) * 1.4);
        color = mix(color, vec3(1.0, 0.98, 0.92), clamp(cellGlow * (0.7 + 0.3 * heat), 0.0, 1.0));
    }
    return vec4(color, cover);
}

// The light of the far lanterns at q: their bodies and the glow around them. Each cell of a grid has at
// most one, well inside it, as far off as its number says: k from 0 (the farthest, small, dim and soft) to
// 1 (the nearest of them). They rise slowly from the far shore and drift with the wind; there are more
// along the stream that leaves the bank on the left, and the farthest go no higher than the near ones.
vec2 farLanterns(vec2 q, float water, float left) {
    const float cell = 0.040;
    float rise = time * 0.0005;
    float drift = time * 0.00015;
    vec2 at = vec2(q.x - drift, q.y + rise) / cell;
    vec2 id = floor(at);
    // Whether this cell has one, by where the cell is: first its height, then how near the stream.
    vec2 middle = vec2((id.x + 0.5) * cell + drift, (id.y + 0.5) * cell - rise);
    if (middle.y < 0.06 || middle.y > water + 0.02) return vec2(0.0);
    float stream = left + 0.10 + (water - middle.y) * 0.85;
    float lean = (middle.x - stream) / 0.24;
    float n = hash2(id);
    if (n > 0.09 + 0.62 / (1.0 + lean * lean * 1.6)) return vec2(0.0);
    vec2 f = at - id;
    // The one number n gives the rest: how far off, where in its cell, how big and how bright.
    float k = fract(n * 5.31);
    k *= k;
    float top = 0.30 - 0.24 * k;
    vec2 off = 0.3 + 0.4 * fract(n * vec2(13.7, 71.3));
    float r = (0.0020 + 0.0034 * k) * (0.75 + 0.5 * fract(n * 31.1));
    vec2 e = (f - off) * cell / (r * vec2(0.78, 1.1));
    float l = length(e);
    if (l > 4.0) return vec2(0.0);
    float cy = (id.y + off.y) * cell - rise;
    float band = clamp((water - 0.004 - cy) * 38.0, 0.0, 1.0) * clamp((cy - top) * 7.0, 0.0, 1.0);
    float soft = 0.55 - 0.25 * k;
    float body = (1.0 - smoothstep(1.0 - soft, 1.0 + soft, l)) * (0.78 + 0.30 * clamp(e.y, -1.0, 1.0));
    vec2 edge = abs(f - 0.5);
    float glow = 1.0 / (1.0 + l * l * 0.5);
    glow *= glow * clamp((0.5 - max(edge.x, edge.y)) * 6.0, 0.0, 1.0);
    float bright = (0.40 + 0.45 * k) * (0.65 + 0.35 * fract(n * 7.7)) * band;
    return vec2(body, glow) * bright;
}

// A person on the bank, at p in units of their height (y up, 0 at their feet), looking up. arm raises one
// arm to point. Returns how far p is from them, less than 0 inside.
float person(vec2 p, float arm, float lean) {
    float d = stroke(p, vec2(-0.05, 0.03), vec2(-0.045, 0.44)) - 0.058;
    d = min(d, stroke(p, vec2(0.05, 0.03), vec2(0.045, 0.44)) - 0.058);
    // A coat, wider at the shoulders.
    float coat = stroke(p, vec2(0.0, 0.42), vec2(0.0, 0.70)) - mix(0.105, 0.135, clamp((p.y - 0.42) / 0.28, 0.0, 1.0));
    d = min(d, coat);
    d = min(d, stroke(p, vec2(-0.13, 0.70), vec2(-0.15, 0.45)) - 0.045);
    d = min(d, stroke(p, vec2(0.13, 0.70), mix(vec2(0.15, 0.45), vec2(0.26, 1.06), arm)) - 0.045);
    d = min(d, stroke(p, vec2(0.0, 0.72), vec2(-0.02 * lean, 0.84)) - 0.05);
    // The head, tipped back to look up.
    d = min(d, length((p - vec2(-0.03 * lean, 0.90)) / vec2(1.0, 1.1)) - 0.088);
    return d;
}

// How much c, a pixel of what is drawn on the page, belongs to a picture rather than to text: 0 on the way
// from the page to the text's color or the dim text's, 1 away from both.
float picture(vec3 c, vec3 page, vec3 ink, vec3 faint) {
    vec3 o = c - page;
    vec3 a = ink - page;
    vec3 b = faint - page;
    float off = min(length(o - a * clamp(dot(o, a) / max(dot(a, a), 0.0001), 0.0, 1.0)),
                    length(o - b * clamp(dot(o, b) / max(dot(b, b), 0.0001), 0.0, 1.0)));
    return smoothstep(0.015, 0.045, off);
}

vec4 sk_main(vec2 xy) {
    vec4 here = vec4(sk_eval_content(xy));
    float y = xy.y / resolution.y;
    if (y > 0.84 && wallpaper < 0.5 && fade >= 1.0) return vec4(here);

    // Not over text: a pixel that differs from the background is text or a line. Faint text over the
    // scene gets more of its own contrast, up to the full text's, as the page behind it is busier now.
    vec3 page = vec3(bg.rgb) * here.a;
    float ink = length(here.rgb - page);
    float full = length(vec3(fg.rgb) - vec3(bg.rgb));
    float gain = 1.0 + (clamp(full * 0.85 / max(ink, 0.001), 1.0, 2.1) - 1.0) * (1.0 - ground(y) * (1.0 - wallpaper));
    // A picture keeps its own colors: only text, on the way from the page to its color, gets more
    // contrast. Where the gain is 1, and on the bare page, there is nothing to check.
    if (gain > 1.0 && ink > 0.008) gain = mix(gain, 1.0, picture(here.rgb, page, vec3(fg.rgb) * here.a, vec3(dim.rgb) * here.a));
    vec3 letters = clamp(page + (here.rgb - page) * gain, 0.0, 1.0);
    // Text and pictures (icons, photos, emoji) are opaque, and Kolahal draws the page a step under
    // opaque: a pixel at full alpha is covered, whatever its color, and the scene stays behind it.
    float amount = (1.0 - clamp(ink * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, here.a));
    if (amount <= 0.0) return vec4(vec4(letters, here.a));

    vec4 w = hours(date.w / 3600.0);
    float px = 1.0 / resolution.y;
    // The scene is measured in heights from the middle of the screen, so a wider screen shows more of it.
    float halfWide = 0.5 * resolution.x / resolution.y;
    vec2 q = vec2(xy.x / resolution.y - halfWide, y);
    float left = -halfWide;
    // The wallpaper has room for more water and the bank; on the page the water is low, under the log.
    float water = mix(0.565, 0.75, wallpaper);
    bool night = dark > 0.5;

    // The hour's colors: a dark theme's are all night, deepest at the top; a light theme's are a pale dusk.
    vec3 top, mid, low, haze;
    if (night) {
        top = pick(w, vec3(0.031, 0.039, 0.098), vec3(0.020, 0.047, 0.090), vec3(0.039, 0.031, 0.090), vec3(0.012, 0.020, 0.059));
        mid = pick(w, vec3(0.078, 0.078, 0.161), vec3(0.047, 0.090, 0.149), vec3(0.098, 0.059, 0.141), vec3(0.035, 0.051, 0.122));
        low = pick(w, vec3(0.208, 0.137, 0.169), vec3(0.110, 0.153, 0.204), vec3(0.251, 0.122, 0.129), vec3(0.098, 0.090, 0.157));
        haze = vec3(0.24, 0.12, 0.09);
    } else {
        top = pick(w, vec3(0.663, 0.722, 0.831), vec3(0.588, 0.718, 0.820), vec3(0.533, 0.529, 0.706), vec3(0.608, 0.643, 0.753));
        mid = pick(w, vec3(0.886, 0.812, 0.843), vec3(0.773, 0.851, 0.878), vec3(0.847, 0.643, 0.667), vec3(0.773, 0.765, 0.835));
        low = pick(w, vec3(0.976, 0.855, 0.769), vec3(0.937, 0.918, 0.843), vec3(0.976, 0.765, 0.592), vec3(0.906, 0.851, 0.835));
        haze = vec3(1.0, 0.80, 0.62);
    }
    vec3 warm = vec3(1.0, 0.56, 0.22);

    // The water's ripples: rows of short lines, packed by the far shore and wider apart nearby. ripple is
    // how much of a line a pixel is on (an even 0.45 where the rows are too fine to draw), row its row.
    float depth = y - water;
    float ripple = 0.0;
    float wobble = 0.0;
    float row = 0.0;
    float lineShape = 0.0;
    float rowOwn = 0.0;
    if (depth > 0.0) {
        float v = sqrt(depth / 0.25);
        float rows = v * 60.0;
        row = floor(rows);
        float inRow = rows - row;
        float tall = 0.25 * 2.0 * max(v, 0.01) / 60.0 / px;
        lineShape = smoothstep(0.0, 0.4, inRow) * (1.0 - smoothstep(0.5, 1.0, inRow));
        rowOwn = hash(row);
        float fine = q.x * mix(110.0, 30.0, min(v, 1.0)) + rowOwn * 50.0 + time * 0.12 * (rowOwn - 0.5);
        float along = 0.5 + 0.3 * sin(fine * 2.1) + 0.2 * sin(fine * 0.77 + row);
        ripple = mix(0.45, lineShape * smoothstep(0.30, 0.70, along) * 1.6, clamp((tall - 1.5) / 3.0, 0.0, 1.0));
        wobble = 0.004 * v * sin(row * 2.3 + time * 0.5);
    }

    vec3 color;
    if (y < water) {
        // The sky: deep at the top, a little haze low down, warm from the festival's light.
        float s = y / water;
        float t = s < 0.5 ? s * 2.0 : s * 2.0 - 1.0;
        t = t * t * (3.0 - 2.0 * t);
        color = s < 0.5 ? mix(top, mid, t) : mix(mid, low, t);
        float rise = clamp(s * 2.22 - 1.22, 0.0, 1.0);
        color = mix(color, haze, (night ? 0.32 : 0.22) * rise * rise);
        // The air where the lanterns fly is warm with their light, most halfway up their heights.
        float around = (s - 0.55) * 3.3;
        float air = 1.0 / (1.0 + around * around);
        air *= air * clamp(1.4 - abs(q.x) / (min(0.80 * halfWide, 0.36) + 0.12), 0.0, 1.0);
        color = night ? color + vec3(0.10, 0.045, 0.018) * air : mix(color, vec3(1.0, 0.86, 0.70), 0.22 * air);
        if (night && y < 0.40) {
            // A few stars, more at night, none low down.
            vec2 cellAt = q / 0.045;
            vec2 id = floor(cellAt);
            float b = hash2(id + 3.0);
            if (b > 0.80) {
                vec2 star = fract(cellAt) - (0.2 + 0.6 * vec2(hash2(id + 7.1), hash2(id + 3.7)));
                float dot1 = 1.0 - smoothstep(0.010, 0.030 + 0.03 * (b - 0.8), length(star));
                color += vec3(0.85, 0.88, 0.95) * dot1 * (0.25 + 0.30 * w.w) * (1.0 - smoothstep(0.15, 0.40, y))
                    * (0.8 + 0.2 * sin(time * 0.9 + b * 60.0));
            }
        }
        // The far lanterns, from the farthest.
        vec3 farBody = night ? vec3(1.0, 0.70, 0.40) : vec3(0.93, 0.52, 0.22);
        {
            vec2 l = farLanterns(q, water, left);
            if (l.x + l.y > 0.0) {
                vec3 body = mix(farBody, mix(haze, low, 0.5), 0.25);
                if (night) {
                    color += body * l.x + warm * l.y * 0.20;
                } else {
                    color = mix(color, body, clamp(l.x * 1.2, 0.0, 1.0));
                    color = mix(color, vec3(1.0, 0.72, 0.46), clamp(l.y * 0.35, 0.0, 1.0));
                }
            }
        }
        // The far shore, a low line at most 0.014 tall, and the festival's lights along it.
        if (y > water - 0.0145) {
            float shore = water - 0.004 - 0.006 * noise2(vec2(q.x * 30.0, 1.0)) - 0.004 * noise2(vec2(q.x * 90.0, 4.0));
            float land = clamp((y - shore) / px + 0.5, 0.0, 1.0);
            vec3 bank = night ? mix(low, vec3(0.0), 0.62) : mix(low, top, 0.55) * 0.86;
            vec2 lamp = vec2(q.x / 0.006, 0.0);
            float lampId = floor(lamp.x);
            float on = step(0.72, hash(lampId + 40.0)) * (1.0 - smoothstep(0.0, 0.5, abs(fract(lamp.x) - 0.5) * 2.0 - 0.3));
            on *= 1.0 - smoothstep(0.0, 0.0025, abs(y - water + 0.0025));
            color = mix(color, bank, land);
            color = mix(color, night ? vec3(1.0, 0.72, 0.40) : vec3(0.95, 0.55, 0.25), on * land * 0.8);
        }
    } else {
        // The water: the low sky in it near the far shore, and deep towards the viewer.
        vec3 close = night ? vec3(0.026, 0.030, 0.058) : top * 0.88;
        vec3 far1 = night ? low * 0.50 : mix(low, mid, 0.45) * 0.95;
        color = mix(far1, close, smoothstep(0.0, 0.20, depth));
        if (depth < 0.16) {
            // The festival far off, in the water by the far shore: most where the stream of lanterns begins.
            float foot = (q.x - left - 0.10) / 0.35;
            float farLight = exp(-depth / 0.03) * (0.30 + 0.70 / (1.0 + foot * foot)) * (0.45 + 0.55 * ripple);
            color = mix(color, night ? vec3(0.60, 0.32, 0.14) : vec3(1.0, 0.76, 0.56), farLight * (night ? 0.30 : 0.35));
            // Glints of the far lanterns: short dashes on the ripples, sparse.
            float dashW = 0.010 + 0.035 * sqrt(depth / 0.25);
            float dashAt = q.x / dashW + rowOwn * 7.0;
            float dashF = fract(dashAt);
            float glint = step(0.90, hash2(vec2(floor(dashAt), row + 11.0))) * lineShape * exp(-depth / 0.07)
                * smoothstep(0.0, 0.35, dashF) * (1.0 - smoothstep(0.65, 1.0, dashF));
            color = mix(color, night ? vec3(1.0, 0.62, 0.30) : vec3(0.95, 0.60, 0.32), glint * (night ? 0.45 : 0.35));
            // The hairline of light along the far shore.
            color = mix(color, haze, (1.0 - smoothstep(0.0, 2.5, depth / px)) * 0.5);
        }
    }

    // The seven lanterns: their light on the air, their reflections, and themselves. A lantern's light
    // reaches no farther across than the next lantern's place, so a pixel works out only the two whose
    // places are on either side of it. In the sky, one far above or below the pixel is passed over.
    float span = min(0.80 * halfWide, 0.36);
    float spacing = span / 3.0;
    float lowest = water - 0.075;
    float highest = 0.125;
    vec3 glow = vec3(0.0);
    // The lantern whose box the pixel is in, if any: they stand apart, so there is at most one, and it is
    // drawn once, after the loop. Its place in its box, its number, its flame and its size.
    vec4 inBox = vec4(0.0, 0.0, -1.0, 0.0);
    float boxSize = 1.0;
    vec3 boxHue = warm;
    vec3 streak = vec3(0.0);
    float column = clamp(floor((q.x + span) / spacing), 0.0, 5.0);
    vec2 days = clamp(unlocks(column), 0.0, 1.0);
    for (int k = 0; k < 2; k++) {
        float n = column + float(k);
        float place = mix(-span, span, n / 6.0);
        // On the water a lantern shows only as its streak, at most 0.0086 + 0.04 * depth wide either side
        // of it: a pixel of the water farther across is done with it.
        if (depth > 0.0 && abs(q.x - place) > 0.026 + 0.12 * depth + 0.2 * spacing) continue;
        float v = k == 0 ? days.x : days.y;
        // Its own small differences: of height, place and size, from a golden-ratio sequence.
        float own = fract(n * 0.618 + 0.31);
        float high = mix(lowest, highest, v) + 0.012 * (own - 0.5);
        // In the sky its light is round about its place, and ends one place away: a pixel of the sky
        // farther off is done with it.
        vec2 off = vec2(q.x - place, y - high) / spacing;
        float far2 = dot(off, off);
        bool inReach = depth < 0.0 && far2 < 1.0;
        if (depth < 0.0 && !inReach) continue;
        bool today = n > 5.5;
        float sway = sin(time * 0.29 + n * 1.9);
        float bob = sin(time * 0.21 + n * 1.3);
        // Today's is still rising: it is a little higher, bobs more and sways more.
        vec2 c = vec2(place + span * 0.10 * (fract(own * 7.0) - 0.5) + (today ? 0.0055 : 0.0035) * sway,
            high + (today ? 0.007 * bob - 0.005 : 0.0025 * bob));
        float size = 0.024 * (0.94 + 0.12 * fract(own * 3.0)) * (today ? 1.12 : 1.0);
        float heat = 0.88 + 0.12 * sin(time * 1.1 + n * 2.3);
        // Today's is in the theme's accent color, at its brightest.
        vec3 hue = warm;
        if (today) {
            hue = vec3(accent.rgb);
            hue /= max(max(hue.r, hue.g), max(hue.b, 0.01));
        }
        vec2 d = q - c;
        if (inReach) {
            float reach = clamp(1.4 - 1.4 * far2, 0.0, 1.0);
            float fall = 1.0 / (1.0 + dot(d, d) / (size * size * 6.5));
            glow += hue * (heat * reach * reach * 0.31 * fall * fall);
            // It leans as it sways. The angle is small: its sine is about itself, its cosine about 1.
            float tilt = 0.06 * sway;
            vec2 p = vec2(d.x - d.y * tilt, d.x * tilt + d.y) / size;
            if (abs(p.x) < 0.72 && p.y > -1.06 && p.y < 1.0) {
                inBox = vec4(p, n, heat);
                boxSize = size;
                boxHue = hue;
            }
        }
        if (depth > 0.0) {
            // A long streak on the water, broken by the ripples, widest near the viewer and brightest
            // where the lantern would be seen in still water.
            float width = size * 0.30 + 0.04 * depth;
            float dx = (q.x - c.x - wobble) / width;
            if (abs(dx) < 3.0) {
                float mirror = water + (water - c.y) * 0.30;
                float m = (y - mirror) / 0.05;
                float along = 0.35 / (1.0 + depth * 12.0) + 0.65 / (1.0 + m * m);
                float across = 1.0 / (1.0 + dx * dx);
                streak += hue * (heat * across * across * along * ripple);
            }
        }
    }
    if (depth < 0.0 && glow.r > 0.015) glow *= 0.80 + 0.30 * sin(q.x * 23.0 + q.y * 9.0 + time * 0.02) * sin(q.y * 41.0 - q.x * 13.0 - time * 0.015);
    if (night) {
        color += glow * 0.85 + streak * 0.60;
    } else {
        // On a pale sky light shows as warmth: the glow tints the sky towards the lantern's color and
        // lightens it, and the streaks tint the water.
        float g = dot(glow, vec3(0.333));
        if (g > 0.0) {
            vec3 tone = glow / max(max(glow.r, glow.g), glow.b);
            color = mix(color, color * tone, clamp(g * 0.6, 0.0, 0.18));
            color = mix(color, mix(vec3(1.0), tone, 0.30), clamp(g * 2.2, 0.0, 0.5));
        }
        float sg = dot(streak, vec3(0.333));
        if (sg > 0.0) color = mix(color, color * streak / max(max(streak.r, streak.g), streak.b), clamp(sg * 1.2, 0.0, 0.6));
    }
    if (inBox.z >= 0.0) {
        vec4 lit = lantern(inBox.xy, px / boxSize, time * 0.12 + inBox.z * 1.7, inBox.w, boxHue, inBox.z);
        color = mix(color, lit.rgb, lit.a);
    }

    // The bank on the left, low in the wallpaper, and people on it looking up.
    float s = (q.x - left) / 0.32;
    if (wallpaper > 0.0 && s < 1.0 && y > 0.92) {
        float bankY = 0.950 + 0.050 * smoothstep(0.40, 1.0, s) + 0.0018 * noise2(vec2(q.x * 140.0, 2.0));
        // Grass along its edge.
        float blades = noise2(vec2(q.x * 900.0, 5.0));
        bankY -= 0.0035 * blades * blades * blades * (1.0 - smoothstep(0.6, 1.0, s));
        // Each person is worked out twice: here and a pixel and a float higher, so the edges that face up
        // catch the lanterns' light.
        float figures = 1e5;
        float above = 1e5;
        for (int i = 0; i < 6; i++) {
            float n = float(i);
            float at = i == 0 ? 0.028 : i == 1 ? 0.039 : i == 2 ? 0.058 : i == 3 ? 0.110 : i == 4 ? 0.121 : 0.170;
            float tall = i == 0 ? 0.032 : i == 1 ? 0.029 : i == 2 ? 0.019 : i == 3 ? 0.031 : i == 4 ? 0.028 : 0.030;
            float fx = left + at;
            if (abs(q.x - fx) < tall * 0.5 && y > 0.950 - tall * 1.5) {
                vec2 p = vec2(q.x - fx, 0.951 - y) / tall;
                float arm = i == 2 ? 1.0 : 0.0;
                float lean = 0.6 + 0.8 * hash(n * 5.0 + 1.0);
                figures = min(figures, person(p, arm, lean) * tall);
                above = min(above, person(p + vec2(0.0, 1.5 * px / tall), arm, lean) * tall);
            }
        }
        vec3 dim1 = night ? vec3(0.004, 0.004, 0.010) : mix(top, vec3(0.30, 0.28, 0.38), 0.55);
        float onBank = clamp((y - bankY) / px + 0.5, 0.0, 1.0);
        float body = clamp(-figures / px + 0.5, 0.0, 1.0);
        float cover = max(onBank, body);
        color = mix(color, dim1, cover);
        float rim = body * (1.0 - clamp(-above / px + 0.5, 0.0, 1.0)) * (1.0 - onBank);
        color += (night ? vec3(0.20, 0.11, 0.05) : vec3(0.08, 0.04, 0.0)) * rim;
        // The lanterns' light along the top of the bank.
        color += (night ? vec3(0.16, 0.08, 0.03) : vec3(0.0)) * onBank * (1.0 - smoothstep(0.0, 3.0, (y - bankY) / px));
    }

    // Over the log the scene stays something the theme's text reads on. In a dark theme what is brighter than
    // a dim glow rises a third as fast, under what light text can stand, so a lantern is still the brightest
    // thing, only not white: what is pressed down takes the flame's warm color, so the paper by the flame
    // turns golden, not gray. In a light theme what is dark, as the dusk sky at the top, goes toward the page.
    if (wallpaper < 0.5) {
        float lum = dot(color, vec3(0.299, 0.587, 0.114));
        if (dark > 0.5 && lum > 0.30) {
            float held = (0.30 + (lum - 0.30) * 0.314) / lum;
            vec3 golden = vec3(1.0, 0.55, 0.20);
            color = mix(color * held, golden * (lum * held / dot(golden, vec3(0.299, 0.587, 0.114))), 1.0 - held);
        }
        if (dark < 0.5 && lum < 0.68) {
            float want = 0.58 + 0.10 * exp(-(0.68 - lum) / 0.10);
            float lumPage = dot(vec3(bg.rgb), vec3(0.299, 0.587, 0.114));
            color = mix(color, vec3(bg.rgb), clamp((want - lum) / max(lumPage - lum, 0.01), 0.0, 1.0));
        }
    }
    color = mix(color, vec3(bg.rgb), ground(y) * (1.0 - wallpaper));
    // Dither, so the long gradients have no bands: a fine even pattern (interleaved gradient noise).
    color += (fract(52.9829 * fract(dot(xy, vec2(0.06711, 0.00584)))) - 0.5) / 255.0;

    return vec4(vec4(mix(letters, color, amount), mix(here.a, 1.0, amount)));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"black-hole": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Black hole
// @description A black hole and its disc of glowing threads, bent over and under the dark: a bright knot goes round it as an hour hand, and the disc is as full as the battery
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.12.0
// @tags space, clock, battery
// @suits dark good, light good, wallpaper poor
// @param disc 0..100 = 80 Disc @follow battery
// @param light 0.4..1.5 = 1.0 Brightness of the disc
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
// @animated
// @fps 10
//
// The disc lies flat around the hole and is seen from just above it. Its far side shows over the dark,
// and its underside as a ring below, because the hole bends the light on its way to you. The gas goes
// round clockwise, faster near the middle, and the side that comes toward you is brighter. The bright
// knot is the hour hand of a clock lying in the disc: 12 is at the back, 3 at the right, 6 in front. It
// is set by the clock ('date'). 'disc' is how fed the hole is: a few threads at 0, a wide full disc at
// 100. The small shape in front is a station: a truss with a wheel, tanks and panels.
//
// How the light is bent: a ray stays in one plane through the hole, and that plane cuts the disc in one
// line. So the angle at which the ray meets the disc is known before it starts, and only its distance
// there has to be found: u = 1 / distance follows u'' = 1.5 u u - u, in seven steps from the eye to the
// disc. Rays near the hole go float a turn on, to the second image. The same steps carry how fast u
// changes from one pixel to the next, so each thread knows its width on the screen and turns into its
// average before it is finer than a pixel.
//
// What it costs: the sky above the disc is a few stars and no ray at all. Threads too fine to see are
// not drawn, and the station is worked out only around its own place.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform float time;
uniform vec4 date;
uniform float dark;
uniform float wallpaper;
uniform float disc;
uniform float light;
uniform float fade;
uniform vec4 bg;
uniform vec4 fg;
uniform vec4 accent;
uniform vec4 warn;

const float TAU = 6.2831853;
// Every motion makes whole turns in this many seconds, so nothing jumps when the clock starts again.
const float ROUND = 3600.0;
// How far away the eye is, in radii of the hole, and the sine and cosine of its height over the disc.
const float EYE = 30.0;
const float RISE = 0.188859;
const float LEVEL = 0.982004;

// A number from 0 to 1 that looks random for each p.
float hash1(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

// How u and its change from pixel to pixel are pulled, at the first two of 'y'.
vec2 pull(vec2 y) {
    return vec2(y.x * (1.5 * y.x - 1.0), y.y * (3.0 * y.x - 1.0));
}

// Follows a ray through 'angle' around the hole. xy: u and its change from pixel to pixel; zw: how fast
// the two change with the angle. A ray with u above 1 has fallen in.
vec4 follow(vec4 ray, float angle) {
    float h = angle / 7.0;
    for (int i = 0; i < 7; i++) {
        vec2 a = pull(ray.xy);
        vec2 b = pull(ray.xy + h * (0.5 * ray.zw + 0.125 * h * a));
        vec2 c = pull(ray.xy + h * (ray.zw + 0.5 * h * b));
        ray = vec4(ray.xy + h * (ray.zw + h / 6.0 * (a + 2.0 * b)), ray.zw + h / 6.0 * (a + 4.0 * b + c));
        if (ray.x > 1.0 || ray.x < 0.0) break;
    }
    return ray;
}

// One set of threads, 'f' of them to a unit of distance; 'wide' is a pixel's width on the disc there.
float threads(float r, float phi, float f, float wide, float seed, float fed, float clock) {
    float fw = wide * f;
    float mean = 0.15 * mix(0.10, 1.0, fed);
    float blur = smoothstep(0.28, 0.85, fw);
    if (blur >= 1.0) return mean;
    float bend = 0.022 * sin(phi * 2.0 + seed * 2.1) + 0.0132 * sin(phi * 3.0 - seed * 4.7);
    float x = r * (1.0 + bend) * f;
    float id = floor(x);
    float h = hash1(vec2(id * 0.37 + 3.1, seed));
    float there = smoothstep(h - 0.12, h + 0.12, mix(0.10, 1.15, fed));
    if (there <= 0.0) return mean * blur;
    float h2 = hash1(vec2(id * 0.71 + 9.7, seed + 4.0));
    float thin = 0.05 + 0.17 * h2 * h2;
    float soft = max(fw, 0.05);
    float line = clamp((thin + 0.5 * soft - abs(x - id - 0.3 - 0.4 * h)) / soft, 0.0, 1.0) * min(1.0, 2.0 * thin / soft + 0.25);
    // The gas on a thread is uneven along it, and goes round at the thread's own speed.
    float away = max((id + 0.5) / f, 1.0);
    float turns = floor(0.55 * ROUND / TAU / (away * sqrt(away)) + 0.5);
    float cells = 5.0 + floor(9.0 * h2);
    float turn = fract(phi / TAU + fract(turns * clock) + h) * cells;
    float c = floor(turn);
    float t = turn - c;
    t = t * t * (3.0 - 2.0 * t);
    float row = id * 0.13 + seed;
    float gas = mix(hash1(vec2(mod(c, cells), row)), hash1(vec2(mod(c + 1.0, cells), row)), t);
    return mix(line * (0.08 + 1.5 * gas * gas) * there, mean, blur);
}

// The disc where a ray meets it: x its light, y the knot's, z how much it hides. 'side' is the direction
// from the hole, 'n' the ray's own, 'wide' the width of a pixel on the disc.
vec3 glow(float r, vec2 side, vec3 n, float wide, float outer, float fed, float clock) {
    float body = smoothstep(2.6, 3.3, r) * (1.0 - smoothstep(outer * 0.55, outer, r));
    if (body <= 0.0) return vec3(0.0);
    float phi = atan(side.y, side.x);
    float e = 0.45 * threads(r, phi, 1.3, wide, 1.0, fed, clock);
    e += 0.95 * threads(r, phi, 4.1, wide, 2.0, fed, clock);
    e += 1.15 * threads(r, phi, 12.7, wide, 3.0, fed, clock);
    e += 1.0 * threads(r, phi, 39.0, wide, 5.0, fed, clock);
    // Lanes that are nearly empty.
    float x = r * 0.9 + 0.3 * sin(phi + 1.0);
    float i = floor(x);
    float t = x - i;
    float gap = mix(hash1(vec2(i, 4.0)), hash1(vec2(i + 1.0, 4.0)), t * t * (3.0 - 2.0 * t));
    float lane = 0.25 + 0.75 * smoothstep(0.25, 0.6, gap);
    // Gas that comes toward the eye is brighter.
    float speed = sqrt(0.5 / (r - 1.0));
    float g = sqrt(1.0 - 1.5 / r) / (1.0 - speed * dot(vec2(side.y, -side.x), -n.xz));
    float heat = 2.9 * (pow(3.4 / r, 1.55) + 0.17 * smoothstep(6.0, 13.0, r)) * g * g * g * mix(0.55, 1.15, fed);
    // The knot, as bright on the dim side as on the other, and the stream it trails.
    float behind = fract((phi / TAU - 0.25) + fract(date.w / 43200.0) + 0.02) * TAU;
    float past = (r - 4.8 - 0.5 * behind) / 1.3;
    float stream = exp(-past * past - 1.7 * behind) * smoothstep(0.0, 0.13, behind);
    float ahead = (behind > 3.1415927 ? behind - TAU : behind) - 0.1256637;
    float core = exp(-(r - 4.8) * (r - 4.8) * 2.4 - ahead * ahead * 40.0);
    float knot = stream * (0.7 + 5.0 * e) + core * (3.6 + 4.0 * e);
    return vec3(body * e * lane * heat, knot, clamp(body * (0.25 + 1.1 * e) * lane * mix(0.35, 0.95, fed), 0.0, 0.93));
}

float box(vec2 p, vec2 b) {
    vec2 d = abs(p) - b;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
}

// The station, in its own units (its wheel has radius 1): x how far outside of it, y a window's light.
vec2 station(vec2 q, float clock, float px) {
    // The spine: a truss of two rails and a zigzag.
    float bay = abs(fract(q.x * 1.6) - 0.5) * 2.0;
    float truss = min(abs(abs(q.y) - 0.13) - 0.035, abs(q.y - (bay - 0.5) * 0.26) * 0.77 - 0.025);
    float d = max(truss, abs(q.x + 0.4) - 3.0);
    // The wheel, seen at a slant, with six spokes; it turns once in two minutes.
    vec2 e = vec2(q.x / 0.46, q.y);
    float r = max(length(e), 0.001);
    float slope = length(vec2(e.x / 0.46, e.y)) / r;
    float a = fract(atan(e.y, e.x) / TAU + fract(30.0 * clock));
    d = min(d, (abs(r - 1.12) - 0.13) / slope);
    float spoke = abs(fract(a * 6.0) - 0.5) / 6.0 * TAU * r;
    d = min(d, max((spoke - 0.05) / slope, (r - 1.1) / slope));
    // The hub, three tanks and a ship at the dock.
    d = min(d, box(q, vec2(0.26, 0.22)) - 0.05);
    vec2 tank = vec2(q.x - 1.32 - 0.5 * clamp(floor((q.x - 1.32) / 0.5 + 0.5), -1.0, 1.0), q.y);
    d = min(d, length(tank * vec2(1.0, 0.8)) - 0.23);
    d = min(d, box(q - vec2(3.0, 0.0), vec2(0.34, 0.10)) - 0.06);
    // A mast with a dish, and two pairs of panels on their arm.
    d = min(d, box(q - vec2(2.25, -0.42), vec2(0.035, 0.42)));
    vec2 dish = q - vec2(2.25, -1.12);
    d = min(d, max(abs(length(dish) - 0.34) - 0.045, -dish.y));
    vec2 s = vec2(abs(q.x + 2.45), abs(q.y));
    float pane = box(s - vec2(0.42, 1.02), vec2(0.32, 0.72));
    float ribs = 0.5 - abs(fract(s.y * 2.8) - 0.5);
    d = min(d, max(pane, (0.09 - ribs) / 2.8));
    d = min(d, max(s.x - 0.04, s.y - 1.5));
    d = min(d, box(s - vec2(0.25, 0.30), vec2(0.25, 0.03)));
    float dots = abs(fract(a * 18.0) - 0.5) / 18.0 * TAU;
    float lamp = clamp(0.5 - (max(dots - 0.075, abs(r - 1.12) - 0.06) / slope) / px, 0.0, 1.0);
    // Some windows are lit.
    lamp *= 0.75 * step(0.55, hash1(vec2(floor(a * 18.0), 3.0)));
    return vec2(d, lamp);
}

vec4 sk_main(vec2 xy) {
    vec4 under = vec4(sk_eval_content(xy));
    float y = xy.y / resolution.y;
    float ground = wallpaper > 0.5 ? 0.0 : clamp(fade, 0.0, 1.0) * smoothstep(0.32, 0.80, y);
    if (ground >= 1.0) return vec4(under);
    // Text and pictures are opaque, and Kolahal draws the page a step under opaque. The color test keeps
    // the soft edges of letters. Nothing is drawn over either.
    vec3 back = vec3(bg.rgb);
    float amount = (1.0 - clamp(length(under.rgb - back * under.a) * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, under.a));
    if (amount <= 0.0) return vec4(under);

    // The hole lies low as a live wallpaper, and higher over the log. q is measured in screen widths.
    float unit = min(resolution.x, resolution.y);
    vec2 q = (xy - resolution * vec2(0.42, wallpaper > 0.5 ? 0.635 : 0.36)) / unit;
    // The picture leans: s is the ray's slope to the right and up, along the disc and across it.
    vec2 s = vec2(0.971338 * q.x - 0.237703 * q.y, -0.237703 * q.x - 0.971338 * q.y) * 0.56;
    float pixel = 0.56 / unit;
    float fed = clamp(disc / 100.0, 0.0, 1.0);
    float clock = mod(time, ROUND) / ROUND;

    float lit = 0.0;
    float knot = 0.0;
    float through = 1.0;
    float hole = 0.0;
    float edge = 0.0;
    if (s.y < 0.27) {
        float outer = mix(9.0, 25.0, sqrt(fed));
        float rho = max(length(s), 0.0005);
        vec2 dir = s / rho;
        float aim = EYE * rho / sqrt(1.0 + rho * rho);
        // Light that would pass closer than this falls in.
        hole = clamp(0.5 - (aim - 2.5977) / (EYE * pixel), 0.0, 1.0);

        // The ray's plane: from the hole toward the eye, and across. Then where it cuts the disc.
        vec3 toEye = vec3(0.0, RISE, -LEVEL);
        vec3 across = vec3(dir.x, dir.y * LEVEL, dir.y * RISE);
        float cut = 1.0 / sqrt(across.y * across.y + RISE * RISE);
        float co = -across.y * cut;
        float si = RISE * cut;
        vec3 side = co * toEye + si * across;
        vec3 ahead = co * across - si * toEye;
        // How much that angle changes from pixel to pixel, going round the hole.
        float swing = RISE * LEVEL * dir.x * cut * cut / rho;

        vec4 ray = vec4(1.0 / EYE, 0.0, 1.0 / (EYE * rho), -1.0 / (EYE * rho * rho));
        ray = follow(ray, atan(si, co));
        float least = 1.0 / outer;
        if (ray.x > least && ray.x < 0.39) {
            float r = 1.0 / ray.x;
            float wide = pixel * r * r * length(vec2(ray.y, ray.z * swing));
            vec3 n = normalize(ahead - side * ray.z * r);
            vec3 g = glow(r, side.xz, n, wide, outer, fed, clock);
            lit = g.x;
            knot = g.y;
            through = 1.0 - g.z;
        }
        // The second image: only light that passes close by is bent so far.
        if (aim < 5.8 && ray.x > 0.0 && ray.x < 1.0 && through > 0.02) {
            ray = follow(ray, 0.5 * TAU);
            if (ray.x > least && ray.x < 0.39) {
                float r = 1.0 / ray.x;
                float wide = pixel * r * r * length(vec2(ray.y, ray.z * swing));
                vec3 n = normalize(side * ray.z * r - ahead);
                vec3 g = glow(r, -side.xz, n, wide, outer, fed, clock);
                // Where the whole disc is squeezed into a pixel or two, a smooth line stands in for it.
                float fine = 1.0 - smoothstep(2.5, 9.0, wide);
                lit += through * g.x * fine;
                knot += through * g.y * fine;
                through *= 1.0 - g.z * fine;
            }
            float off = (aim - 2.5977) / (EYE * pixel) - 0.9;
            lit += through * (0.10 + 0.40 * fed) * (1.0 + 0.6 * dir.x) * exp(-off * off);
            edge = through * (0.45 + 0.45 * fed) * exp(-off * off);
        }
        lit *= 1.2 * light;
    }

    // Stars, few and fine.
    float star = 0.0;
    if (hole < 1.0 && through > 0.05) {
        vec2 g = q * 25.8 + 40.0;
        vec2 id = floor(g);
        float h = hash1(id + 7.0);
        if (h > 0.80) {
            vec2 o = g - id - 0.2 - 0.6 * vec2(hash1(id + 31.0), hash1(id + 57.0));
            float size = 25.8 * max(1.0 / unit, 0.0009) * (0.65 + 0.6 * step(0.985, h));
            star = clamp(1.3 - length(o) / size, 0.0, 1.0) * (0.14 + 0.60 * fract(h * 57.0)) * through * through * through * (1.0 - hole);
        }
    }

    // The station drifts a little.
    float scale = 0.027;
    vec2 v = q - vec2(0.27, 0.175) - 0.006 * vec2(sin(TAU * fract(40.0 * clock)), cos(TAU * fract(30.0 * clock)));
    v = vec2(0.913089 * v.x - 0.407760 * v.y, 0.407760 * v.x + 0.913089 * v.y) / scale;
    float solid = 0.0;
    float lamp = 0.0;
    float rim = 0.0;
    float halo = 0.0;
    if (dot(v, v) < 25.0) {
        float px = 1.0 / (unit * scale);
        vec2 st = station(v, clock, px);
        solid = clamp(0.5 - st.x / px, 0.0, 1.0);
        lamp = st.y;
        rim = smoothstep(-0.07, 0.0, st.x) * smoothstep(0.0, 0.9, 0.4 - v.y);
        halo = exp(-max(st.x, 0.0) * 1.8) * (1.0 - smoothstep(3.5, 5.0, length(v)));
    }

    vec3 sky = back;
    vec3 color;
    if (dark > 0.5) {
        vec3 warm = mix(vec3(warn.rgb), vec3(fg.rgb), 0.30);
        float away = length(q);
        float l = 1.0 - exp(-lit * 1.25);
        sky = back * mix(0.42, 0.62, smoothstep(0.0, 1.0, away));
        color = mix(sky + warm * 0.05 * exp(-3.6 * away) * (0.3 + fed), back * 0.10, hole);
        color = color * (1.0 - 0.6 * l) + mix(warm * vec3(0.95, 0.80, 0.66), mix(warm, vec3(1.0), 0.55), l) * l;
        float k = 1.0 - exp(-knot);
        color = mix(color, mix(vec3(accent.rgb), vec3(1.0), 0.75 * k * k * k), 0.92 * k);
        color += vec3(fg.rgb) * star;
        color += warm * 0.10 * halo;
        color = mix(color, mix(back * 0.08 + warm * 0.40 * rim, mix(warm, vec3(1.0), 0.4), lamp), solid);
    } else {
        // By day: a pale sky, warm around the hole, and the gas in soft gold, apricot and rose. A thread is
        // colored at its edges and melts into light along its middle.
        float away = length(q);
        float warmth = exp(-2.0 * away);
        float toward = smoothstep(-0.30, 0.24, s.x);
        vec3 gold = vec3(1.0, 0.95, 0.80);
        sky = mix(back * vec3(0.915, 0.94, 0.985), vec3(1.0, 0.89, 0.72), (0.50 + 0.70 * fed) * warmth);
        // The hole is dusk, a little lighter toward its rim.
        vec3 dusk = mix(vec3(0.33, 0.37, 0.47), vec3(0.50, 0.52, 0.60), smoothstep(0.03, 0.156, away));
        color = mix(sky, vec3(0.52, 0.56, 0.66), star * 0.8);
        color = mix(color, dusk, hole);
        float l = 1.0 - exp(-lit * 1.25);
        vec3 gas = mix(vec3(0.84, 0.68, 0.64), vec3(0.95, 0.72, 0.43), toward);
        gas = mix(gas, gold, smoothstep(0.30, 0.95, l * (1.0 + 0.35 * warmth)));
        color = mix(color, gas, clamp(1.0 - through * through * (1.0 - l), 0.0, 1.0));
        color = mix(color, gold, edge);
        // The knot: white in the middle, coral around it.
        float k = 1.0 - exp(-knot);
        color = mix(color, mix(vec3(0.93, 0.63, 0.54), vec3(1.0, 0.98, 0.93), smoothstep(0.55, 1.0, k)), 0.92 * k);
        color = mix(color, sky, 0.45 * halo);
        vec3 steel = mix(vec3(0.46, 0.51, 0.60), vec3(0.74, 0.79, 0.86), rim);
        color = mix(color, mix(steel, vec3(1.0, 0.95, 0.80), lamp), solid);
    }

    if (wallpaper < 0.5) {
        // Behind text the picture keeps its shapes but not its contrast, and the knot a little more of it.
        // It sinks into the page lower down.
        vec3 over = (color - sky) * mix(mix(0.55, 0.42, dark), 0.65, 1.0 - exp(-knot));
        float l = max(dot(over, vec3(0.30, 0.59, 0.11)), 0.0);
        color = back + over / (1.0 + 1.5 * l * dark) + (sky - back) * 0.6;
        if (dark < 0.5) {
            // Dim text must stay readable: each color keeps its hue but is lifted until it is hardly darker
            // than the page, the hole too.
            float drop = max(dot(back - color, vec3(0.2126, 0.7152, 0.0722)), 0.0);
            color += drop - 0.068 * drop / (0.068 + drop);
        }
        amount *= 1.0 - ground;
    }
    // Dither, so the long gradients have no bands.
    color += (hash1(xy * 0.37 + 0.5) - 0.5) / 255.0;
    return vec4(vec4(mix(under.rgb, clamp(color, 0.0, 1.0), amount), mix(under.a, 1.0, amount)));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"jellyfish": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Jellyfish
// @description A sea nettle swims slowly up into the light, its frilled arms and long threads trailing into deep water
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.12.0
// @tags biology, sea, jellyfish, calm
// @suits dark good, light good, wallpaper poor
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
// @animated
// @fps 15
//
// A real one, Chrysaora: sixteen dark stripes that open toward the hem, a hem cut into 32 lappets, 24 long
// threads that hang from it, and four arms of gauze from the middle. The bell closes and opens in seven seconds,
// and each stroke runs down through all that trails behind. The light comes from the surface, in slow shafts.
//
// The bell is clear, so you see its far side through the near one. It is one ray against an ellipsoid: where the
// ray goes in is the near wall and where it comes out is the far one. The stripes, the grain and the lappets are
// drawn on both by their place around the bell and down from its top.
//
// Every motion makes whole turns in the 6283 seconds after which Kolahal's clock begins again, so it never jumps.
// Over the log it is calmer and sinks into the page toward the newest lines, as much as 'fade' says.
//
// What it costs: no marching. The bell is worked out only where it is, and a pixel measures a thread or an arm
// only when it is near one. Fine marks turn into their average before they are thinner than a pixel.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform float time;
uniform float dark;
uniform float wallpaper;
uniform float fade;
uniform vec4 bg;

const float TAU = 6.2831853;
// Times a whole number, this is a motion that ends where it began when the clock begins again.
const float WHOLE = 0.001000029;
// How far the eye looks up at the bell: the sine and the cosine of 0.30.
const float UPS = 0.295520;
const float UPC = 0.955336;
// The bell's size, in widths of a phone.
const float SIZE = 0.375;

float hash1(float n) {
    n = fract(n * 0.1031);
    n *= n + 33.33;
    n *= n + n;
    return fract(n);
}

// A number from 0 to 1 that looks random for each p (Dave Hoskins' hash without sine).
float hash2(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

float noise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash2(i), hash2(i + vec2(1.0, 0.0)), f.x),
               mix(hash2(i + vec2(0.0, 1.0)), hash2(i + vec2(1.0, 1.0)), f.x), f.y);
}

// The same, but it meets itself after n steps along x: for noise that goes around the bell.
float around(vec2 p, float n) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = mod(i.x, n);
    float b = mod(i.x + 1.0, n);
    return mix(mix(hash2(vec2(a, i.y)), hash2(vec2(b, i.y)), f.x),
               mix(hash2(vec2(a, i.y + 1.0)), hash2(vec2(b, i.y + 1.0)), f.x), f.y);
}

// One wall of the bell at the point P, seen along V and lit from L; the bell is 'wide' and 'high', and a pixel is
// e of it. Gives how strong the stripes are there (x), how much light it sends (y), and how much of it there is (z).
vec3 wall(vec3 P, vec3 V, vec3 L, float wide, float high, float e) {
    float a = atan(P.z, P.x) / TAU + 0.5;
    float v = clamp(acos(clamp(P.y / high, -1.0, 1.0)) / 1.82, 0.0, 1.2);    // 0 at the top, 1 at the hem
    float lap = abs(sin(a * TAU * 16.0));
    float hem = 0.955 + 0.050 * pow(max(lap, 0.0001), 0.6) + 0.006 * sin(a * TAU * 5.0);
    float on = 1.0 - smoothstep(hem - e, hem + e, v);
    if (on <= 0.0) return vec3(0.0);
    vec3 N = normalize(vec3(P.x / (wide * wide), P.y / (high * high), P.z / (wide * wide)));
    float rim = pow(max(1.0 - abs(dot(N, V)), 0.0), 2.6);

    // The stripes: each a narrow V that opens toward the hem, with a ragged edge and a paler middle.
    float s = abs(fract(a * 16.0 + 0.25) - 0.5) * 2.0;
    float grain = 0.5 * around(vec2(a * 128.0, v * 13.0), 128.0) + 0.5 * around(vec2(a * 288.0, v * 17.0 + 40.0), 288.0);
    grain = mix(grain, 0.5, 0.8 * smoothstep(0.003, 0.009, e));
    float open = 0.56 * smoothstep(0.16, 0.95, v) + 0.05;
    float stripe = 1.0 - smoothstep(open - 0.17, open + 0.13, s + 0.30 * (grain - 0.5));
    stripe *= mix(0.42, 1.0, smoothstep(0.35, 0.85, s / open)) * smoothstep(0.17, 0.34, v);
    stripe *= 0.66 + 0.30 * around(vec2(a * 64.0, v * 9.0), 64.0) + 0.24 * grain;

    // The clear parts: fine warts, canals that run down to the hem, rings of muscle, and the hem's own thick edge.
    vec2 w = vec2(a * 224.0, v * 52.0);
    vec2 id = vec2(mod(floor(w.x), 224.0), floor(w.y));
    vec2 off = (fract(w) - 0.18 - 0.64 * vec2(hash2(id), hash2(id + 31.0))) * vec2(0.028 * sin(1.82 * v), 0.030);
    float dot1 = 0.0025 + 0.0040 * hash2(id + 77.0);
    float wart = (1.0 - smoothstep(0.5 * dot1, dot1 + e, length(off))) * step(0.45, hash2(id + 13.0)) * smoothstep(0.08, 0.3, v);
    float canal = pow(0.5 + 0.5 * cos(a * TAU * 64.0), 10.0) * smoothstep(0.45, 0.95, v);
    float muscle = (0.5 + 0.5 * cos(v * 190.0)) * smoothstep(0.55, 0.85, v) * (1.0 - smoothstep(0.90, 0.97, v));
    float edge = (v - hem + 0.022) * 60.0;
    float jelly = 0.13 + 1.25 * rim + 0.55 * exp(-edge * edge)
        + 0.10 * canal * (1.0 - smoothstep(0.004, 0.008, e))
        + 0.17 * wart * (1.0 - smoothstep(0.003, 0.006, e))
        + 0.025 * muscle * (1.0 - smoothstep(0.003, 0.006, e));
    float light = 0.34 + 0.66 * clamp(dot(N, L) * 0.6 + 0.4, 0.0, 1.0);
    float shine = 0.5 * pow(clamp(dot(N, normalize(L + V)), 0.0, 1.0), 26.0);
    return vec3(stripe, light * jelly + shine, on);
}

// The picture at p, in widths of a phone from the middle of the screen, y up. px is a pixel.
vec3 paint(vec2 p, float px) {
    vec3 back = vec3(bg.rgb);
    float beat = time * WHOLE;
    vec3 abyss = mix(mix(vec3(0.900, 0.885, 0.885), back, 0.35), mix(vec3(0.016, 0.020, 0.040), back * 0.28, 0.35), dark);
    vec3 sea = mix(vec3(0.780, 0.860, 0.875), vec3(0.050, 0.185, 0.250), dark);
    vec3 top = mix(vec3(0.950, 0.965, 0.955), vec3(0.200, 0.440, 0.500), dark);
    vec3 pale = mix(vec3(0.995, 0.965, 0.945), vec3(0.985, 0.845, 0.760), dark);
    vec3 rust = mix(vec3(0.760, 0.440, 0.400), vec3(0.640, 0.215, 0.165), dark);
    vec3 amber = mix(vec3(0.870, 0.565, 0.445), vec3(0.960, 0.560, 0.360), dark);

    // The water, and the shafts of light that fan out from a place above the picture.
    vec2 fall = p - vec2(-0.30, 1.75);
    float ang = atan(fall.x, -fall.y);
    float shaft = 0.6 * noise(vec2(ang * 13.0 + 0.8 * sin(beat * 60.0), 1.0))
        + 0.4 * noise(vec2(ang * 31.0 - 0.9 * sin(beat * 45.0), 5.0));
    vec3 water = mix(sea, abyss, smoothstep(0.06, 0.72, clamp((1.10 - p.y) / 2.2, 0.0, 1.0)));
    float beam = exp(-length(fall * vec2(1.25, 1.0)) * 1.25) * (0.35 + 1.5 * shaft * shaft);
    water = mix(water, top, clamp(1.55 * beam, 0.0, 0.85));
    vec3 color = water;

    // The bell's own frame, q: it leans, and rises a little after each stroke.
    float stroke = beat * 900.0;
    float shut = 0.5 + 0.5 * sin(stroke - 0.35 * sin(stroke));
    vec2 q = p - vec2(0.040, 0.400 + 0.012 * sin(stroke - 1.3));
    q = vec2(0.971338 * q.x + 0.237703 * q.y, 0.971338 * q.y - 0.237703 * q.x) / SIZE;
    float e = px / SIZE;
    float wide = 1.03 - 0.10 * shut;
    float high = 0.80 + 0.075 * shut;

    // Where the ray meets the bell: V points into the picture, and the eye is a little below the hem.
    vec3 V = vec3(0.0, UPS, UPC);
    vec3 o = vec3(q.x, q.y * UPC, -q.y * UPS);
    vec3 L = vec3(-0.452911, 0.855499, 0.251617);
    vec3 S = vec3(1.0 / wide, 1.0 / high, 1.0 / wide);
    vec3 os = o * S;
    vec3 vs = V * S;
    float qa = dot(vs, vs);
    float qb = dot(os, vs);
    float disc = qb * qb - qa * (dot(os, os) - 1.0);
    float reach = sqrt(max(disc, 0.0));
    float skin = clamp(disc / qa / (2.0 * e), 0.0, 1.0);

    // The far wall first.
    if (disc > 0.0) {
        vec3 b = wall(o + V * (reach - qb) / qa, V, L, wide, high, e * 1.2);
        b.z *= skin;
        color = mix(color, mix(mix(rust, sea, 0.40), rust * (0.35 + 0.4 * b.y), dark), b.z * b.x * mix(0.34, 0.50, dark));
        color = mix(color, mix(sea, pale, 0.42), clamp(b.z * b.y * 0.42, 0.0, 1.0));
    }

    // What trails, bent back toward the vertical: 'down' is how far below the bell's middle.
    float down = -q.y;
    float ds = max(down - 0.12, 0.0);
    float bend = 0.075 * ds * ds / (1.0 + 0.22 * ds);
    float dim = exp(-max(ds - 0.5, 0.0) * 0.50);
    vec3 thread = mix(rust, pale, 0.34);
    float hair = 0.0;
    float hairLit = 0.0;
    bool behind = false;
    if (down > -0.30 && abs(q.x + bend) < 1.30) {
        vec2 way = vec2(1.0, 0.0);
        for (int i = 0; i < 24; i++) {
            // Each hangs from a cleft between two of the 32 lappets, three clefts of every four: 'way' points to
            // it from the bell's middle. It is turned on by one cleft, or by two.
            float k = float(i);
            vec2 on = mod(k, 3.0) < 0.5 && i > 0 ? vec2(0.923880, 0.382683) : vec2(0.980785, 0.195090);
            way = vec2(way.x * on.x - way.y * on.y, way.x * on.y + way.y * on.x);
            // Too far to the side at any time: most threads end here.
            float side = way.x * wide * 0.986;
            if (abs(q.x + bend - 0.89 * side) > 0.20 + 0.11 * abs(side)) continue;
            float z = way.y;    // above 0 on the far side
            float l = down - high * 0.166 * UPC - wide * 0.986 * z * UPS;    // how far down the thread
            if (l < -0.03) continue;
            float root = smoothstep(-0.03, 0.03, l);
            l = max(l, 0.0);
            float x = side * (0.78 + 0.22 * exp(-l * 1.4)) - bend;
            if (abs(q.x - x) > 0.20) continue;
            float g = hash1(k + 40.0);
            float soft = 1.0 - exp(-l * 0.9);
            float turn = 2.0 + 0.8 * g;
            float slow = l * turn - stroke + 0.6 * z;
            float quick = l * 7.3 - beat * 700.0 + g * 40.0;
            x += soft * (0.085 * sin(slow) + 0.05 * sin(l * 1.1 - beat * 300.0 + g * TAU) + 0.028 * sin(quick));
            if (abs(q.x - x) > 0.030 + 2.0 * e) continue;
            float slope = soft * (0.085 * turn * cos(slow) + 0.20 * cos(quick)) - 0.12 * ds;
            float w = mix(0.0135, 0.0045, clamp(l * 0.45, 0.0, 1.0)) * (z > 0.0 ? 0.75 : 1.0);
            float len = 3.6 + 2.6 * hash1(k + 90.0);
            float t = abs(q.x - x) / sqrt(1.0 + slope * slope);
            float c = clamp((max(w, 0.6 * e) - t) / e + 0.5, 0.0, 1.0) * min(1.0, 1.7 * w / e);
            c *= root * (1.0 - smoothstep(len * 0.6, len, l)) * (z > 0.0 ? 0.42 : 0.90);
            if (c > hair) {
                hair = c;
                hairLit = clamp(0.5 - 0.5 * (q.x - x) / max(w, e), 0.0, 1.0);
                behind = z > 0.0;
            }
        }
    }
    if (behind) color = mix(color, mix(thread, water, 0.35) * mix(0.8, 1.15, hairLit), hair * dim);

    // The four arms: ribbons of gauze, gathered along the middle and frilled at the edges.
    float ad = down + 0.30;
    if (ad > 0.0 && abs(q.x + bend * 0.92) < 0.80) {
        float soft = 1.0 - exp(-ad * 0.7);
        for (int i = 0; i < 4; i++) {
            float k = float(i);
            float x = (k - 1.5) * 0.17 * (0.55 + 0.7 * soft) - bend * 0.92;
            if (abs(q.x - x) > 0.46) continue;
            float g = hash1(k + 7.0);
            x += soft * (0.11 * sin(ad * (1.6 + 0.5 * g) - stroke + k * 1.7) + 0.05 * sin(ad * 3.7 + k * 2.3 - beat * 300.0));
            float s = q.x - x;
            float len = 3.0 + 1.5 * g;
            float w = (0.050 + 0.125 * smoothstep(0.0, 0.8, ad)) * (1.0 - 0.80 * smoothstep(0.7, len, ad));
            if (abs(s) > w * 1.65 + e || ad > len) continue;
            float side = s > 0.0 ? 1.0 : -1.0;
            float run = ad * 7.5 + k * 5.0 + side * 3.0 - 0.6 * sin(stroke - ad);
            float frill = 0.55 * noise(vec2(run, k + side)) + 0.32 * noise(vec2(run * 2.7, k * 3.0 + side))
                + 0.13 * noise(vec2(run * 6.1, k + 9.0));
            float edge = w * (0.45 + 1.15 * frill);
            float c = clamp((edge - abs(s)) / e + 0.5, 0.0, 1.0);
            if (c <= 0.0) continue;
            float u = abs(s) / edge;
            // Folds run from the middle out to the edge, closer together where the gauze is gathered.
            float folds = 0.5 + 0.5 * sin(run * 5.2 + u * 3.6 + 5.0 * noise(vec2(run * 0.9, u * 2.0)));
            folds = folds * folds * folds;
            float lace = smoothstep(0.72, 0.97, u);
            float mid = s / (w * 0.13);
            float dens = 0.20 + 0.34 * folds * (0.4 + 0.6 * u) + 0.55 * lace + 0.30 * exp(-mid * mid);
            vec3 tint = mix(amber, pale, clamp(0.25 * dark + mix(0.95, 0.55, dark) * lace + 0.35 * folds, 0.0, 1.0));
            tint *= 1.0 - mix(0.10, 0.32, dark) * smoothstep(-1.0, 1.0, s / w);
            float ends = (1.0 - smoothstep(len * 0.55, len, ad)) * smoothstep(0.02, 0.45, ad);
            color = mix(color, tint, clamp(c * dens * ends * dim, 0.0, 0.94));
        }
    }
    if (!behind) color = mix(color, thread * mix(0.75, 1.30, hairLit), hair * dim);

    if (disc > 0.0) {
        // The stomach with its frilled pouches, seen through the jelly.
        vec2 m = (q - vec2(0.0, 0.20)) / vec2(0.50, 0.26);
        float ruff = 0.072 * sin(atan(m.y, m.x) * 22.0) + 0.060 * sin(m.x * 31.0);
        float blob = 1.0 - smoothstep(0.35, 1.0, length(m) + ruff);
        float loops = 0.5 + 0.5 * cos(m.x * 9.5 + 1.2 * sin(m.y * 9.0));
        loops = loops * loops * loops;
        color = mix(color, mix(amber, pale, 0.35 + 0.5 * loops), blob * (0.24 + 0.36 * loops));
        // The near wall over it all. The dome gathers the light that falls on it from the surface.
        vec3 b = wall(o - V * (reach + qb) / qa, V, L, wide, high, e);
        b.z *= skin;
        float dome = smoothstep(-0.1, 1.05, dot(q, vec2(-0.42, 0.80)));
        color = mix(color, mix(amber, pale, 0.62) * mix(0.93, 0.80, dark), b.z * (0.10 + 0.34 * dome * dome));
        color = mix(color, rust * mix(0.95 + 0.25 * b.y, 0.55 + 0.75 * b.y, dark), b.z * b.x * 0.74);
        color = mix(color, pale, clamp(b.z * b.y * 0.74, 0.0, 0.96));
    }
    // Light that the jelly scatters into the water around it.
    float halo = exp(-max(length(q * vec2(0.92, 1.05) - vec2(0.0, 0.12)) - 0.85, 0.0) * 3.2);
    color += vec3(0.10, 0.075, 0.065) * (dark * halo);

    // Specks that drift in the light, at two depths.
    for (int i = 0; i < 2; i++) {
        float k = float(i);
        float many = i == 0 ? 13.0 : 6.0;
        float rows = i == 0 ? 624.0 : 452.0;    // how many go by until the clock begins again
        vec2 g = p * many + vec2(0.35 * sin(beat * 40.0 + k), rows * time / 6283.0);
        vec2 id = vec2(floor(g.x), mod(floor(g.y), rows));
        float h = hash2(id + 60.0 + k * 9.0);
        if (h > 0.70) {
            vec2 off = fract(g) - 0.25 - 0.5 * vec2(hash2(id + 5.0), hash2(id + 17.0));
            float size = (i == 0 ? 0.018 : 0.013) * (0.5 + 3.0 * (h - 0.70));
            float speck = 1.0 - smoothstep(size, size + many * px * 1.3, length(off));
            color = mix(color, mix(vec3(0.62, 0.72, 0.75), top * 1.5, dark), speck * 0.40 * smoothstep(-1.1, 0.5, p.y));
        }
    }
    return mix(color, abyss, (1.0 - smoothstep(-1.05, -0.05, p.y)) * mix(0.42, 0.50, dark));
}

// How much of the page is the theme's own toward the newest lines, over the log, with fade counted in.
float ground(float y) {
    return clamp(fade, 0.0, 1.0) * smoothstep(0.32, 0.80, y);
}

vec4 sk_main(vec2 xy) {
    vec4 under = vec4(sk_eval_content(xy));
    float y = xy.y / resolution.y;
    if (y > 0.80 && wallpaper < 0.5 && fade >= 1.0) return vec4(under);
    // Text and pictures are opaque, and Kolahal draws the page a step under opaque. The color test keeps
    // the soft edges of letters. Nothing is drawn over either.
    vec3 back = vec3(bg.rgb);
    float amount = (1.0 - clamp(length(under.rgb - back * under.a) * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, under.a));
    if (amount <= 0.0) return vec4(under);

    // A wide screen shows more of the water to both sides.
    float px = 1.0 / min(resolution.x, resolution.y * 0.62);
    vec3 color = paint(vec2(xy.x - 0.5 * resolution.x, 0.5 * resolution.y - xy.y) * px, px);
    if (wallpaper < 0.5) {
        // Behind text it keeps its shapes but not its contrast: never bright under light text or dark under
        // dark text. And it sinks into the page lower down.
        vec3 over = color - back;
        float l = abs(dot(over, vec3(0.30, 0.59, 0.11)));
        color = back + over * mix(0.60, 0.80, dark) / (1.0 + 1.7 * l);
        amount *= 1.0 - ground(y);
    }
    // Dither, last of all, so the long gradients have no steps: noise of one level of the screen to either side.
    color = mix(under.rgb, clamp(color, 0.0, 1.0), amount) + (hash2(xy) + hash2(xy + 41.0) - 1.0) / 255.0;
    float alpha = mix(under.a, 1.0, amount);
    return vec4(vec4(clamp(color, 0.0, alpha), alpha));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"earth": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Earth
// @description The Mediterranean and the Nile from space: city lights along the coasts at night, sea, sand and cloud by day
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.12.0
// @tags space, earth, night, battery
// @suits dark good, light good, wallpaper poor
// @param lights 0..100 = 80 City lights @follow battery
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
// @animated
// @fps 10
//
// The eye hangs high over the Nile and looks north: the river and its delta, the Sahara with its sand seas and
// old dark mountains, the Mediterranean, Europe, and the round edge with its thin line of air. The hour ('date')
// moves the edge of day as it really goes: noon over the Nile at noon, night at midnight. 'lights' is
// how many of the lamps burn; the great cities go out last. A storm turns off Libya, lightning flickers in the
// north, an aurora stands over the far edge at night, and a space station crosses in five minutes.
//
// The coasts are Natural Earth's (public domain), thinned to what this view can show; noise adds the small bays.
//
// What it costs: a pixel over the sky stops early. On the ball, the coast is kept in runs with a box around each,
// so a pixel measures only the edges near it. Sea skips the land and its lamps, and day skips the lamps.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform float time;
uniform vec4 date;
uniform float dark;
uniform float wallpaper;
uniform float lights;
uniform float fade;
uniform vec4 bg;
uniform vec4 fg;
uniform vec4 accent;
uniform vec4 warn;
uniform vec4 good;
const float TAU = 6.2831853;
const float DEG = 57.29578;

// The place the eye hangs over and the one it looks at (longitude, latitude), how far it is from the middle of
// the ball, its lens, how far down the picture it aims, how it tilts its head, and the latitude the sun stands over.
const vec2 EYE = vec2(27.5, 20.0);
const vec2 LOOK = vec2(23.0, 36.5);
const float ALT = 1.85;
const float LENS = 2.1;
const float DROP = 0.46;
const float ROLL = 0.22;
const float SUN = 9.0;
const vec2 MOON = vec2(14.0, 47.0);
const vec2 STORM = vec2(18.3, 34.1);

// A number from 0 to 1 that looks random for each p (Dave Hoskins' hash without sine)0.0
float hash2(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Smooth noise: its value, 0 to 1, and in y and z how steeply it rises along x and y. The slope comes at
// the price of the value alone, and slopes are what light needs to show a mountain or a cloud.
vec3 noise3(vec2 p) {
    vec2 i = floor(p);
    vec2 f = p - i;
    vec2 u = f * f * (3.0 - 2.0 * f);
    float a = hash2(i);
    float b = hash2(i + vec2(1.0, 0.0)) - a;
    float c = hash2(i + vec2(0.0, 1.0)) - a;
    float e = hash2(i + vec2(1.0, 1.0)) - a - b - c;
    return vec3(a + b * u.x + c * u.y + e * u.x * u.y, 6.0 * f * (1.0 - f) * (vec2(b, c) + e * u.yx));
}

float fall(float a, float b, float x) {
    return 1.0 - smoothstep(a, b, x);
}

// The place at a longitude and latitude, in degrees, on a ball of radius 1.0
vec3 onBall(vec2 a) {
    a /= DEG;
    return vec3(cos(a.y) * sin(a.x), sin(a.y), cos(a.y) * cos(a.x));
}

float box(vec2 q, vec2 b) {
    q = abs(q) - b;
    return max(q.x, q.y);
}

// The coast is made of runs of up to 16 edges, each with the box around it. s holds the squared distance to the
// nearest edge so far, and 1 or -1 for land or sea. True if the run must be measured edge by edge: the pixel is in
// its box or near it. If not, it can only change land to sea by crossing the whole run once: ends.x and
// ends.y are the latitudes where the run starts and stops.
bool reach(vec2 q, float k, vec4 frame, vec2 ends, inout vec2 s) {
    vec2 o = max(max(frame.xy - q, q - frame.zw), 0.0) * vec2(k, 1.0);
    if (dot(o, o) < s.x) return true;
    if (q.x < frame.x && (ends.x >= q.y) != (ends.y >= q.y)) s.y = -s.y;
    return false;
}

// Four edges of a coast at once: four points, and the first one of the next four. k is how wide a degree of
// longitude is against one of latitude.
vec2 edges(vec2 q, float k, vec2 s, vec4 x, vec4 y, vec2 next) {
    x = (x - q.x) * k;
    y -= q.y;
    vec4 x1 = vec4(x.yzw, (next.x - q.x) * k);
    vec4 y1 = vec4(y.yzw, next.y - q.y);
    vec4 dx = x1 - x;
    vec4 dy = y1 - y;
    vec4 h = clamp(-(x * dx + y * dy) / max(dx * dx + dy * dy, 0.000001), 0.0, 1.0);
    vec4 rx = x + h * dx;
    vec4 ry = y + h * dy;
    vec4 r = rx * rx + ry * ry;
    vec4 crossed = abs(step(0.0, y) - step(0.0, y1)) * step(0.0, (x * dy - y * dx) * dy);
    float odd = mod(dot(crossed, vec4(1.0)), 2.0);
    return vec2(min(s.x, min(min(r.x, r.y), min(r.z, r.w))), s.y * (1.0 - 2.0 * odd));
}

// The squared distances to four lines, each from (ax, ay) to (bx, by)0.0
vec4 lines(vec2 q, float k, vec4 ax, vec4 ay, vec4 bx, vec4 by) {
    vec4 dx = (bx - ax) * k;
    vec4 dy = by - ay;
    vec4 x = (q.x - ax) * k;
    vec4 y = q.y - ay;
    vec4 h = clamp((x * dx + y * dy) / max(dx * dx + dy * dy, 0.000001), 0.0, 1.0);
    x -= h * dx;
    y -= h * dy;
    return x * x + y * y;
}

float least(vec4 a) {
    return min(min(a.x, a.y), min(a.z, a.w));
}

// Mountains: ridges in ridges. The height, about 0 to 1, and its slopes. An octave goes before it is finer than a pixel.
vec3 ridges(vec2 p, float px) {
    vec3 sum = vec3(0.0);
    float a = 0.50;
    float f = 1.0;
    float w = 1.0;
    for (int i = 0; i < 4; i++) {
        float v = a * w * fall(0.22, 0.60, px * f);
        if (v > 0.004) {
            vec3 n = noise3(p * f + float(i) * 17.3);
            float t = 2.0 * n.x - 1.0;
            float r = 1.0 - abs(t);
            // Half a sharp crest, float a plain slope: crests alone would close into rings, like craters. Steep
            // ground gets less of the finer octaves, so valley floors and crests keep the detail.
            sum += v * vec3(0.45 * r * r + 0.55 * n.x, (1.35 - 1.8 * r * sign(t)) * n.yz);
            w = 1.0 / (1.0 + 0.9 * dot(sum.yz, sum.yz));
        }
        a *= 0.62;
        f *= 2.13;
        p = vec2(0.8 * p.x - 0.6 * p.y, 0.6 * p.x + 0.8 * p.y);
        // The slopes are turned with the place, so the light stays where it is.
        sum.yz = vec2(0.8 * sum.y - 0.6 * sum.z, 0.6 * sum.y + 0.8 * sum.z);
    }
    // Four turns of 36.87 degrees, undone.
    return vec3(sum.x, -0.8432 * sum.y + 0.5376 * sum.z, -0.5376 * sum.y - 0.8432 * sum.z);
}

// How far it is to the shore, in degrees, up to 1.6: above 0 on land.
float coast(vec2 q, float k) {
    vec2 s = vec2(2.56, -1.0);
    if (reach(q, k, vec4(5.01, 1.33, 103.48, 72.96), vec2(59.32, 17.04), s)) {
        if (reach(q, k, vec4(5.17, 55.4, 18.62, 59.76), vec2(59.32, 59.16), s)) {
            s = edges(q, k, s, vec4(18.13, 18.62, 16.21, 16.92), vec4(59.32, 59.33, 58.64, 58.49), vec2(16.35, 56.71));
            s = edges(q, k, s, vec4(16.35, 14.17, 12.89, 12.47), vec4(56.71, 55.4, 55.41, 56.29), vec2(12.88, 56.62));
            s = edges(q, k, s, vec4(12.88, 11.25, 11.39, 10.83), vec4(56.62, 58.37, 59.07, 59.18), vec2(10.6, 59.76));
            s = edges(q, k, s, vec4(10.6, 7.88, 5.59, 6.4), vec4(59.76, 58.08, 58.62, 59.56), vec2(5.17, 59.16));
        }
        if (reach(q, k, vec4(5.01, 59.16, 41.35, 71.04), vec2(59.16, 67.12), s)) {
            s = edges(q, k, s, vec4(5.17, 5.24, 7.0, 5.15), vec4(59.16, 59.56, 60.51, 59.64), vec2(5.01, 61.04));
            s = edges(q, k, s, vec4(5.01, 7.44, 5.11, 6.73), vec4(61.04, 61.43, 61.19, 61.87), vec2(5.14, 62.16));
            s = edges(q, k, s, vec4(5.14, 10.76, 11.46, 9.57), vec4(62.16, 63.46, 64.0, 63.71), vec2(15.69, 67.52));
            s = edges(q, k, s, vec4(15.69, 14.8, 19.64, 28.14), vec4(67.52, 67.81, 69.42, 71.04), vec2(41.35, 67.12));
        }
        if (reach(q, k, vec4(31.9, 1.33, 103.48, 72.96), vec2(67.12, 8.15), s)) {
            s = edges(q, k, s, vec4(41.35, 31.9, 37.37, 36.53), vec4(67.12, 67.16, 63.82, 64.94), vec2(44.1, 66.01));
            s = edges(q, k, s, vec4(44.1, 43.33, 68.5, 69.39), vec4(66.01, 68.67, 68.35, 72.96), vec2(78.92, 67.59));
            s = edges(q, k, s, vec4(78.92, 74.86, 83.08, 103.48), vec4(67.59, 72.84, 70.09, 1.33), vec2(92.01, 21.52));
            s = edges(q, k, s, vec4(92.01, 90.6, 84.1, 79.41), vec4(21.52, 23.59, 18.29, 9.19), vec2(77.3, 8.15));
        }
        if (reach(q, k, vec4(47.72, 8.15, 77.3, 30.51), vec2(8.15, 29.39), s)) {
            s = edges(q, k, s, vec4(77.3, 72.81, 70.88, 68.97), vec4(8.15, 22.23, 20.71, 22.29), vec2(70.49, 23.09));
            s = edges(q, k, s, vec4(70.49, 69.66, 68.82, 66.43), vec4(23.09, 22.76, 23.05, 25.58), vec2(61.41, 25.1));
            s = edges(q, k, s, vec4(61.41, 57.33, 56.73, 54.76), vec4(25.1, 25.79, 27.13, 26.51), vec2(53.71, 26.73));
            s = edges(q, k, s, vec4(53.71, 51.28, 50.07, 49.0), vec4(26.73, 28.13, 30.2, 30.51), vec2(47.72, 29.39));
        }
        if (reach(q, k, vec4(47.72, 17.04, 59.82, 29.39), vec2(29.39, 17.04), s)) {
            s = edges(q, k, s, vec4(47.72, 50.15, 50.8, 51.0), vec4(29.39, 26.66, 24.79, 25.98), vec2(51.54, 25.9));
            s = edges(q, k, s, vec4(51.54, 51.31, 52.12, 54.15), vec4(25.9, 24.34, 23.97, 24.17), vec2(56.41, 26.35));
            s = edges(q, k, s, vec4(56.41, 56.91, 58.58, 59.82), vec4(26.35, 24.15, 23.64, 22.51), vec2(59.37, 21.5));
            s = edges(q, k, s, vec4(59.37, 57.86, 57.81, 55.48), vec4(21.5, 20.24, 19.02, 17.84), vec2(55.06, 17.04));
        }
    }
    if (reach(q, k, vec4(11.75, -34.75, 55.06, 29.93), vec2(17.04, -5.86), s)) {
        if (reach(q, k, vec4(34.62, 12.7, 55.06, 29.56), vec2(17.04, 29.56), s)) {
            s = edges(q, k, s, vec4(55.06, 52.58, 52.22, 48.67), vec4(17.04, 16.47, 15.66, 14.05), vec2(45.66, 13.34));
            s = edges(q, k, s, vec4(45.66, 45.04, 43.49, 42.66), vec4(13.34, 12.82, 12.7, 15.23), vec2(42.7, 16.74));
            s = edges(q, k, s, vec4(42.7, 40.76, 39.28, 39.01), vec4(16.74, 19.76, 20.97, 22.77), vec2(37.54, 24.29));
            s = edges(q, k, s, vec4(37.54, 36.25, 35.18, 34.62), vec4(24.29, 26.59, 28.03, 28.06), vec2(34.97, 29.56));
        }
        if (reach(q, k, vec4(32.36, 12.37, 43.35, 29.93), vec2(29.56, 12.37), s)) {
            s = edges(q, k, s, vec4(34.97, 34.22, 33.25, 32.47), vec4(29.56, 27.76, 28.57, 29.93), vec2(32.36, 29.63));
            s = edges(q, k, s, vec4(32.36, 32.66, 33.55, 33.96), vec4(29.63, 28.93, 27.9, 26.65), vec2(35.48, 24.15));
            s = edges(q, k, s, vec4(35.48, 35.7, 36.83, 37.26), vec4(24.15, 22.95, 22.1, 21.11), vec2(37.47, 18.82));
            s = edges(q, k, s, vec4(37.47, 38.57, 39.51, 41.18), vec4(18.82, 18.07, 15.53, 14.62), vec2(43.35, 12.37));
        }
        if (reach(q, k, vec4(38.82, -7.02, 51.38, 12.37), vec2(12.37, -7.02), s)) {
            s = edges(q, k, s, vec4(43.35, 42.54, 43.16, 44.28), vec4(12.37, 11.5, 11.57, 10.47), vec2(44.94, 10.44));
            s = edges(q, k, s, vec4(44.94, 49.39, 50.79, 51.25), vec4(10.44, 11.34, 11.98, 11.83), vec2(51.03, 10.44));
            s = edges(q, k, s, vec4(51.03, 51.38, 50.93, 49.05), vec4(10.44, 10.39, 10.34, 6.17), vec2(47.51, 3.97));
            s = edges(q, k, s, vec4(47.51, 41.39, 40.22, 38.82), vec4(3.97, -1.87, -2.69, -5.88), vec2(39.55, -7.02));
        }
        if (reach(q, k, vec4(15.72, -34.75, 40.84, -7.02), vec2(-7.02, -27.97), s)) {
            s = edges(q, k, s, vec4(39.55, 39.3, 39.73, 40.61), vec4(-7.02, -8.44, -10.0, -10.66), vec2(40.84, -14.79));
            s = edges(q, k, s, vec4(40.84, 39.84, 34.65, 35.54), vec4(-14.79, -16.44, -19.7, -22.3), vec2(35.44, -24.17));
            s = edges(q, k, s, vec4(35.44, 32.79, 32.29, 28.45), vec4(-24.17, -25.64, -28.62, -32.62), vec2(23.27, -34.08));
            s = edges(q, k, s, vec4(23.27, 19.63, 17.88, 18.33), vec4(-34.08, -34.75, -32.96, -32.5), vec2(15.72, -27.97));
        }
        if (reach(q, k, vec4(11.75, -27.97, 15.72, -5.86), vec2(-27.97, -5.86), s)) {
            s = edges(q, k, s, vec4(15.72, 14.97, 14.5, 14.46), vec4(-27.97, -26.32, -24.2, -22.45), vec2(11.78, -18.0));
            s = edges(q, k, s, vec4(11.78, 11.75, 12.02, 12.55), vec4(-18.0, -15.83, -15.51, -13.44), vec2(12.98, -12.78));
            s = edges(q, k, s, vec4(12.98, 13.6, 13.79, 13.83), vec4(-12.78, -12.29, -11.81, -10.93), vec2(13.0, -9.05));
            s = edges(q, k, s, vec4(13.0, 13.36, 13.38, 12.28), vec4(-9.05, -8.69, -8.37, -6.12), vec2(13.07, -5.86));
        }
    }
    if (reach(q, k, vec4(-17.54, -6.0, 13.07, 37.34), vec2(-5.86, 37.07), s)) {
        if (reach(q, k, vec4(8.7, -6.0, 13.07, 0.55), vec2(-5.86, 0.55), s)) {
            s = edges(q, k, s, vec4(13.07, 12.45, 12.24, 11.78), vec4(-5.86, -6.0, -5.81, -4.57), vec2(9.72, -2.47));
            s = edges(q, k, s, vec4(9.72, 10.06, 9.62, 9.04), vec4(-2.47, -2.55, -2.37, -1.31), vec2(9.52, -1.6));
            s = edges(q, k, s, vec4(9.52, 9.06, 8.7, 8.95), vec4(-1.6, -1.3, -0.59, -0.69), vec2(9.3, -0.35));
            s = edges(q, k, s, vec4(9.3, 9.35, 9.8, 10.0), vec4(-0.35, 0.34, 0.04, 0.19), vec2(9.32, 0.55));
        }
        if (reach(q, k, vec4(8.25, 0.55, 9.95, 4.92), vec2(0.55, 4.92), s)) {
            s = edges(q, k, s, vec4(9.32, 9.62, 9.6, 9.39), vec4(0.55, 0.58, 1.05, 1.14), vec2(9.81, 1.93));
            s = edges(q, k, s, vec4(9.81, 9.95, 9.56, 9.74), vec4(1.93, 3.08, 3.8, 3.85), vec2(9.69, 4.06));
            s = edges(q, k, s, vec4(9.69, 9.48, 9.43, 9.0), vec4(4.06, 4.07, 3.92, 4.09), vec2(8.92, 4.55));
            s = edges(q, k, s, vec4(8.92, 8.66, 8.57, 8.57), vec4(4.55, 4.67, 4.53, 4.75), vec2(8.25, 4.92));
        }
        if (reach(q, k, vec4(5.2, 4.29, 8.29, 5.61), vec2(4.92, 5.61), s)) {
            s = edges(q, k, s, vec4(8.25, 8.29, 7.28, 7.08), vec4(4.92, 4.56, 4.55, 4.72), vec2(7.15, 4.51));
            s = edges(q, k, s, vec4(7.15, 6.92, 6.77, 6.86), vec4(4.51, 4.39, 4.72, 4.37), vec2(6.58, 4.48));
            s = edges(q, k, s, vec4(6.58, 6.55, 6.27, 6.08), vec4(4.48, 4.34, 4.43, 4.29), vec2(5.49, 4.84));
            s = edges(q, k, s, vec4(5.49, 5.37, 5.55, 5.2), vec4(4.84, 5.34, 5.47, 5.53), vec2(5.46, 5.61));
        }
        if (reach(q, k, vec4(-17.54, 4.37, 5.46, 29.06), vec2(5.61, 29.06), s)) {
            s = edges(q, k, s, vec4(5.46, 5.11, 4.43, 3.49), vec4(5.61, 5.64, 6.35, 6.41), vec2(3.75, 6.58));
            s = edges(q, k, s, vec4(3.75, 1.31, -2.0, -3.2), vec4(6.58, 6.15, 4.76, 5.35), vec2(-7.66, 4.37));
            s = edges(q, k, s, vec4(-7.66, -12.49, -16.71, -16.75), vec4(4.37, 7.39, 12.35, 13.43), vec2(-15.43, 13.47));
            s = edges(q, k, s, vec4(-15.43, -17.54, -16.93, -12.95), vec4(13.47, 14.76, 21.9, 27.91), vec2(-10.49, 29.06));
        }
        if (reach(q, k, vec4(-10.49, 29.06, 11.05, 37.34), vec2(29.06, 37.07), s)) {
            s = edges(q, k, s, vec4(-10.49, -9.25, -5.92, -5.28), vec4(29.06, 32.57, 35.79, 35.9), vec2(-4.63, 35.21));
            s = edges(q, k, s, vec4(-4.63, -1.91, 1.97, 3.78), vec4(35.21, 35.09, 36.57, 36.9), vec2(4.76, 36.9));
            s = edges(q, k, s, vec4(4.76, 5.3, 6.49, 7.91), vec4(36.9, 36.65, 37.09, 36.86), vec2(9.69, 37.34));
            s = edges(q, k, s, vec4(9.69, 9.83, 10.2, 10.41), vec4(37.34, 37.14, 37.21, 36.73), vec2(11.05, 37.07));
        }
    }
    if (reach(q, k, vec4(10.06, 30.29, 41.41, 42.06), vec2(37.07, 41.42), s)) {
        if (reach(q, k, vec4(10.06, 30.29, 20.01, 37.07), vec2(37.07, 30.8), s)) {
            s = edges(q, k, s, vec4(11.05, 10.48, 11.12, 10.06), vec4(37.07, 36.18, 35.24, 34.21), vec2(10.31, 33.73));
            s = edges(q, k, s, vec4(10.31, 10.71, 10.72, 10.96), vec4(33.73, 33.69, 33.51, 33.63), vec2(11.2, 33.25));
            s = edges(q, k, s, vec4(11.2, 12.28, 13.28, 15.18), vec4(33.25, 32.86, 32.91, 32.39), vec2(15.71, 31.43));
            s = edges(q, k, s, vec4(15.71, 17.83, 18.94, 19.59), vec4(31.43, 30.93, 30.29, 30.41), vec2(20.01, 30.8));
        }
        if (reach(q, k, vec4(19.93, 30.8, 32.14, 32.94), vec2(30.8, 31.09), s)) {
            s = edges(q, k, s, vec4(20.01, 20.15, 19.93, 20.12), vec4(30.8, 31.08, 31.82, 32.22), vec2(21.64, 32.94));
            s = edges(q, k, s, vec4(21.64, 23.09, 23.29, 24.88), vec4(32.94, 32.62, 32.21, 31.98), vec2(25.23, 31.53));
            s = edges(q, k, s, vec4(25.23, 26.77, 29.07, 31.08), vec4(31.53, 31.47, 30.83, 31.6), vec2(31.89, 31.54));
            s = edges(q, k, s, vec4(31.89, 32.14, 31.89, 31.77), vec4(31.54, 31.34, 31.48, 31.29), vec2(32.1, 31.09));
        }
        if (reach(q, k, vec4(30.45, 31.07, 36.18, 36.91), vec2(31.09, 36.27), s)) {
            s = edges(q, k, s, vec4(32.1, 32.25, 32.6, 33.9), vec4(31.09, 31.29, 31.07, 31.18), vec2(34.48, 31.59));
            s = edges(q, k, s, vec4(34.48, 35.65, 35.98, 35.81), vec4(31.59, 34.25, 34.55, 36.31), vec2(36.18, 36.81));
            s = edges(q, k, s, vec4(36.18, 36.05, 35.39, 34.7), vec4(36.81, 36.91, 36.58, 36.82), vec2(33.69, 36.18));
            s = edges(q, k, s, vec4(33.69, 32.79, 31.24, 30.64), vec4(36.18, 36.04, 36.82, 36.87), vec2(30.45, 36.27));
        }
        if (reach(q, k, vec4(26.29, 36.16, 30.45, 39.29), vec2(36.27, 39.29), s)) {
            s = edges(q, k, s, vec4(30.45, 29.69, 29.22, 28.97), vec4(36.27, 36.16, 36.32, 36.72), vec2(27.54, 36.68));
            s = edges(q, k, s, vec4(27.54, 28.24, 27.26, 27.54), vec4(36.68, 37.03, 36.98, 37.16), vec2(27.07, 37.66));
            s = edges(q, k, s, vec4(27.07, 27.23, 26.29, 26.44), vec4(37.66, 37.98, 38.28, 38.64), vec2(26.67, 38.34));
            s = edges(q, k, s, vec4(26.67, 27.14, 26.76, 27.01), vec4(38.34, 38.45, 38.71, 38.89), vec2(26.68, 39.29));
        }
        if (reach(q, k, vec4(26.1, 39.29, 41.41, 42.06), vec2(39.29, 41.42), s)) {
            s = edges(q, k, s, vec4(26.68, 26.9, 26.1, 26.18), vec4(39.29, 39.55, 39.52, 39.99), vec2(26.74, 40.4));
            s = edges(q, k, s, vec4(26.74, 29.01, 28.79, 29.85), vec4(40.4, 40.39, 40.53, 40.76), vec2(29.11, 40.94));
            s = edges(q, k, s, vec4(29.11, 29.15, 31.25, 33.38), vec4(40.94, 41.22, 41.11, 42.02), vec2(35.01, 42.06));
            s = edges(q, k, s, vec4(35.01, 36.41, 38.38, 40.27), vec4(42.06, 41.27, 40.92, 40.96), vec2(41.41, 41.42));
        }
    }
    if (reach(q, k, vec4(21.12, 36.45, 41.76, 47.27), vec2(41.42, 38.33), s)) {
        if (reach(q, k, vec4(34.85, 41.42, 41.76, 47.27), vec2(41.42, 45.7), s)) {
            s = edges(q, k, s, vec4(41.41, 41.76, 41.42, 36.63), vec4(41.42, 41.97, 42.74, 45.15), vec2(36.87, 45.43));
            s = edges(q, k, s, vec4(36.87, 37.65, 37.93, 38.49), vec4(45.43, 45.38, 46.0, 46.09), vec2(37.77, 46.64));
            s = edges(q, k, s, vec4(37.77, 38.5, 39.27, 39.2), vec4(46.64, 46.66, 47.04, 47.27), vec2(35.83, 46.62));
            s = edges(q, k, s, vec4(35.83, 35.01, 35.23, 34.85), vec4(46.62, 46.11, 46.44, 46.19), vec2(35.02, 45.7));
        }
        if (reach(q, k, vec4(31.55, 44.39, 36.58, 47.21), vec2(45.7, 46.65), s)) {
            s = edges(q, k, s, vec4(35.02, 35.46, 36.58, 36.39), vec4(45.7, 45.32, 45.39, 45.07), vec2(35.47, 45.1));
            s = edges(q, k, s, vec4(35.47, 33.91, 33.45, 33.56), vec4(45.1, 44.39, 44.55, 45.1), vec2(32.51, 45.4));
            s = edges(q, k, s, vec4(32.51, 33.59, 31.83, 32.01), vec4(45.4, 46.1, 46.28, 46.43), vec2(31.55, 46.55));
            s = edges(q, k, s, vec4(31.55, 32.58, 32.04, 31.76), vec4(46.55, 46.62, 46.64, 47.21), vec2(31.87, 46.65));
        }
        if (reach(q, k, vec4(24.48, 40.08, 31.87, 46.65), vec2(46.65, 40.95), s)) {
            s = edges(q, k, s, vec4(31.87, 30.8, 30.22, 29.63), vec4(46.65, 46.55, 45.87, 45.72), vec2(29.56, 44.84));
            s = edges(q, k, s, vec4(29.56, 28.93, 28.56, 28.13), vec4(44.84, 44.97, 43.5, 43.4), vec2(27.89, 42.75));
            s = edges(q, k, s, vec4(27.89, 27.48, 28.2, 29.06), vec4(42.75, 42.47, 41.55, 41.23), vec2(28.96, 41.01));
            s = edges(q, k, s, vec4(28.96, 27.5, 26.2, 26.79), vec4(41.01, 40.97, 40.08, 40.63), vec2(24.48, 40.95));
        }
        if (reach(q, k, vec4(22.57, 38.27, 24.48, 40.95), vec2(40.95, 38.27), s)) {
            s = edges(q, k, s, vec4(24.48, 23.76, 23.87, 24.34), vec4(40.95, 40.75, 40.42, 40.15), vec2(23.73, 40.33));
            s = edges(q, k, s, vec4(23.73, 23.95, 23.43, 23.63), vec4(40.33, 39.97, 40.26, 39.92), vec2(22.9, 40.4));
            s = edges(q, k, s, vec4(22.9, 22.92, 22.63, 22.59), vec4(40.4, 40.59, 40.5, 40.04), vec2(23.33, 39.17));
            s = edges(q, k, s, vec4(23.33, 22.92, 23.07, 22.57), vec4(39.17, 39.31, 39.04, 38.87), vec2(23.97, 38.27));
        }
        if (reach(q, k, vec4(21.12, 36.45, 24.06, 38.33), vec2(38.27, 38.33), s)) {
            s = edges(q, k, s, vec4(23.97, 24.06, 23.97, 23.5), vec4(38.27, 37.82, 37.68, 38.03), vec2(23.04, 37.88));
            s = edges(q, k, s, vec4(23.04, 23.49, 23.16, 22.73), vec4(37.88, 37.44, 37.33, 37.54), vec2(23.16, 36.45));
            s = edges(q, k, s, vec4(23.16, 22.72, 22.43, 22.08), vec4(36.45, 36.79, 36.48, 37.03), vec2(21.89, 36.74));
            s = edges(q, k, s, vec4(21.89, 21.58, 21.68, 21.12), vec4(36.74, 37.08, 37.39, 37.89), vec2(21.82, 38.33));
        }
    }
    if (reach(q, k, vec4(-9.18, 36.03, 23.15, 51.39), vec2(38.33, 51.39), s)) {
        if (reach(q, k, vec4(15.19, 37.96, 23.15, 44.17), vec2(38.33, 44.17), s)) {
            s = edges(q, k, s, vec4(21.82, 22.92, 23.15, 22.42), vec4(38.33, 37.96, 38.18, 38.44), vec2(21.11, 38.38));
            s = edges(q, k, s, vec4(21.11, 20.77, 21.12, 20.3), vec4(38.38, 38.87, 39.03, 39.33), vec2(19.85, 40.04));
            s = edges(q, k, s, vec4(19.85, 19.32, 19.58, 18.65), vec4(40.04, 40.41, 41.79, 42.44), vec2(17.05, 43.01));
            s = edges(q, k, s, vec4(17.05, 17.72, 16.9, 15.99), vec4(43.01, 42.85, 43.39, 43.52), vec2(15.19, 44.17));
        }
        if (reach(q, k, vec4(12.27, 39.82, 18.49, 45.77), vec2(44.17, 40.28), s)) {
            s = edges(q, k, s, vec4(15.19, 15.47, 14.55, 13.86), vec4(44.17, 44.27, 45.3, 44.84), vec2(13.63, 45.77));
            s = edges(q, k, s, vec4(13.63, 12.27, 12.4, 13.56), vec4(45.77, 45.45, 44.22, 43.57), vec2(14.01, 42.69));
            s = edges(q, k, s, vec4(14.01, 14.54, 15.17, 16.16), vec4(42.69, 42.24, 41.93, 41.9), vec2(15.9, 41.51));
            s = edges(q, k, s, vec4(15.9, 17.95, 18.49, 18.34), vec4(41.51, 40.66, 40.1, 39.82), vec2(17.87, 40.28));
        }
        if (reach(q, k, vec4(13.09, 37.94, 17.87, 41.24), vec2(40.28, 41.24), s)) {
            s = edges(q, k, s, vec4(17.87, 16.93, 16.52, 17.11), vec4(40.28, 40.46, 39.75, 39.38), vec2(17.17, 39.0));
            s = edges(q, k, s, vec4(17.17, 16.62, 16.06, 15.65), vec4(39.0, 38.8, 37.94, 38.03), vec2(16.21, 38.94));
            s = edges(q, k, s, vec4(16.21, 15.69, 14.95, 14.77), vec4(38.94, 39.99, 40.24, 40.67), vec2(14.34, 40.6));
            s = edges(q, k, s, vec4(14.34, 14.46, 14.04, 13.73), vec4(40.6, 40.73, 40.81, 41.24), vec2(13.09, 41.24));
        }
        if (reach(q, k, vec4(-9.0, 36.03, 13.09, 44.41), vec2(41.24, 37.03), s)) {
            s = edges(q, k, s, vec4(13.09, 11.64, 11.14, 10.51), vec4(41.24, 42.29, 42.39, 42.97), vec2(10.19, 43.95));
            s = edges(q, k, s, vec4(10.19, 8.93, 6.12, 3.91), vec4(43.95, 44.41, 43.07, 43.56), vec2(3.05, 42.92));
            s = edges(q, k, s, vec4(3.05, 3.25, 1.03, 0.04), vec4(42.92, 41.94, 41.06, 40.01), vec2(0.2, 38.76));
            s = edges(q, k, s, vec4(0.2, -2.19, -5.63, -6.86), vec4(38.76, 36.75, 36.03, 37.28), vec2(-9.0, 37.03));
        }
        if (reach(q, k, vec4(-9.18, 37.03, 4.23, 51.39), vec2(37.03, 51.39), s)) {
            s = edges(q, k, s, vec4(-9.0, -9.18, -7.7, -1.99), vec4(37.03, 43.17, 43.76, 43.35), vec2(-1.08, 45.53));
            s = edges(q, k, s, vec4(-1.08, -0.55, -1.2, -1.15), vec4(45.53, 45.0, 45.71, 46.31), vec2(-2.09, 46.87));
            s = edges(q, k, s, vec4(-2.09, -1.74, -4.31, -4.72), vec4(46.87, 47.22, 47.82, 48.54), vec2(-1.38, 48.65));
            s = edges(q, k, s, vec4(-1.38, -1.86, 0.42, 1.77), vec4(48.65, 49.68, 49.45, 50.94), vec2(4.23, 51.39));
        }
    }
    if (reach(q, k, vec4(3.45, 51.39, 30.17, 65.86), vec2(51.39, 59.32), s)) {
        if (reach(q, k, vec4(3.45, 51.39, 9.78, 57.11), vec2(51.39, 57.11), s)) {
            s = edges(q, k, s, vec4(4.23, 3.45, 4.27, 4.03), vec4(51.39, 51.54, 51.47, 51.93), vec2(5.53, 53.27));
            s = edges(q, k, s, vec4(5.53, 7.63, 8.5, 8.62), vec4(53.27, 53.7, 53.39, 53.88), vec2(9.78, 53.55));
            s = edges(q, k, s, vec4(9.78, 8.64, 8.96, 8.62), vec4(53.55, 54.29, 54.54, 55.42), vec2(8.13, 55.6));
            s = edges(q, k, s, vec4(8.13, 8.16, 9.25, 8.27), vec4(55.6, 56.61, 57.01, 56.75), vec2(8.62, 57.11));
        }
        if (reach(q, k, vec4(8.62, 53.64, 21.11, 57.74), vec2(57.11, 54.98), s)) {
            s = edges(q, k, s, vec4(8.62, 10.61, 10.28, 10.89), vec4(57.11, 57.74, 56.62, 56.36), vec2(9.45, 55.04));
            s = edges(q, k, s, vec4(9.45, 10.02, 9.87, 11.01), vec4(55.04, 54.67, 54.47, 54.38), vec2(10.85, 54.01));
            s = edges(q, k, s, vec4(10.85, 11.4, 13.03, 14.58), vec4(54.01, 53.94, 54.41, 53.64), vec2(13.82, 54.09));
            s = edges(q, k, s, vec4(13.82, 18.09, 19.41, 21.11), vec4(54.09, 54.84, 54.39, 55.62), vec2(20.59, 54.98));
        }
        if (reach(q, k, vec4(20.59, 54.94, 30.17, 65.86), vec2(54.98, 65.86), s)) {
            s = edges(q, k, s, vec4(20.59, 21.19, 21.03, 21.73), vec4(54.98, 54.94, 56.64, 57.57), vec2(22.55, 57.72));
            s = edges(q, k, s, vec4(22.55, 23.65, 24.38, 24.53), vec4(57.72, 56.97, 57.25, 58.35), vec2(23.77, 58.36));
            s = edges(q, k, s, vec4(23.77, 23.49, 30.17, 28.51), vec4(58.36, 59.2, 59.96, 60.68), vec2(23.02, 59.82));
            s = edges(q, k, s, vec4(23.02, 21.44, 21.14, 25.35), vec4(59.82, 60.6, 62.74, 65.48), vec2(22.4, 65.86));
        }
        if (reach(q, k, vec4(17.25, 59.32, 22.4, 65.86), vec2(65.86, 59.32), s)) {
            s = edges(q, k, s, vec4(22.4, 20.76, 17.38, 17.25), vec4(65.86, 63.87, 62.46, 60.7), vec2(18.99, 59.83));
            s = edges(q, k, s, vec4(18.99, 18.13, 18.13, 18.13), vec4(59.83, 59.32, 59.32, 59.32), vec2(18.13, 59.32));
        }
    }
    if (reach(q, k, vec4(-5.62, 50.05, 1.66, 58.43), vec2(58.43, 51.71), s)) {
        s = edges(q, k, s, vec4(-3.1, -4.13, -1.78, -3.79), vec4(58.43, 57.58, 57.47, 56.1), vec2(-1.66, 55.57));
        s = edges(q, k, s, vec4(-1.66, -1.23, -0.08, -0.66), vec4(55.57, 54.7, 54.12, 53.72), vec2(0.27, 53.34));
        s = edges(q, k, s, vec4(0.27, 0.05, 1.66, 0.42), vec4(53.34, 52.91, 52.75, 51.47), vec2(1.4, 51.18));
        s = edges(q, k, s, vec4(1.4, -5.62, -2.43, -3.29), vec4(51.18, 50.05, 51.74, 51.39), vec2(-5.12, 51.71));
    }
    if (reach(q, k, vec4(-6.13, 51.71, -2.75, 58.57), vec2(51.71, 58.43), s)) {
        s = edges(q, k, s, vec4(-5.12, -4.33, -2.75, -2.87), vec4(51.71, 53.11, 53.31, 54.18), vec2(-3.17, 54.13));
        s = edges(q, k, s, vec4(-3.17, -3.59, -3.04, -4.91), vec4(54.13, 54.56, 54.95, 54.69), vec2(-4.8, 56.16));
        s = edges(q, k, s, vec4(-4.8, -5.77, -5.19, -6.13), vec4(56.16, 55.36, 56.76, 56.71), vec2(-5.02, 58.57));
        s = edges(q, k, s, vec4(-5.02, -3.1, -3.1, -3.1), vec4(58.57, 58.43, 58.43, 58.43), vec2(-3.1, 58.43));
    }
    if (reach(q, k, vec4(46.72, 36.61, 54.7, 46.88), vec2(46.88, 44.53), s)) {
        s = edges(q, k, s, vec4(50.58, 48.05, 47.46, 46.72), vec4(46.88, 45.72, 45.68, 44.45), vec2(50.37, 40.28));
        s = edges(q, k, s, vec4(50.37, 49.55, 48.96, 49.08), vec4(40.28, 40.19, 39.08, 37.67), vec2(51.76, 36.61));
        s = edges(q, k, s, vec4(51.76, 53.97, 52.94, 54.7), vec4(36.61, 36.82, 41.04, 41.07), vec2(53.16, 42.09));
        s = edges(q, k, s, vec4(53.16, 52.85, 52.6, 50.25), vec4(42.09, 41.2, 42.76, 44.41), vec2(51.54, 44.53));
    }
    s = edges(q, k, s, vec4(51.54, 51.42, 53.2, 53.14), vec4(44.53, 45.36, 45.33, 46.74), vec2(50.58, 46.88));
    if (reach(q, k, vec4(31.09, 21.61, 33.01, 23.99), vec2(22.68, 22.68), s)) {
        s = edges(q, k, s, vec4(32.17, 31.49, 31.09, 31.78), vec4(22.68, 22.16, 21.61, 22.48), vec2(31.68, 22.63));
        s = edges(q, k, s, vec4(31.68, 32.5, 32.86, 32.84), vec4(22.63, 22.76, 23.34, 23.48), vec2(32.6, 23.5));
        s = edges(q, k, s, vec4(32.6, 32.83, 32.88, 33.01), vec4(23.5, 23.62, 23.99, 23.24), vec2(32.86, 23.12));
        s = edges(q, k, s, vec4(32.86, 32.99, 32.74, 32.3), vec4(23.12, 22.96, 23.03, 22.53), vec2(32.17, 22.68));
    }
    if (reach(q, k, vec4(31.8, -2.98, 34.81, 0.47), vec2(-0.28, -0.28), s)) {
        s = edges(q, k, s, vec4(34.81, 34.08, 33.92, 33.23), vec4(-0.28, -0.58, -1.51, -2.07), vec2(33.79, -2.12));
        s = edges(q, k, s, vec4(33.79, 33.44, 32.94, 32.76), vec4(-2.12, -2.52, -2.42, -2.98), vec2(32.81, -2.52));
        s = edges(q, k, s, vec4(32.81, 32.24, 31.8, 31.95), vec4(-2.52, -2.28, -2.79, -0.13), vec2(33.36, 0.47));
        s = edges(q, k, s, vec4(33.36, 34.28, 34.81, 34.81), vec4(0.47, -0.35, -0.28, -0.28), vec2(34.81, -0.28));
    }
    if (reach(q, k, vec4(43.26, -25.0, 50.48, -12.08), vec2(-12.54, -12.54), s)) {
        s = edges(q, k, s, vec4(49.58, 50.48, 49.66, 48.35), vec4(-12.54, -15.39, -15.52, -21.35), vec2(47.03, -24.98));
        s = edges(q, k, s, vec4(47.03, 44.04, 43.26, 44.4), vec4(-24.98, -25.0, -22.28, -19.92), vec2(43.94, -17.58));
        s = edges(q, k, s, vec4(43.94, 44.44, 47.1, 48.8), vec4(-17.58, -16.24, -15.43, -12.44), vec2(49.26, -12.08));
        s = edges(q, k, s, vec4(49.26, 49.58, 49.58, 49.58), vec4(-12.08, -12.54, -12.54, -12.54), vec2(49.58, -12.54));
    }
    if (reach(q, k, vec4(-10.36, 51.48, -6.13, 55.24), vec2(55.05, 55.05), s)) {
        s = edges(q, k, s, vec4(-7.1, -6.13, -6.33, -9.84), vec4(55.05, 55.22, 52.25, 51.48), vec2(-10.36, 52.21));
        s = edges(q, k, s, vec4(-10.36, -8.78, -9.92, -8.93), vec4(52.21, 52.68, 52.57, 53.21), vec2(-10.09, 53.41));
        s = edges(q, k, s, vec4(-10.09, -10.09, -6.96, -7.1), vec4(53.41, 54.22, 55.24, 55.05), vec2(-7.1, 55.05));
    }
    if (reach(q, k, vec4(-1.71, 6.34, 0.3, 9.12), vec2(6.72, 6.72), s)) {
        s = edges(q, k, s, vec4(0.3, 0.1, -0.67, -0.06), vec4(6.72, 6.34, 6.8, 6.63), vec2(0.18, 7.29));
        s = edges(q, k, s, vec4(0.18, -1.71, -1.06, -1.15), vec4(7.29, 8.63, 8.72, 9.12), vec2(0.05, 7.79));
        s = edges(q, k, s, vec4(0.05, 0.2, 0.3, 0.3), vec4(7.79, 8.74, 6.72, 6.72), vec2(0.3, 6.72));
    }
    if (reach(q, k, vec4(-1.71, 6.34, 0.3, 9.12), vec2(6.72, 6.72), s)) {
        s = edges(q, k, s, vec4(0.3, 0.1, -0.67, -0.06), vec4(6.72, 6.34, 6.8, 6.63), vec2(0.18, 7.29));
        s = edges(q, k, s, vec4(0.18, -1.71, -1.06, -1.15), vec4(7.29, 8.63, 8.72, 9.12), vec2(0.05, 7.79));
        s = edges(q, k, s, vec4(0.05, 0.2, 0.3, 0.3), vec4(7.79, 8.74, 6.72, 6.72), vec2(0.3, 6.72));
    }
    if (reach(q, k, vec4(32.3, 34.57, 34.56, 35.66), vec2(35.29, 35.29), s)) {
        s = edges(q, k, s, vec4(33.94, 34.05, 33.01, 32.45), vec4(35.29, 34.99, 34.57, 34.73), vec2(32.3, 35.08));
        s = edges(q, k, s, vec4(32.3, 32.88, 32.94, 33.61), vec4(35.08, 35.18, 35.39, 35.35), vec2(34.56, 35.66));
        s = edges(q, k, s, vec4(34.56, 33.94, 33.94, 33.94), vec4(35.66, 35.29, 35.29, 35.29), vec2(33.94, 35.29));
    }
    if (reach(q, k, vec4(12.45, 36.69, 15.63, 38.27), vec2(38.11, 38.11), s)) {
        s = edges(q, k, s, vec4(15.51, 15.1, 15.3, 15.11), vec4(38.11, 37.46, 37.06, 36.69), vec2(14.5, 36.8));
        s = edges(q, k, s, vec4(14.5, 12.45, 12.73, 13.79), vec4(36.8, 37.77, 38.18, 37.98), vec2(15.63, 38.27));
        s = edges(q, k, s, vec4(15.63, 15.51, 15.51, 15.51), vec4(38.27, 38.11, 38.11, 38.11), vec2(15.51, 38.11));
    }
    if (reach(q, k, vec4(23.57, 34.93, 26.32, 35.53), vec2(35.53, 35.53), s)) {
        s = edges(q, k, s, vec4(23.92, 25.73, 25.79, 26.32), vec4(35.53, 35.35, 35.12, 35.32), vec2(26.17, 35.02));
        s = edges(q, k, s, vec4(26.17, 24.8, 23.59, 23.57), vec4(35.02, 34.93, 35.26, 35.53), vec2(23.92, 35.53));
    }
    if (reach(q, k, vec4(29.18, -8.73, 31.19, -3.35), vec2(-8.57, -8.57), s)) {
        s = edges(q, k, s, vec4(30.8, 29.19, 29.18, 29.81), vec4(-8.57, -6.04, -3.35, -5.11), vec2(29.72, -6.24));
        s = edges(q, k, s, vec4(29.72, 30.53, 31.19, 30.8), vec4(-6.24, -6.92, -8.73, -8.57), vec2(30.8, -8.57));
    }
    if (reach(q, k, vec4(8.22, 38.93, 9.68, 41.26), vec2(40.82, 40.82), s)) {
        s = edges(q, k, s, vec4(9.68, 9.56, 9.06, 8.65), vec4(40.82, 39.17, 39.24, 38.93), vec2(8.22, 40.91));
        s = edges(q, k, s, vec4(8.22, 9.23, 9.68, 9.68), vec4(40.91, 41.26, 40.82, 40.82), vec2(9.68, 40.82));
    }
    if (reach(q, k, vec4(8.57, 41.38, 9.45, 43.02), vec2(42.66, 42.66), s)) {
        s = edges(q, k, s, vec4(9.45, 9.37, 9.19, 8.9), vec4(42.66, 41.68, 41.38, 41.52), vec2(8.57, 42.36));
        s = edges(q, k, s, vec4(8.57, 9.42, 9.45, 9.45), vec4(42.36, 43.02, 42.66, 42.66), vec2(9.45, 42.66));
    }
    if (reach(q, k, vec4(-43.91, 59.82, -19.29, 83.5), vec2(83.5, 83.5), s)) {
        s = edges(q, k, s, vec4(-28.99, -19.29, -27.63, -22.29), vec4(83.5, 74.55, 70.03, 70.03), vec2(-30.98, 68.06));
        s = edges(q, k, s, vec4(-30.98, -43.91, -28.99, -28.99), vec4(68.06, 59.82, 83.5, 83.5), vec2(-28.99, 83.5));
    }
    if (reach(q, k, vec4(34.0, -14.37, 35.28, -9.5), vec2(-14.37, -14.37), s)) {
        s = edges(q, k, s, vec4(35.28, 34.6, 34.32, 34.0), vec4(-14.37, -14.16, -13.38, -9.5), vec2(34.94, -11.46));
        s = edges(q, k, s, vec4(34.94, 34.69, 35.28, 35.28), vec4(-11.46, -12.42, -14.37, -14.37), vec2(35.28, -14.37));
    }
    if (reach(q, k, vec4(22.87, 38.02, 24.58, 39.03), vec2(38.85, 38.85), s)) {
        s = edges(q, k, s, vec4(23.47, 24.1, 24.58, 22.87), vec4(38.85, 38.67, 38.02, 38.87), vec2(23.31, 39.03));
        s = edges(q, k, s, vec4(23.31, 23.47, 23.47, 23.47), vec4(39.03, 38.85, 38.85, 38.85), vec2(23.47, 38.85));
    }
    s = edges(q, k, s, vec4(31.4, 31.27, 30.51, 30.48), vec4(2.28, 1.69, 1.04, 1.47), vec2(31.4, 2.28));
    s = edges(q, k, s, vec4(-15.43, -14.6, -22.65, -15.43), vec4(66.22, 66.38, 63.83, 66.22), vec2(-15.43, 66.22));
    s = edges(q, k, s, vec4(29.11, 28.33, 28.87, 29.11), vec4(-8.74, -9.45, -8.51, -8.74), vec2(29.11, -8.74));
    return s.y * sqrt(s.x);
}
// Lamps, one to a cell, n cells to a degree. A lamp stands where the place is crowded, and burns if 'on' says
// so. Where a cell is smaller than a pixel only its average is left.
float lamps(vec2 q, float k, float n, float px, float crowd, float on, float seed) {
    float u = px * n;
    float gone = smoothstep(0.35, 0.9, u);
    if (gone >= 1.0) return crowd * on * 0.10;
    vec2 g = vec2(0.83 * q.x * k + 0.56 * q.y, 0.83 * q.y - 0.56 * q.x * k) * n;
    vec2 i = floor(g);
    float h = hash2(i + seed);
    float one = 0.0;
    if (h < crowd) {
        float w = hash2(i + seed + 61.0);
        if (fract(w * 91.7) < on) {
            float r = length(g - i - 0.12 - 0.76 * vec2(w, fract(w * 37.3)));
            float s = max(0.13, 0.75 * u);
            one = exp(-r * r / (s * s)) * min(1.0, 0.21 / s) * (0.45 + 0.9 * fract(w * 7.9));
        }
    }
    return mix(one, crowd * on * 0.10, gone);
}

// Four great towns: a core and a halo with rays. z is how big; the smaller ones go out first.
float towns(vec2 q, float k, float px, float ray, float on, vec4 x, vec4 y, vec4 z) {
    x = (x - q.x) * k;
    y -= q.y;
    vec4 l = x * x + y * y;
    vec4 g = 1.5 * exp(-l / (0.036 * z * z + 0.4 * px * px)) + 0.70 * ray * exp(-sqrt(l) / (0.25 * z));
    return dot(z * g * max(1.0 - 0.6 * l, 0.0), step((1.0 - z) * 0.95, vec4(on)));
}

// Winding roads: the thin lines along which a noise is one float.
float roads(vec2 q, float n, float px) {
    vec3 r = noise3(q * n + 5.5);
    float d = abs(r.x - 0.5) / max(length(r.yz) * n, 0.02);
    return clamp((0.014 - d) / px + 0.5, 0.0, 1.0) * min(1.0, 0.028 / px);
}

// How far it is to the Nile, squared.
float river(vec2 q, float k) {
    if (q.x < 28.5 || q.x > 35.5 || q.y < 3.0 || q.y > 32.5) return 9.0;
    vec2 s = vec2(9.0, 1.0);
    s = edges(q, k, s, vec4(32.7, 31.6, 32.4, 32.49), vec4(4.5, 9.5, 12.5, 15.63), vec2(33.63, 16.82));
    s = edges(q, k, s, vec4(33.63, 33.94, 33.38, 32.94), vec4(16.82, 18.11, 19.42, 19.47), vec2(32.08, 18.81));
    s = edges(q, k, s, vec4(32.08, 31.15, 30.56, 30.35), vec4(18.81, 18.0, 18.66, 19.79), vec2(30.37, 20.77));
    s = edges(q, k, s, vec4(30.37, 31.54, 32.51, 32.91), vec4(20.77, 22.25, 22.74, 23.33), vec2(32.9, 24.93));
    s = edges(q, k, s, vec4(32.9, 32.49, 32.76, 32.73), vec4(24.93, 25.57, 25.88, 26.13), vec2(32.02, 26.2));
    s = edges(q, k, s, vec4(32.02, 30.87, 30.74, 31.22), vec4(26.2, 27.5, 28.23, 29.28), vec2(31.24, 30.12));
    s = edges(q, k, s, vec4(31.8, 31.24, 30.38, 30.38), vec4(31.45, 30.12, 31.4, 31.4), vec2(30.38, 31.4));
    return s.x;
}

// Where mountains stand: 1 on a high range.
float ranges(vec2 q, float k) {
    float s = 0.0;
    vec4 a;
    a = lines(q, k, vec4(6.5, 7.5, 38.5, 7.0), vec4(44.3, 46.0, 44.0, 60.0), vec4(7.5, 13.5, 48.0, 17.0), vec4(46.0, 47.2, 41.3, 68.0));
    s += dot(vec4(1.0, 1.0, 1.0, 0.7), exp(-a * vec4(1.23, 1.0, 1.23, 0.31)));
    a = lines(q, k, vec4(19.0, 25.5, 14.5, 20.0), vec4(49.2, 45.4, 45.3, 42.3), vec4(25.0, 22.5, 20.0, 22.0), vec4(47.6, 45.2, 42.3, 38.5));
    s += dot(vec4(0.6, 0.65, 0.6, 0.6), exp(-a * vec4(2.04, 2.78, 2.04, 2.04)));
    a = lines(q, k, vec4(8.8, 13.5, 23.0, -1.5), vec4(44.4, 42.4, 42.9, 43.0), vec4(13.5, 16.2, 27.0, 3.0), vec4(42.4, 39.2, 42.8, 42.4));
    s += dot(vec4(0.45, 0.45, 0.5, 0.8), exp(-a * vec4(6.25, 6.25, 6.25, 4.0)));
    a = lines(q, k, vec4(31.0, 29.5, 36.5, 44.5), vec4(41.0, 37.0, 37.5, 37.0), vec4(41.0, 36.5, 44.0, 52.0), vec4(40.8, 37.5, 39.0, 29.5));
    s += dot(vec4(0.65, 0.65, 0.6, 0.8), exp(-a * vec4(2.78, 2.78, 0.69, 0.59)));
    a = lines(q, k, vec4(48.5, -8.0, -2.0, 35.5), vec4(37.0, 31.0, 33.5, 28.5), vec4(54.0, -2.0, 8.5, 42.5), vec4(36.3, 33.5, 35.5, 18.5));
    s += dot(vec4(0.85, 0.8, 0.6, 0.6), exp(-a * vec4(2.78, 1.0, 1.56, 1.56)));
    a = lines(q, k, vec4(33.2, 38.6, 42.5, 17.2), vec4(27.6, 14.0, 18.5, 20.0), vec4(36.6, 38.4, 44.5, 18.2), vec4(19.5, 8.0, 14.0, 21.8));
    s += dot(vec4(0.7, 0.7, 0.75, 1.0), exp(-a * vec4(2.78, 0.31, 1.56, 0.51)));
    a = lines(q, k, vec4(5.0, 8.4, 23.4, 34.0), vec4(23.0, 17.6, 17.0, 28.4), vec4(7.0, 8.8, 24.4, 34.0), vec4(23.8, 19.6, 13.2, 28.9));
    s += dot(vec4(0.95, 0.8, 0.7, 0.9), exp(-a * vec4(0.44, 2.04, 1.56, 4.0)));
    return s;
}

vec4 terrain(vec2 q, float k, float px, float d, vec2 lean, vec3 j) {
    vec3 n = noise3(q * 0.33 + 12.3);
    vec3 m = noise3(q * vec2(0.9, 1.1) + 9.0 + 0.7 * n.yz);
    float mass = clamp(ranges(q + 0.5 * (m.yz - 0.2), k), 0.0, 1.0);
    vec3 r = ridges(vec2(q.x * k, q.y) * 0.95 + 0.25 * m.yz, 0.95 * px);

    // Dry in the Sahara, Arabia and Iran, float dry in Anatolia, Spain and the steppe.
    float edge = q.y + 2.4 * (m.x - 0.5) + 1.4 * (n.x - 0.5);
    float dry = smoothstep(12.5, 17.0, edge) * fall(31.0, 36.5, edge - 2.2 * smoothstep(34.0, 38.0, q.x));
    dry = max(dry, 0.85 * smoothstep(43.0, 50.0, q.x) * smoothstep(14.0, 18.0, edge) * fall(43.0, 49.0, edge));
    dry = max(dry, 0.50 * smoothstep(29.0, 33.0, q.x) * fall(39.5, 42.0, edge) * smoothstep(20.0, 30.0, q.y));
    float damp = exp(-max(d, 0.0) * 1.6) * smoothstep(31.5, 34.5, q.y);
    dry *= 1.0 - 0.75 * damp;

    vec3 wood = mix(vec3(0.33, 0.38, 0.22), vec3(0.20, 0.29, 0.16), smoothstep(0.35, 0.65, m.x));
    wood = mix(wood, vec3(0.46, 0.44, 0.27), 0.55 * smoothstep(0.40, 0.72, n.x) * fall(46.0, 55.0, q.y) + 0.5 * smoothstep(7.0, 12.0, q.y) * fall(14.0, 18.0, q.y));
    vec3 c = wood;
    float light = 0.0;
    if (dry > 0.0) {
        // Sand seas in gold with long dunes, plains of gravel, dark old rock, and the wind's streaks over all of it.
        vec4 a = lines(q, k, vec4(25.4, 7.0, 13.0, 47.0), vec4(28.5, 31.2, 25.6, 19.0), vec4(26.6, 9.5, 14.2, 54.0), vec4(24.5, 30.2, 24.8, 21.5));
        float erg = exp(-least(a) * 0.55) + 0.9 * smoothstep(0.50, 0.70, 0.7 * n.x + 0.3 * m.x);
        erg = smoothstep(0.25, 0.95, erg + 0.55 * (m.x - 0.5) + 0.16 * (j.x - 0.5)) * (1.0 - mass) * fall(32.0, 35.0, q.y);
        vec2 w = vec2(0.80 * q.x * k + 0.60 * q.y, 0.80 * q.y - 0.60 * q.x * k);
        vec3 blow = noise3(w * vec2(0.28, 2.1) + 0.8 * n.yz + 31.0);
        vec3 blow1 = noise3(w * vec2(0.8, 5.6) + 1.2 * m.yz + 77.0);
        float streak = 0.62 * blow.x + 0.38 * mix(blow1.x, 0.5, smoothstep(0.05, 0.13, px)) - 0.5;
        float rock = smoothstep(0.52, 0.80, 0.55 * m.x + 0.35 * r.x + 0.25 * (1.0 - n.x) + 0.45 * streak) * (1.0 - erg);
        vec3 sand = mix(vec3(0.76, 0.63, 0.45), vec3(0.82, 0.73, 0.57), smoothstep(0.45, 0.75, j.x * 0.4 + m.x * 0.6));
        sand = mix(sand, vec3(0.85, 0.69, 0.47), erg);
        sand = mix(sand, vec3(0.50, 0.39, 0.30), 0.55 * rock);
        sand = mix(sand, vec3(0.38, 0.30, 0.25), 0.85 * smoothstep(0.25, 0.75, mass + 0.4 * (r.x - 0.3)) * fall(29.0, 34.0, q.y));
        sand *= 1.0 + 0.42 * streak;
        float dune = fall(0.02, 0.07, px) * erg;
        light = dune * 0.09 * smoothstep(0.35, 0.75, blow1.x) * (0.2 + n.x) * sin((q.x * k + 0.25 * q.y) * 41.0 + 2.6 * m.y + 3.5 * blow.x);
        c = mix(c, sand, clamp(dry, 0.0, 1.0));
    }
    // The river's green, and the fan of the delta.
    vec2 bank = q + 0.045 * j.yz + 0.03 * m.yz;
    vec2 fan = bank - vec2(31.15, 30.0);
    float delta = fall(-0.22, 0.14, abs(fan.x) * 0.80 - fan.y * 0.78) * smoothstep(-0.05, 0.1, fan.y) * step(q.y, 32.0);
    float green = max(delta, exp(-river(bank, k) / (0.004 + 0.012 * j.x)) * mix(0.45, 0.9, smoothstep(18.0, 26.0, q.y)));
    c = mix(c, vec3(0.20, 0.32, 0.15), 0.88 * green);
    float snow = smoothstep(0.72, 0.98, mass * (0.22 + 1.42 * r.x) + 0.030 * (q.y - 45.0));
    c = mix(c, vec3(0.42, 0.38, 0.30), 0.5 * smoothstep(0.35, 0.9, mass) * (1.0 - dry));
    c = mix(c, vec3(0.88, 0.90, 0.94), snow);
    float slope = dot(r.yz, lean) * (0.045 + 0.62 * mass) * (1.0 - green);
    return vec4(c, clamp(1.0 - slope + light + 0.25 * (j.x - 0.5), 0.52, 1.5));
}

// Where the lamps are: along the coasts and the river, in Europe's towns, hardly any in the desert.
float burning(vec2 q, float k, float px, float d, float on, vec3 j) {
    float clump = smoothstep(0.42, 0.76, noise3(q * 0.9 + 5.0).x * 0.55 + j.x * 0.45);
    float europe = smoothstep(36.0, 39.0, q.y) * (1.0 - 0.7 * smoothstep(55.0, 62.0, q.y));
    float desert = smoothstep(13.0, 17.0, q.y) * fall(30.0, 33.5, q.y);
    float shore = exp(-max(d, 0.0) * 2.4) * smoothstep(8.0, 24.0, q.y);
    float egypt = smoothstep(21.0, 25.0, q.y);
    float nile = exp(-river(q + 0.045 * j.yz, k) / 0.030) * mix(0.30, 1.0, egypt) * smoothstep(9.0, 15.0, q.y);
    vec2 fan = q - vec2(31.15, 29.95);
    float delta = fall(-0.10, 0.12, abs(fan.x) * 0.80 - fan.y * 0.78) * smoothstep(-0.05, 0.1, fan.y) * step(q.y, 32.0);
    float crowd = (0.05 + 0.42 * europe * (0.12 + clump) + 0.10 * (1.0 - desert) * clump) * (1.0 - 0.85 * desert);
    crowd += shore * (0.22 + 0.60 * clump * mix(0.7, 1.0, europe)) * (1.0 - 0.45 * desert);
    crowd = clamp(max(crowd, max(nile, 0.75 * delta)), 0.0, 1.0);
    float sum = 0.75 * lamps(q, 0.84, 2.6, px, crowd * 0.8, on, 1.0) + 0.85 * lamps(q, 0.84, 7.0, px, crowd, on, 21.0);
    sum += 0.70 * lamps(q, 0.84, 17.0, px, crowd * crowd * 1.2, on, 47.0);
    sum *= 1.0 + 1.1 * max(nile, delta * 0.8);
    if (crowd > 0.08) sum += 0.30 * (roads(q, 1.1, px) + roads(q + 40.0, 1.9, px)) * smoothstep(0.08, 0.45, crowd) * on;
    sum += (0.26 * nile * egypt + 0.10 * delta) * on;
    float ray = 0.30 + 1.2 * j.x * j.x + 0.25 * clump;
    if (box(q - vec2(32.73, 31.95), vec2(4.38, 3.25)) < 0.0) sum += sqrt(on) * towns(q, k, px, ray, on, vec4(31.2, 29.95, 34.8, 35.5), vec4(30.05, 31.1, 32.05, 33.85), vec4(1.0, 0.6, 0.6, 0.4));
    if (box(q - vec2(28.3, 39.55), vec2(6.15, 2.85)) < 0.0) sum += sqrt(on) * towns(q, k, px, ray, on, vec4(29.0, 32.85, 27.15, 23.75), vec4(41.05, 39.9, 38.45, 38.05), vec4(1.0, 0.5, 0.45, 0.6));
    if (box(q - vec2(8.25, 43.23), vec2(7.65, 3.62)) < 0.0) sum += sqrt(on) * towns(q, k, px, ray, on, vec4(12.5, 14.3, 9.2, 2.2), vec4(41.9, 40.95, 45.5, 41.5), vec4(0.6, 0.5, 0.8, 0.6));
    if (box(q - vec2(11.58, 34.4), vec2(10.12, 3.75)) < 0.0) sum += sqrt(on) * towns(q, k, px, ray, on, vec4(13.2, 20.1, 10.2, 3.05), vec4(32.8, 32.0, 36.8, 36.7), vec4(0.5, 0.35, 0.45, 0.45));
    if (box(q - vec2(16.95, 48.05), vec2(22.25, 9.0)) < 0.0) sum += sqrt(on) * towns(q, k, px, ray, on, vec4(-3.7, 2.35, 37.6, 26.1), vec4(40.4, 48.85, 55.7, 44.4), vec4(0.7, 0.9, 1.0, 0.5));
    if (box(q - vec2(39.62, 24.45), vec2(8.68, 10.2)) < 0.0) sum += sqrt(on) * towns(q, k, px, ray, on, vec4(44.4, 46.7, 39.25, 32.55), vec4(33.3, 24.7, 21.5, 15.6), vec4(0.7, 0.7, 0.55, 0.5));
    return sum;
}

// Where clouds like to be: the north and the equator, not the desert.
float wet(vec2 q) {
    return 0.09 * smoothstep(38.0, 50.0, q.y) + 0.12 * fall(6.0, 14.0, q.y) - 0.17 * fall(0.0, 5.0, abs(q.y - 24.0) - 5.0)
        - 0.13 * fall(2.0, 6.5, length(q - vec2(13.5, 41.5)));
}

// The clouds over a place: how thick, how bright their side toward the light is, and how thick they are a
// little toward the light, which is their shadow on the ground. They wander in a slow round, once an hour.
vec3 clouds(vec2 q, float k, vec2 lean, float px) {
    float a = mod(time, 3600.0) / 3600.0 * TAU;
    vec2 e = (q - STORM) * vec2(k, 1.0);
    float r = length(e);
    vec2 p = vec2(q.x * 0.84, q.y) * vec2(0.30, 0.42) + 1.1 * vec2(cos(a), sin(a));
    vec3 b = noise3(p * 0.45 + 3.0);
    vec3 b1 = noise3(p * 0.9 + 41.0);
    p += vec2(0.55, 0.40) * b.yz + 0.34 * vec2(b1.z, -b1.y);
    vec3 n = vec3(0.0);
    float v = 0.5;
    float f = 1.0;
    for (int i = 0; i < 5; i++) {
        if (0.42 * f * px < 0.5) {
            vec3 o = noise3(p * f + float(i) * 7.7);
            n += v * vec3(o.x, o.yz * min(f, 7.0));
        } else {
            n.x += 0.5 * v;
        }
        v *= 0.60;
        f *= 2.17;
    }
    float rise = dot(n.yz, lean);
    float m = n.x + wet(q) + 0.10 * (b.x - 0.5);
    float c = smoothstep(0.56, 0.88, m);
    float over = smoothstep(0.56, 0.88, m + 0.10 * rise);
    float side = 0.80 - 0.26 * rise + 0.12 * c;
    // The storm: two arms wound in to the eye, against the clock as they do north of the equator, once in ten minutes.
    if (r < 5.5) {
        float open = smoothstep(2.4, 5.4, r + 1.5 * (n.x - 0.5));
        c *= open;
        over *= open;
        float spin = mod(time, 600.0) / 600.0 * TAU;
        float wind = 2.6 * log(r + 0.25);
        float t = wind - spin;
        vec2 w = vec2(cos(t) * e.x - sin(t) * e.y, sin(t) * e.x + cos(t) * e.y);
        vec3 g = noise3(w * vec2(1.3, 2.4) + 9.0);
        vec3 g1 = noise3(w * vec2(3.4, 6.0) + 21.0);
        float turn = 2.0 * (atan(e.y, e.x + 0.00001) + t);
        float body = 0.45 * (0.5 + 0.5 * cos(turn)) + 0.70 * (0.52 * g.x + 0.48 * g1.x) + 0.42 * exp(-r * 0.9);
        float s = smoothstep(0.36, 0.86, body) * fall(1.2, 4.2, r + 0.9 * (g.x - 0.5)) * smoothstep(0.10, 0.26, r);
        side = mix(side, 0.72 + 0.22 * sin(turn) * smoothstep(0.2, 0.8, r) + 0.40 * (g1.x - 0.5) + 0.25 * s, s);
        c = max(c, 0.94 * s);
        over = max(over, 0.8 * s);
    }
    return vec3(c, clamp(side, 0.25, 1.15), over);
}

// The station: a truss, eight panels, modules. It crosses the screen in five minutes. 'sheen' is its light.
vec3 craft(vec3 color, vec2 q, float wide, float one, vec3 pale, vec3 lamp, float sheen) {
    float x = (fract(mod(time, 300.0) / 300.0 + 0.62) * 2.0 - 1.0) * (wide + 0.06);
    vec2 s = q - vec2(x, 0.30 + 0.16 * x - 0.10 * x * x);
    if (dot(s, s) > 0.0025) return color;
    const float SIZE = 0.034;
    float v = one / SIZE;
    s = vec2(0.90 * s.x + 0.436 * s.y, 0.90 * s.y - 0.436 * s.x) / SIZE;
    float e = max(abs(abs(s.y) - 0.045) - 0.014, abs(s.x) - 1.05);
    e = min(e, max(abs(abs(fract(s.x * 7.0) - 0.5) * 0.18 - 0.045 - s.y) - 0.012, abs(s.x) - 1.05));
    e = min(e, min(box(s + vec2(0.0, 0.05), vec2(0.055, 0.42)), box(s - vec2(0.02, -0.26), vec2(0.22, 0.05))));
    e = min(e, box(vec2(abs(s.x) - 0.36, s.y + 0.20), vec2(0.05, 0.15)));
    vec2 a = vec2(abs(abs(s.x) - 0.86) - 0.115, abs(s.y) - 0.42);
    float cell = max(step(abs(a.x), 0.012), step(abs(fract(a.y * 12.0) - 0.5), 0.10)) * fall(0.05, 0.12, v);
    float wing = clamp(0.5 - box(a, vec2(0.085, 0.34)) / v, 0.0, 1.0);
    float body = clamp(0.5 - e / v, 0.0, 1.0);
    vec3 panel = dark > 0.5 ? vec3(bg.rgb) * 0.3 + mix(lamp, vec3(accent.rgb), 0.4) * (0.50 - 0.3 * cell) * sheen : mix(vec3(0.50, 0.55, 0.70), vec3(0.74, 0.70, 0.66), cell);
    color = mix(color, panel, wing);
    color = mix(color, dark > 0.5 ? vec3(bg.rgb) * 0.3 + pale * 0.85 * sheen : vec3(0.52, 0.53, 0.60), body);
    float blink = pow(0.5 + 0.5 * sin(mod(time, 60.0) / 60.0 * TAU * 13.0), 8.0);
    return mix(color, vec3(accent.rgb), 0.8 * fall(0.0, 0.14, length(s - vec2(0.0, 0.42))) * blink);
}

// How much of the page is the theme's own toward the newest lines, over the log, with fade counted in.
float ground(float y) {
    return clamp(fade, 0.0, 1.0) * smoothstep(0.32, 0.80, y);
}

vec4 sk_main(vec2 xy) {
    vec4 under = vec4(sk_eval_content(xy));
    float down = xy.y / resolution.y;
    if (down > 0.80 && wallpaper < 0.5 && fade >= 1.0) return vec4(under);
    // Text and pictures are opaque, and Kolahal draws the page a step under opaque. The color test keeps
    // the soft edges of letters. Nothing is drawn over either.
    vec3 back = vec3(bg.rgb);
    float amount = (1.0 - clamp(length(under.rgb - back * under.a) * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, under.a));
    if (amount <= 0.0) return vec4(under);

    // Measured in widths of a phone from the middle. Over the log the ball lies higher.
    float one = 1.0 / min(resolution.x, resolution.y * 0.62);
    vec2 q = vec2(xy.x - 0.5 * resolution.x, 0.5 * resolution.y - xy.y) * one;
    q.y -= wallpaper > 0.5 ? 0.0 : 0.17;
    float wide = 0.5 * resolution.x * one;

    // The eye sways a little over its place, and the sun goes round once a day.
    float hour = date.w / 3600.0;
    float sway = mod(time, 3600.0) / 3600.0 * TAU;
    vec3 eye = onBall(EYE + vec2(0.5 * sin(10.0 * sway), 0.3 * sin(7.0 * sway))) * ALT;
    vec3 ahead = normalize(onBall(LOOK) - eye);
    vec3 right = normalize(cross(ahead, vec3(0.0, 1.0, 0.0)));
    vec3 up = cross(right, ahead);
    vec2 v = q + vec2(0.0, DROP);
    v = vec2(cos(ROLL) * v.x + sin(ROLL) * v.y, cos(ROLL) * v.y - sin(ROLL) * v.x);
    vec3 ray = normalize(ahead * LENS + right * v.x + up * v.y);
    vec3 sun = onBall(vec2(EYE.x + (12.0 - hour) * 15.0, SUN));

    vec3 pale = mix(vec3(fg.rgb), vec3(accent.rgb), 0.18);
    vec3 lamp = mix(vec3(fg.rgb), vec3(warn.rgb), 0.55);

    // How near the ray comes to the middle of the ball, and the place in the air where it does.
    float b = -dot(eye, ray);
    float miss = sqrt(max(ALT * ALT - b * b, 0.0));
    float edge = b * one / LENS;
    float ball = clamp((1.0 - miss) / edge + 0.5, 0.0, 1.0);
    float sunAt = dot(eye + ray * b, sun) / max(miss, 0.0001);
    float dusk = smoothstep(-0.34, 0.10, sunAt);
    vec3 color = back;
    if (dark > 0.5) color *= 0.62 + 0.20 * fall(0.0, 1.2, length(q - vec2(0.0, 0.1)));

    if (ball < 1.0) {
        float high = max(miss - 1.0, 0.0);
        vec2 g = q * 17.0;
        vec2 cell = floor(g);
        float h = hash2(cell + 11.0);
        if (h > 0.62) {
            vec2 at = (cell + 0.2 + 0.6 * vec2(hash2(cell + 3.0), hash2(cell + 5.0))) / 17.0;
            float star = fall(0.3, 1.5, length(q - at) / one * mix(1.6, 0.85, step(0.95, h)) * min(1.0, 540.0 * one * 1.6));
            star *= (0.2 + 0.8 * fract(h * 37.0)) * smoothstep(0.0, 0.05, high);
            color = mix(color, vec3(fg.rgb), star * mix(0.38, 0.62, dark));
        }
        // The line of air: a bright skin, a breath over it, and the thin separate line of the night's glow.
        float line = (high - 0.017) * 420.0;
        float skin = exp(-high * 330.0);
        float breath = exp(-high * 75.0);
        float glow = exp(-line * line);
        vec3 rim = mix(vec3(accent.rgb), vec3(warn.rgb), 0.4) * exp(-high * 150.0) * 0.35 * dusk * fall(0.1, 0.5, sunAt);
        float disc = length(ray - sun);
        float shine = fall(0.009, 0.012, disc) + 0.5 * exp(-disc * 22.0);
        if (dark > 0.5) {
            vec3 blue = mix(pale, vec3(0.45, 0.68, 1.0), 0.75 * smoothstep(-0.05, 0.4, sunAt));
            color += blue * (skin * (0.24 + 0.85 * dusk) + breath * (0.05 + 0.36 * dusk)) + pale * 0.13 * glow + rim + pale * shine;
        } else {
            vec3 air = mix(vec3(0.62, 0.68, 0.80), vec3(0.58, 0.76, 0.92), smoothstep(-0.1, 0.4, sunAt));
            color = mix(color, air, 0.62 * breath + 0.20 * skin + 0.16 * glow);
            color = mix(color, vec3(1.0, 0.86, 0.66), clamp(0.8 * shine + 0.9 * dusk * fall(0.05, 0.4, sunAt) * exp(-high * 150.0), 0.0, 0.8));
        }
        // The aurora: thin shells of air, each cut by the same folded curtain.
        if (high < 0.06 && sunAt < 0.05) {
            float au = 0.0;
            vec3 pole = onBall(vec2(-72.0, 80.5));
            for (int i = 0; i < 5; i++) {
                float shell = 1.014 + 0.0075 * float(i);
                float deep = shell * shell - miss * miss;
                if (deep > 0.0) {
                    vec3 n = (eye + ray * (b - sqrt(deep))) / shell;
                    float lon = atan(n.x, n.z);
                    float fold = 23.5 + 1.8 * sin(lon * 5.0 + 12.0 * sway) + 1.6 * (noise3(vec2(lon * 16.0, 2.0 + 3.0 * sin(6.0 * sway))).x - 0.5);
                    float x = (acos(clamp(dot(n, pole), -1.0, 1.0)) * DEG - fold) / 0.8;
                    au += exp(-x * x) * (0.25 + 0.75 * noise3(vec2(lon * 150.0, 4.0 * sin(15.0 * sway))).x) * exp(-float(i) * 0.42);
                }
            }
            au *= fall(-0.35, 0.05, sunAt);
            vec3 green = mix(vec3(fg.rgb), vec3(good.rgb), 0.55);
            color = dark > 0.5 ? color + green * au * 0.42 : mix(color, mix(vec3(good.rgb), vec3(1.0), 0.45), min(0.45, au * 0.35));
        }
    }

    if (ball > 0.0) {
        float t = b - sqrt(max(1.0 - miss * miss, 0.0));
        vec3 n = normalize(eye + ray * t);
        float mu = max(-dot(n, ray), 0.03);
        vec2 ll = vec2(atan(n.x, n.z), asin(clamp(n.y, -1.0, 1.0))) * DEG;
        float k = max(sqrt(1.0 - n.y * n.y), 0.05);
        // A pixel, in degrees.
        float px = t * one / LENS * DEG / sqrt(mu);

        // The light: the moon from the north west at night, the sun by day, low and warm near the edge of day.
        float high = dot(n, sun);
        float day = smoothstep(-0.10, 0.30, high);
        vec3 east = vec3(n.z, 0.0, -n.x) / k;
        vec2 toSun = vec2(dot(sun, east), dot(sun, cross(n, east)));
        vec2 lean = mix(vec2(-0.75, 0.62), toSun + vec2(-0.35, 0.30), day);
        vec3 warm = mix(vec3(1.0, 0.70, 0.50), vec3(1.0), smoothstep(0.02, 0.42, high));
        vec3 sky = clouds(ll, k, lean, px);
        float cloud = sky.x;

        // The coast, its small bays broken out by noise.
        vec3 j = noise3(vec2(0.8 * ll.x - 0.6 * ll.y, 0.6 * ll.x + 0.8 * ll.y) * 4.3 + 7.0);
        vec3 j1 = noise3(ll * 11.0 + 53.0);
        vec2 at = ll + j.yz * 0.055 + j1.yz * 0.034 * fall(0.02, 0.09, px);
        float d = coast(at, k);
        float land = clamp(d / px + 0.5, 0.0, 1.0);

        vec3 lit = mix(vec3(0.64, 0.76, 0.85), vec3(0.030, 0.085, 0.165), dark);
        lit = mix(lit, mix(vec3(0.72, 0.85, 0.87), vec3(0.055, 0.190, 0.235), dark), exp(min(d, 0.0) * 2.2) * (0.6 + 0.5 * j.x));
        vec3 night = mix(vec3(0.565, 0.625, 0.725), back * 0.20, dark);
        // The sun and the moon on the water.
        vec3 bounce = reflect(ray, n);
        float glint = pow(max(dot(bounce, sun), 0.0), 14.0) * smoothstep(0.0, 0.1, high);
        lit = mix(lit, mix(vec3(0.98, 0.97, 0.92), vec3(0.62, 0.66, 0.68), dark), glint * mix(0.45, 0.55, dark));
        night += pale * 0.10 * dark * pow(max(dot(bounce, normalize(onBall(MOON))), 0.0), 26.0);

        float burn = 0.0;
        if (land > 0.0) {
            // The land's own color, and in w how the light falls on its slopes.
            vec4 soil = terrain(ll, k, px, d, lean * (1.0 + 0.5 * fall(0.1, 0.6, high)), j);
            soil.rgb *= 1.0 + 0.30 * (j1.x - 0.5) * fall(0.03, 0.09, px);
            float l = dot(soil.rgb, vec3(0.30, 0.59, 0.11));
            vec3 ld = mix(1.0 - (1.0 - mix(vec3(l), soil.rgb, 1.25)) * 0.52, soil.rgb * 0.74, dark);
            ld *= mix(mix(vec3(0.74, 0.81, 0.95), vec3(1.0), smoothstep(0.35, 1.15, soil.w)) * (0.80 + 0.20 * soil.w), vec3(soil.w), dark);
            vec3 ln = dark > 0.5 ? back * (0.34 + 0.42 * l * soil.w) + pale * 0.23 * l * soil.w
                : mix(vec3(0.60, 0.645, 0.73), vec3(0.80, 0.83, 0.88), clamp(l * soil.w, 0.0, 1.0));
            ln += pale * 0.09 * dark * clamp(1.0 - d / px * 0.6, 0.0, 1.0);
            lit = mix(lit, ld, land);
            night = mix(night, ln, land);
            if (day < 1.0) burn = land * burning(ll, k, px, d, 0.03 + 0.97 * clamp(lights / 100.0, 0.0, 1.0), j) * (1.0 - day) * (1.0 - 0.85 * cloud);
        }
        lit *= mix(mix(vec3(1.0), warm, 0.55), warm, dark);
        vec3 c = mix(night, lit, day) * (1.0 - mix(0.16, 0.50, dark) * sky.z * (1.0 - cloud));
        c = dark > 0.5 ? c + lamp * burn * 1.2 : mix(c, vec3(1.0, 0.915, 0.70), 1.0 - exp(-1.9 * burn));

        // The clouds lie over it all.
        vec3 cn = dark > 0.5 ? back * 0.62 + pale * 0.25 * sky.y : mix(vec3(0.62, 0.67, 0.76), vec3(0.84, 0.865, 0.91), sky.y);
        vec3 cd = dark > 0.5 ? mix(vec3(0.16, 0.20, 0.28), vec3(0.70, 0.72, 0.74), sky.y) : mix(vec3(0.76, 0.81, 0.88), vec3(0.99, 0.99, 0.985), sky.y);
        c = mix(c, mix(cn, cd * mix(vec3(1.0), warm, mix(0.5, 1.0, dark)), day), cloud * mix(0.80, 0.93, day));
        // Lightning, inside the clouds.
        if (cloud > 0.05 && day < 1.0) {
            float flash = 0.0;
            for (int i = 0; i < 3; i++) {
                float f = float(i);
                float beat = mod(time, 3600.0) * (0.3 + 0.05 * f) + 0.31 * f;
                float id = mod(floor(beat), 1080.0 + 180.0 * f);
                vec2 w = ll - vec2(12.0 + 34.0 * hash2(vec2(id, f)), 43.0 + 11.0 * hash2(vec2(id, f + 4.0)));
                flash += (exp(-fract(beat) * 16.0) + 0.6 * exp(-abs(fract(beat) - 0.16) * 42.0)) * exp(-0.9 * dot(w, w));
            }
            c = mix(c, mix(vec3(1.0), pale, dark), min(0.75, flash * (0.10 + 0.6 * cloud * sky.y)) * (1.0 - day));
        }
        // Air over the ground, thicker toward the edge.
        float haze = pow(1.0 - mu, 5.0);
        vec3 air = dark > 0.5 ? back * 0.8 + mix(pale, vec3(0.45, 0.66, 0.95), 0.7 * day) * (0.12 + 0.45 * dusk)
            : mix(vec3(0.66, 0.71, 0.80), vec3(0.74, 0.86, 0.95), day);
        c = mix(c, air, haze * mix(0.35, 0.85, dusk) + 0.07 * day);
        color = mix(color, c, ball);
    }
    color = craft(color, q, wide, one, pale, lamp, 0.4 + 0.6 * dusk);

    if (wallpaper < 0.5) {
        // Behind text the picture keeps its shapes but not its contrast: never bright under light text or
        // dark under dark text, and it sinks into the page lower down.
        vec3 over = color - back;
        float l = abs(dot(over, vec3(0.30, 0.59, 0.11)));
        color = max(back + over * mix(0.60, 0.80, dark) / (1.0 + 1.7 * l), 0.0);
        amount *= 1.0 - ground(down);
    }
    // Dither, so the long gradients have no bands.
    color += (hash2(xy) - 0.5) / 255.0;
    return vec4(vec4(mix(under.rgb, clamp(color, 0.0, 1.0), amount), mix(under.a, 1.0, amount)));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"rain-valley": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Rain over a valley
// @description Curtains of rain drift through a wooded valley, hiding its ridges and showing them again, over a small house with one lit window. It follows the hour
// @author Kolahal
// @version 1.1
// @license MIT
// @requires 1.16.0
// @tags scene, nature, weather
// @suits dark good, light good, wallpaper poor
// @param amount 0.0..2.0 = 1.0 Amount of rain
// @param speed 0.5..2.0 = 1.0 Speed
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
// @animated
// @fps 60
//
// Six wooded ridges stand behind one another, each dark along its crest and pale at its foot. Between them hang
// curtains of rain: each has a clear front, folds, and a long soft tail, and each drifts at the pace of its
// distance. 'amount' makes them wider and thicker, and brings more of the drops that are seen one by one. At 0
// the rain is over: mist climbs out of the trees, and the sun or the moon stands over the far ridge. Over the log
// the valley gives way to the page lower down, as much as 'fade' says.
//
// Lengths are parts of the screen's shorter side, from the middle, so a wide screen shows more of the valley.
// A pixel is worked out from the front to the back and stops at the first ridge that hides the rest. A drop is
// seen by the light behind it: near the opening in the sky, near the window, and against dark trees. Everything
// that moves repeats after an hour: noise repeats over as many cells as it moves in that time.
//
// Cost: a curtain takes one line of noise, a ridge two and one plane of it, and only where the pixel is near it.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform float time;
uniform vec4 date;
uniform float dark;
uniform float wallpaper;
uniform float amount;
uniform float speed;
uniform float fade;
uniform vec4 bg;
uniform vec4 fg;
uniform vec4 dim;
uniform vec4 accent;
uniform vec4 error;
uniform vec4 warn;
uniform vec4 info;
uniform vec4 good;

// After this many seconds every motion is back where it began.
const float HOUR = 3600.0;

// How far the rain leans: to the left, as it falls.
const float SLANT = 0.15;

// Where the house stands: across from the middle, and down between the first ridge's place and the last one's, with
// what the shape of the two ridges around it adds there.
const float HOUSE = 0.125;
const vec2 HOLLOW = vec2(0.9332, 0.0412);

// Numbers from 0 to 1 that look random: for a number n, for four at once, whose fractions are p, and for a place p
// (after Dave Hoskins' hashes without sine).
float hash(float n) {
    float p = fract(n * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

vec4 hash4(vec4 p) {
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

float hash2(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Smooth noise, 0 to 1, along a line, and over a plane where it repeats after 'cells' cells each way.
float wave(float x) {
    float i = floor(x);
    float f = x - i;
    f = f * f * (3.0 - 2.0 * f);
    return mix(hash(i), hash(i + 1.0), f);
}

// The same along a line that repeats after 'cells' cells.
float loop(float x, float cells, float seed) {
    float i = floor(x);
    float f = x - i;
    f = f * f * (3.0 - 2.0 * f);
    return mix(hash(mod(i, cells) + seed), hash(mod(i + 1.0, cells) + seed), f);
}

float noise(vec2 p, vec2 cells) {
    vec2 i = floor(p);
    vec2 f = p - i;
    f = f * f * (3.0 - 2.0 * f);
    vec2 a = mod(i, cells);
    vec2 b = mod(i + 1.0, cells);
    vec4 h = hash4(fract(fract(vec4(a.x, b.x, a.x, b.x) * 0.1031) + fract(vec4(a.y, a.y, b.y, b.y) * 0.7367)));
    vec2 row = mix(h.xz, h.yw, f.x);
    return mix(row.x, row.y, f.y);
}

float light(vec3 c) {
    return dot(c, vec3(0.299, 0.587, 0.114));
}

float bump(float x, float middle, float wide) {
    float d = (x - middle) / wide;
    return exp(-d * d);
}

// How high the conifers of one row stand at x, which counts trees, 0 to 1. They grow in stands, tall and low, with
// gaps. 'up' is how high the pixel is: the boughs step out toward the foot of each tree.
float trees(float x, float seed, float up) {
    float stand = 0.42 + 0.58 * wave(x * 0.23 + seed * 7.3);
    float high = 0.0;
    for (int n = 0; n < 2; n++) {
        float a = x * (n == 0 ? 1.0 : 0.71) + float(n) * 0.37;
        float c = floor(a);
        float r = hash(c + float(n) * 171.0 + seed * 31.0);
        float own = fract(r * 41.7);
        float off = abs(a - c - 0.5 - 0.42 * (own - 0.5));
        float bough = 1.0 + 0.55 * (fract(up * 6.5 + own * 5.0) - 0.5);
        float t = max(1.0 - off * (2.5 + 0.9 * fract(r * 17.3)) * bough, 0.0);
        high = max(high, t * (0.62 + 0.38 * t) * (0.25 + 0.75 * r));
    }
    return high * stand;
}

// The trees down a slope at p, counted in trees: dark tips on a paler ground, 0 on a tree and 1 between them. Each
// column of trees starts at a height of its own, so no rows show.
float firs(vec2 p, float seed) {
    float c = floor(p.x);
    float own = hash(c + seed);
    float at = p.y + own * 7.0;
    float row = floor(at);
    float f = at - row;
    float r = hash(c * 7.0 + row * 3.0 + seed);
    float off = abs(p.x - c - 0.5 - 0.3 * (r - 0.5));
    float tree = smoothstep(-0.10, 0.45, f * (0.75 + 0.6 * r) - 1.35 * off) * (1.0 - smoothstep(0.42, 1.0, f));
    return 1.0 - tree * (0.6 + 0.4 * own);
}

// One depth of curtains at s, which runs along the wind, in curtains. In each stretch hangs one: a clear front at
// its left, where it is going, then folds and a long tail. Returns how thick it is, 0 to 1.
float curtain(float s, float cells, float seed, float rain) {
    float c = floor(s);
    float r = hash(mod(c, cells) + seed * 171.0);
    float d = s - c - 0.22 * r;
    if (d <= 0.0) return 0.0;
    float long1 = (0.44 + 0.32 * fract(r * 23.7)) * (0.68 + 0.30 * rain);
    float tail = 1.0 - smoothstep(0.18 * long1, long1, d);
    if (tail <= 0.0) return 0.0;
    float folds = loop(s * 11.0, cells * 11.0, seed * 37.0);
    return smoothstep(0.0, 0.085, d) * tail * (0.66 + 0.34 * fract(r * 57.1)) * (0.62 + 0.55 * folds);
}

// The threads of rain in the curtains: long, fine and falling, 0 to 1. Every column of them is at a height of its own.
float threads(float s, float y, float fine, float fall, float t) {
    float shift = 2.0 * hash(floor(s * fine) + 9.0);
    return noise(vec2(s * fine, y * 2.6 - t * fall + shift), vec2(4096.0, HOUR * fall));
}

// Lays a color behind what is seen so far: 'seen.a' is how much still shows through.
vec4 over(vec4 seen, vec3 color, float cover) {
    return vec4(seen.rgb + color * (cover * seen.a), seen.a * (1.0 - cover));
}

// Ridge i, 0 the farthest and 5 the nearest, behind what is seen so far. d is how far p is below its smooth line, and
// 'size' how much its rough shape adds to that, at most 0.12 of it up or down. 'wet' is the rain and its gust.
vec4 ridge(vec4 seen, float i, vec2 p, float d, float size, float tall, float px, vec3 mist, vec3 ink, vec3 bright, vec2 wet, float t) {
    float k = i / 5.0;
    float room = mix(0.0085, 0.040, k * k);
    float high = room * 2.5;
    float pour = wet.x * wet.x;
    // Nothing of it, nor of the spray over it, is higher than this: a pixel above works out none of it.
    if (d < -0.12 * size - high - 0.05 * pour || seen.a < 0.004) return seen;

    d -= size * ((wave(p.x * 1.7 + i * 17.7 + 53.0) - 0.5) * mix(0.17, 0.11, k) + (wave(p.x * 4.7 + i * 14.3 + 82.0) - 0.5) * 0.070);
    float e = d;
    if (d < 0.02 && d > -high) e += high * trees(p.x / room + i * 13.0, i + 1.0, -d / high);
    else if (d >= 0.02) e += 0.25 * high;
    // A heavy rain bursts on the tree tops, and its spray hangs over them.
    if (pour > 0.05 && abs(d + 0.5 * high) < 0.12) {
        float drift = wave(p.x * 8.0 + i * 11.0 + 90.0) * wave(p.x * 3.1 + i * 7.0 + 70.0);
        float spray = pour * mix(0.5, 1.0, k) * exp(-abs(d + 0.5 * high) / mix(0.016, 0.040, k)) * drift * (0.3 + 1.2 * wet.y);
        seen = over(seen, mix(mist, bright, 0.35), spray * mix(0.35, 1.0, dark));
    }
    float edge = px * (i > 0.5 ? 1.1 : 1.7);
    float body = smoothstep(-edge, edge, e);
    if (body <= 0.0) return seen;

    // Dark at the crest, and into the mist below it.
    float deep = max(e, 0.0) / tall;
    float worn = 1.0 - mix(0.82, 0.50, k) * smoothstep(0.0, mix(0.085, 0.20, k), deep);
    // Trees down the near slopes, lost in the mist farther down.
    if (i > 2.5 && d > 0.0 && d < 9.0 * high) {
        float pale = firs(vec2(p.x / room * 1.6 + i * 9.0, d / (high * 0.70)), i * 31.0);
        worn *= 1.0 - 0.24 * pale * smoothstep(0.0, 0.6 * high, d) * exp(-d / (high * 3.0));
    }
    // Mist climbs out of the trees in slow tufts, most of it when the rain has just gone.
    float puff = noise(vec2(p.x * 3.4 + i * 5.0 - 0.0125 * t + 60.0, p.y * 6.5 + 0.0225 * t + i * 11.0), vec2(45.0, 81.0));
    worn *= 1.0 - smoothstep(0.48, 0.92, puff) * smoothstep(0.0, 0.05, deep) * mix(0.70, 0.45, wet.x);
    float tone = mix(0.17, 0.97, k * mix(0.80 + 0.20 * k, 1.36 - 0.36 * k, dark));
    return over(seen, mix(mist, ink, tone * worn), body);
}

// The rain that hangs before ridge i, or in the sky for 0: an even veil and a curtain. 'thick' is how thick each is.
vec4 hung(vec4 seen, float i, float s, float line, float rain, vec2 thick, vec3 cloth, vec3 bright, float sheen, float t) {
    if (seen.a < 0.004) return seen;
    float k = i / 5.0;
    float a = thick.x * (1.0 - 0.5 * k);
    float cells = floor(74.0 + 56.0 * k);
    float c = curtain(s / (1.0 + 0.45 * k) + t / HOUR * cells + i * 3.37 + 40.0, cells, i + 3.0, rain);
    c = min(c * (0.55 + 0.90 * line) * (0.95 - 0.29 * k) * thick.y, 0.94);
    return over(seen, mix(cloth, bright, max(line - 0.5, 0.0) * 0.5 * sheen), a + c * (1.0 - a));
}

// Drops seen one by one. q is already slanted. Each column has a pace of its own, a whole number of rows in an
// hour, and each drop its place in the column, its length, width and brightness. 'many' is how many there are:
// a drop fades in as that rises.
float drops(vec2 q, float room, float gap, float tall, float wide, float pace, float seed, float many, float t) {
    float c = floor(q.x / room);
    float own = hash(c + seed * 7.0);
    float rows = floor(HOUR * pace * (0.84 + 0.32 * own) / gap);
    float y = q.y / gap - t / HOUR * rows + own * 17.0;
    float row = floor(y);
    float r = hash(mod(row, rows) + own * 977.0);
    float there = clamp((many - r) / 0.12, 0.0, 1.0);
    if (there <= 0.0) return 0.0;
    float a = fract(r * 57.3);
    float b = fract(r * 131.7);
    float off = abs(q.x / room - c - mix(0.10, 0.90, a)) * room / (wide * (0.65 + 0.7 * b));
    if (off >= 1.0) return 0.0;
    float size = tall / gap * (0.55 + 0.75 * b);
    float along = (y - row - 0.96 + size) / size;
    // Faint at the tail, brightest near the head, and soft at both ends.
    float body = smoothstep(0.0, 0.80, along) * (1.0 - smoothstep(0.84, 1.0, along));
    float across = 1.0 - off * off;
    return across * across * body * there * (0.40 + 0.60 * fract(r * 311.0));
}

// How much of a pixel is inside an edge that is d away.
float fill(float d, float px) {
    return clamp(0.5 - d / px, 0.0, 1.0);
}

// Over the log, with fade at 1, the scene goes over into the theme's page lower down, where the newest lines are.
float ground(float y) {
    return y < 0.66 ? 0.80 * clamp((y - 0.46) / 0.20, 0.0, 1.0) : 0.80 + 0.20 * clamp((y - 0.66) / 0.18, 0.0, 1.0);
}

// How much c, a pixel of what is drawn on the page, belongs to a picture rather than to text: 0 on the way
// from the page to the text's color or the dim text's, 1 away from both.
float picture(vec3 c, vec3 page, vec3 ink, vec3 faint) {
    vec3 o = c - page;
    vec3 a = ink - page;
    vec3 b = faint - page;
    float off = min(length(o - a * clamp(dot(o, a) / max(dot(a, a), 0.0001), 0.0, 1.0)),
                    length(o - b * clamp(dot(o, b) / max(dot(b, b), 0.0001), 0.0, 1.0)));
    return smoothstep(0.015, 0.045, off);
}

vec4 sk_main(vec2 xy) {
    vec4 drawn = vec4(sk_eval_content(xy));
    float v = xy.y / resolution.y;
    if (v > 0.84 && wallpaper < 0.5 && fade >= 1.0) return vec4(drawn);

    // Not over text: a pixel that differs from the background is text or a line. Faint text over the
    // scene gets more of its own contrast, up to the full text's, as the page behind it is busier now.
    vec3 paper = vec3(bg.rgb);
    vec3 page = paper * drawn.a;
    float mark = length(drawn.rgb - page);
    float full = length(vec3(fg.rgb) - paper);
    // How much the valley has the screen to itself: 1 as a wallpaper, and over the log 0 with fade at 1.
    float whole = 1.0 - clamp(fade, 0.0, 1.0) * (1.0 - wallpaper);
    float under = ground(v) * (1.0 - whole);
    vec3 letters = drawn.rgb;
    if (mark > 0.002) {
        float gain = 1.0 + (clamp(full * 0.85 / mark, 1.0, 2.1) - 1.0) * (1.0 - under);
        // A picture keeps its own colors: only text, on the way from the page to its color, gets more contrast.
        if (gain > 1.0 && mark > 0.008) gain = mix(gain, 1.0, picture(drawn.rgb, page, vec3(fg.rgb) * drawn.a, vec3(dim.rgb) * drawn.a));
        letters = clamp(page + (drawn.rgb - page) * gain, 0.0, 1.0);
    }
    // Text and pictures (icons, photos, emoji) are opaque, and Kolahal draws the page a step under
    // opaque: a pixel at full alpha is covered, whatever its color, and the scene stays behind it.
    float open = (1.0 - clamp(mark * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, drawn.a));
    if (open <= 0.0) return vec4(vec4(letters, drawn.a));

    float small = min(resolution.x, 0.60 * resolution.y);
    float px = 1.0 / small;
    float tall = resolution.y * px;
    float x = (xy.x - 0.5 * resolution.x) * px;
    float y = xy.y * px;
    float rain = clamp(amount * 0.5, 0.0, 1.0);
    float pour = rain * rain;
    float t = mod(time * speed, HOUR);

    // Where the first and the last ridge stand: higher where it gives way to the newest lines.
    vec2 span = tall * vec2(mix(0.255, 0.415, whole), mix(0.610, 0.925, whole));

    float size = min(1.0, (span.y - span.x) / 1.1);

    // The hour: day, the warm ends of it, and night.
    float h = date.w / 3600.0;
    float day = smoothstep(5.0, 8.5, h) * (1.0 - smoothstep(16.5, 20.0, h));
    float warm = clamp(bump(h, 6.5, 1.3) + bump(h, 18.0, 1.6), 0.0, 1.0);

    // The colors: the theme's gold (lighter and warmer on a light theme, whose gold is a dark one, for text), a red
    // for the low sun, the mist where the light is, and an ink that is bluer far off and deeper close by. Under a
    // heavy rain the mist is colder and a little darker. 'cloth' is a curtain, paler than the trees and darker than
    // the bright sky, so it is seen before both, and 'bright' the light in it; 'shine' is the opening in the sky.
    vec3 gold = vec3(warn.rgb);
    vec3 ember = vec3(error.rgb);
    vec3 blue = vec3(0.22, 0.44, 0.68);
    vec3 mist;
    vec3 inkBack;
    vec3 inkFront;
    vec3 cloth;
    vec3 bright;
    vec3 shine;
    if (dark > 0.5) {
        vec3 pine = mix(mix(vec3(info.rgb), vec3(good.rgb), 0.5), blue, 0.45);
        mist = mix(paper, pine, mix(0.20, 0.36, day));
        mist = mix(mist, mix(gold, ember, 0.25), warm * 0.05 * (1.0 - 0.75 * rain));
        mist = mix(mist, mix(paper, pine, 0.27), rain * 0.45);
        inkBack = mix(paper * 0.85, pine, 0.12);
        inkFront = mix(paper * 0.28, pine, 0.055);
        cloth = mix(mist, mist * 1.22, 1.0 - 0.6 * pour);
        bright = mix(pine, vec3(fg.rgb), 0.35);
        shine = mix(mix(vec3(fg.rgb), pine, 0.45), mix(gold, ember, 0.20), max(warm, 0.55 * day));
    } else {
        vec3 slate = mix(mix(vec3(info.rgb), vec3(fg.rgb), 0.50), blue, 0.12);
        gold = mix(gold, vec3(1.0, 0.74, 0.44), 0.72);
        ember = mix(ember, vec3(0.93, 0.47, 0.36), 0.60);
        mist = mix(mix(paper, vec3(1.0), 0.55), mix(paper, vec3(info.rgb), 0.34), 1.0 - day);
        mist = mix(mist, mix(gold, ember, 0.25), warm * 0.20 * (1.0 - 0.75 * rain));
        mist = mix(mist, mix(paper, slate, 0.36), rain * 0.75);
        inkBack = mix(slate, paper, 0.14);
        inkFront = mix(slate, vec3(fg.rgb), 0.25 * (1.0 - day));
        cloth = mix(mist, inkBack, 0.20 + 0.10 * pour);
        bright = mix(paper, vec3(1.0), 0.4);
        shine = mix(vec3(1.0), gold, 0.75 * warm);
    }

    // The light: an opening in the sky, low over the far ridge and left of the middle.
    vec2 ds = vec2(x + 0.17, y - span.x + 0.093 * min(1.0, tall / 2.17));
    float glow = exp(-dot(ds * vec2(0.9, 1.8), ds * vec2(0.9, 1.8)) * 5.0);

    // The window's light in the wet air.
    vec3 lamp = mix(gold, vec3(1.0, 0.82, 0.52), 0.45);
    vec2 w = vec2(9.0, 9.0);
    float lit = 0.0;
    float dusky = mix(0.62, 1.0, max(dark, 1.0 - day));
    if (abs(x - HOUSE) < 0.42 && y > span.x) {
        w = vec2(x - HOUSE, y - mix(span.x, span.y, HOLLOW.x) - size * HOLLOW.y);
        float r2 = dot(w + vec2(-0.006, 0.015), w + vec2(-0.006, 0.015));
        lit = (exp(-r2 * 900.0) * 0.40 + exp(-sqrt(r2 + 0.0004) * 15.0) * (0.26 + 0.24 * rain)) * dusky
            * (1.0 - smoothstep(0.25, 0.42, abs(w.x)));
    }

    float s = x + SLANT * y + 0.030 * y * y;
    float gust = loop(0.045 * t + s * 0.6 + 20.0, 162.0, 5.0);

    // In a downpour whole sheets of rain are blown past one after another.
    float sheet = 0.5;
    if (pour > 0.02) sheet = smoothstep(0.12, 0.88, loop(s * 3.4 + 0.25 * y + t / HOUR * 300.0 + 40.0, 300.0, 9.0));

    // What all depths of rain share: how it hangs from the clouds, how thick its curtains and its even veil are (the
    // sheets are in the veil), and how much of the light is in it.
    float hang = smoothstep(0.02 * tall, 0.92 * span.x, y);
    float force = smoothstep(0.0, 0.30, rain) * (0.72 + 0.28 * rain);
    float even = 0.09 * rain + 0.55 * pour * sheet;
    float sheen = mix(0.42, 0.20, dark);
    cloth = mix(cloth, shine, glow * mix(0.20, 0.16, dark) * (1.0 - 0.75 * pour));
    cloth = mix(cloth, bright, clamp((sheet - 0.4) * pour * sheen, 0.0, 1.0));

    // From the front to the back: what is laid so far, and in 'a' how much of what is behind it is still seen. The
    // ridges come in from the left and the right by turns, and stand closer together far off.
    vec4 seen = vec4(0.0, 0.0, 0.0, 1.0);
    float bend = size * x / (0.55 + abs(x));
    vec2 p = vec2(x, y);
    vec2 wet = vec2(rain, gust);
    vec3 air = mix(mist, shine, glow * 0.06 * (1.0 - rain));
    vec3 mild = mix(inkBack, inkFront, 0.35);
    if (rain > 0.0) seen = over(seen, cloth, 0.5 * even * hang);
    seen = ridge(seen, 5.0, p, y - span.y - 0.460 * bend, size, tall, px, air, inkFront, bright, wet, t);

    // The house stands in the hollow behind the nearest ridge.
    if (lit > 0.0) {
        // Low bushes around its foot, with the window's light on the grass before it.
        if (abs(w.x) < 0.12 && abs(w.y) < 0.05) {
            float bush = w.y + 0.016 * wave(w.x * 95.0 + 40.0) * smoothstep(0.018, 0.045, abs(w.x)) - 0.001;
            float bank = smoothstep(-px, px, bush) * (1.0 - smoothstep(0.0, 0.034, w.y)) * (1.0 - smoothstep(0.050, 0.110, abs(w.x)));
            float spill = exp(-(w.x - 0.006) * (w.x - 0.006) * 1600.0 - max(w.y, 0.0) * 55.0) * 0.5 * dusky;
            seen = over(seen, mix(mix(mist, inkBack, 0.75), lamp, spill), bank * 0.8);
        }
        if (abs(w.x) < 0.07 && abs(w.y) < 0.09) {
            float up = -w.y;
            vec2 pane = abs(w + vec2(-0.006, 0.0150));
            float glass = fill(max(pane.x - 0.0088, pane.y - 0.0070), px) * (1.0 - 0.55 * fill(pane.x - 0.0008, px));
            seen = over(seen, lamp * mix(0.90, 1.0, dark), glass);
            // Walls under a steep thatched roof with a wide, softly bent edge.
            float slope = clamp((up - 0.0265) / 0.044, 0.0, 1.0);
            float roof = max(abs(w.x) - mix(0.051, 0.017, sqrt(slope)), max(0.0265 - 1.6 * w.x * w.x - up, up - 0.0705));
            float wall = max(abs(w.x) - 0.032, max(-up, up - 0.034));
            float cap = max(abs(w.x) - 0.021, abs(up - 0.0715) - 0.0026);
            float body = fill(min(min(roof, cap), wall), px);
            vec3 thatch = mix(mix(inkFront, mist, 0.10), mix(mist, inkBack, 0.40), 0.55 * slope * step(0.0265, up) + 0.25 * step(roof, 0.0));
            thatch = mix(thatch, lamp, 0.35 * lit * step(up, 0.0265));
            seen = over(seen, thatch, body);
        }
        seen = over(seen, lamp, lit);
    }

    seen = ridge(seen, 4.0, p, y - mix(span.x, span.y, 0.814) + 0.422 * bend, size, tall, px, air, mix(inkBack, inkFront, 0.82), bright, wet, t);
    // The threads of the curtains are the same at every depth, and worked out only where a curtain is still seen.
    float line = rain > 0.0 && seen.a > 0.004 ? threads(s, y, 58.0, 2.0, t) : 0.5;
    if (rain > 0.0) seen = hung(seen, 3.0, s, line, rain, vec2(even, force) * hang, cloth, bright, sheen, t);
    seen = ridge(seen, 3.0, p, y - mix(span.x, span.y, 0.625) - 0.384 * bend, size, tall, px, air, mild, bright, wet, t);
    seen = ridge(seen, 2.0, p, y - mix(span.x, span.y, 0.430) + 0.346 * bend, size, tall, px, air, inkBack, bright, wet, t);
    if (rain > 0.0) seen = hung(seen, 1.0, s, line, rain, vec2(even, force) * hang, cloth, bright, sheen, t);
    seen = ridge(seen, 1.0, p, y - mix(span.x, span.y, 0.228) - 0.308 * bend, size, tall, px, air, inkBack, bright, wet, t);
    seen = ridge(seen, 0.0, p, y - span.x + 0.270 * bend, size, tall, px, air, inkBack, bright, wet, t);
    if (rain > 0.0) seen = hung(seen, 0.0, s, line, rain, vec2(even, force) * hang, cloth, bright, sheen, t);

    vec3 color = seen.rgb;
    if (seen.a > 0.004) {
        vec3 sky = mix(paper, mist, smoothstep(0.10 * span.x, 1.08 * span.x, y));
        // Low clouds, with the light under them.
        if (rain > 0.0 && y < 1.3 * span.x) {
            float at = y / span.x - 0.34 - 0.20 * loop(x * 1.7 + 0.010 * t + 30.0, 36.0, 3.0);
            float bank = smoothstep(-0.12, 0.10, at) * (1.0 - smoothstep(0.08, 0.34, at)) * smoothstep(0.0, 0.4, rain) * (1.0 - 0.8 * glow);
            sky = mix(sky, mix(mix(mist, inkBack, 0.20), paper * 0.92, dark), bank * mix(0.75, 0.50, dark));
        }
        sky = mix(sky, shine, glow * mix(0.30, mix(0.26, 0.74, max(warm, 0.7 * day)), dark) * (1.0 - 0.72 * pour - 0.15 * rain));
        // The sun or the moon, only when the rain has nearly gone.
        float bare = 1.0 - smoothstep(0.04, 0.30, rain);
        if (bare > 0.0) {
            float disc = fill(length(ds) - 0.076, 2.0 * px);
            vec3 face = mix(mix(gold, ember, 0.45 * warm + 0.15), mix(vec3(fg.rgb), paper, 0.15), (1.0 - day) * (1.0 - warm) * dark);
            face = mix(face, gold, (1.0 - day) * 0.7 * (1.0 - dark));
            sky = mix(sky, face, disc * bare * mix(0.72, 0.66, dark) * (1.0 - 0.35 * smoothstep(-0.05, 0.076, ds.y)));
        }
        color += sky * seen.a;
    }

    // The rain close by: many fine drops, fewer longer ones, and now and then one so near that it is only a soft gleam.
    if (rain > 0.0) {
        vec2 q = vec2(x + SLANT * y, y);
        float thin = max(1.1 * px, 0.0016);
        float a = drops(q, 0.019, 0.31, 0.060, thin, 0.95, 5.0, 0.10 + 0.75 * rain, t) * 0.30
            + drops(q + vec2(0.007, 0.1), 0.047, 0.55, 0.115, thin * 1.25, 1.45, 3.0, 0.06 + 0.66 * rain, t) * 0.42
            + drops(q + vec2(0.043, 0.3), 0.170, 1.30, 0.260, thin * 3.4, 2.10, 8.0, 0.75 * rain, t) * (0.12 + 0.12 * rain);
        if (a > 0.0) {
            a *= (0.45 + 0.85 * gust) * smoothstep(0.0, 0.25, rain) * mix(0.35, 1.0, smoothstep(0.06, 0.45, v));
            // Pale before the dark trees and dark before a light theme's pale air; warm where the light is.
            vec3 water = mix(mix(mist, vec3(fg.rgb), 0.62), shine, 0.55 * glow * (1.0 - 0.8 * pour));
            if (dark < 0.5) water = mix(mix(mist, vec3(1.0), 0.5), inkBack, smoothstep(0.52, 0.70, light(color)));
            float near1 = clamp(lit * 2.2, 0.0, 1.0);
            water = mix(water, lamp, 0.75 * near1);
            a *= mix(1.25, 0.62 + 0.55 * glow, dark) + 0.9 * near1;
            color = mix(color, water, clamp(a, 0.0, 0.85));
        }
    }

    // Over the log the scene stays something the theme's text reads on: in a dark theme what is brighter than that
    // rises a third as fast, and in a light one what is dark goes toward the page.
    if (wallpaper < 0.5) {
        float lum = light(color);
        if (dark > 0.5 && lum > 0.27) color *= (0.27 + (lum - 0.27) * 0.35) / lum;
        if (dark < 0.5 && lum < 0.72) {
            float want = 0.62 + 0.10 * exp(-(0.72 - lum) / 0.10);
            color = mix(color, paper, clamp((want - lum) / max(light(paper) - lum, 0.01), 0.0, 1.0));
        }
        color = mix(color, paper, under);
    }
    // Dither, so the long gradients have no bands.
    color = clamp(color + (hash2(xy) - 0.5) / 255.0, 0.0, 1.0);

    return vec4(vec4(mix(letters, color, open), mix(drawn.a, 1.0, open)));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"windows": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Windows
// @description An apartment block that follows the hour, with a floor for each day of the week, as many windows lit on a floor as that day had screen time
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.16.0
// @tags scene, night, screen time
// @suits dark good, light good, wallpaper poor
// @param d1 0.0..1.0 = 0.0 Six days ago @follow screen.d1
// @param d2 0.0..1.0 = 0.0 Five days ago @follow screen.d2
// @param d3 0.0..1.0 = 0.0 Four days ago @follow screen.d3
// @param d4 0.0..1.0 = 0.0 Three days ago @follow screen.d4
// @param d5 0.0..1.0 = 0.0 Two days ago @follow screen.d5
// @param d6 0.0..1.0 = 0.0 Yesterday @follow screen.d6
// @param d7 0.0..1.0 = 0.0 Today @follow screen.d7
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
//
// A block of seven floors seen from the street, the oldest day at the bottom and today on top, behind a
// balcony rail in the accent color. Each floor has eight windows, and as many of them are lit as an
// eighth of the week's highest day goes into that day's screen time: all eight on the highest day.
// Each parameter follows Kolahal's screen time for its day; without usage access they stay at 0, and no
// window is lit.
// Which ones is fixed for each floor and looks random, so a floor fills like a lived-in one. A lit
// window is a room: a lamp under a curtain or a blind, the cool light of a screen, a plant or someone's
// shadow. In a light theme it is the block by day, and a lit window is one with its blind up and its
// room showing, against the pale blinds of the others. The street lamp lights the foot of the wall, and
// the hour colors the sky. Over the log the street gives way to the page, as much as fade says. Only the
// window a pixel is in, and its neighbor, are worked out. It is still,
// so it is drawn again only when a value or the minute changes.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform vec4 date;
uniform float dark;
uniform float wallpaper;
uniform float d1;
uniform float d2;
uniform float d3;
uniform float d4;
uniform float d5;
uniform float d6;
uniform float d7;
uniform float fade;
uniform vec4 bg;
uniform vec4 fg;
uniform vec4 dim;
uniform vec4 accent;

// The block, in parts of the scene's height from the top and across from the middle: the top of its
// cornice, the top of today's floor, a floor's height, the foot of the oldest floor, the pavement and
// the kerb, and float its width. Its windows stand in pairs in four bays.
const float ROOF = 0.125;
const float TOP = 0.138;
const float FH = 0.073;
const float BASE = 0.649;
const float STREET = 0.735;
const float KERB = 0.772;
const float HALF = 0.18;
const float BAY = 0.09;
// Half a window's width, how far below its floor's top it starts, and its height.
const float WW = 0.013;
const float WT = 0.016;
const float WH = 0.040;
// The street lamp's post across, and the middle of its lantern.
const float LAMPX = -0.205;
const vec2 LAMP = vec2(-0.177, 0.621);

// A number from 0 to 1 that looks random for each n or p (Dave Hoskins' hashes without sine).
float hash(float n) {
    float p = fract(n * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

float hash2(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Smooth noise along a line and over the plane, 0 to 1.
float noise1(float x) {
    float at = floor(x);
    float f = fract(x);
    return mix(hash(at), hash(at + 1.0), f * f * (3.0 - 2.0 * f));
}

float noise2(vec2 p) {
    vec2 at = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash2(at), hash2(at + vec2(1.0, 0.0)), f.x),
        mix(hash2(at + vec2(0.0, 1.0)), hash2(at + vec2(1.0, 1.0)), f.x), f.y);
}

// How much of morning, day, evening and night there is at hour h.
vec4 hours(float h) {
    float morning = smoothstep(5.0, 6.3, h) * (1.0 - smoothstep(9.3, 10.7, h));
    float day = smoothstep(9.3, 10.7, h) * (1.0 - smoothstep(16.2, 17.3, h));
    float evening = smoothstep(16.2, 17.3, h) * (1.0 - smoothstep(18.9, 20.0, h));
    vec4 w = vec4(morning, day, evening, 0.0);
    w.w = 1.0 - w.x - w.y - w.z;
    return w;
}

// The hour's colors for the theme. A dark one keeps its light text readable: each hour is a night with
// that hour's color, darkened, in it. A light one has no dark sky: its night is a pale, moonlit one.
vec4 themed(vec4 w) {
    vec4 deep = vec4(w.xyz * 0.19, 1.0 - 0.60 * (w.x + w.y + w.z));
    vec4 pale = vec4(w.x + 0.50 * w.w, w.y + 0.10 * w.w, w.z + 0.32 * w.w, 0.08 * w.w);
    return dark > 0.5 ? deep : pale;
}

// A color of the scene at this hour: its morning, day, evening and night colors, weighed by w.
vec3 tint(vec4 w, vec3 morning, vec3 day, vec3 evening, vec3 night) {
    return morning * w.x + day * w.y + evening * w.z + night * w.w;
}

// The sky from the top down to the roofs, which hide its foot. A dark theme has skies of its own, all dark
// enough for light text, with the hour's color low down; w is then the hour's own weights. A light theme's
// are pale, and w is its weights from [themed]. At night a town's glow is low in the sky.
vec3 skyAt(float v, vec4 w) {
    vec3 top;
    vec3 mid;
    vec3 low;
    if (dark > 0.5) {
        top = tint(w, vec3(0.100, 0.135, 0.215), vec3(0.090, 0.135, 0.185), vec3(0.085, 0.090, 0.180), vec3(0.035, 0.051, 0.110));
        mid = tint(w, vec3(0.175, 0.170, 0.250), vec3(0.125, 0.180, 0.215), vec3(0.180, 0.135, 0.220), vec3(0.075, 0.090, 0.180));
        low = tint(w, vec3(0.380, 0.250, 0.240), vec3(0.190, 0.225, 0.235), vec3(0.430, 0.230, 0.190), vec3(0.200, 0.165, 0.250));
    } else {
        top = tint(w, vec3(0.788, 0.847, 0.902), vec3(0.663, 0.796, 0.878), vec3(0.604, 0.627, 0.769), vec3(0.035, 0.051, 0.110));
        mid = tint(w, vec3(0.902, 0.875, 0.894), vec3(0.812, 0.886, 0.902), vec3(0.890, 0.718, 0.706), vec3(0.075, 0.090, 0.180));
        low = tint(w, vec3(0.973, 0.863, 0.784), vec3(0.933, 0.941, 0.875), vec3(0.965, 0.812, 0.624), vec3(0.200, 0.165, 0.250));
    }
    float s = clamp(v / 0.62, 0.0, 1.0);
    return s < 0.45 ? mix(top, mid, s / 0.45) : mix(mid, low, (s - 0.45) / 0.55);
}

// The share of the week's highest day for floor f, counted from the top: today is 0.
float dayOf(float f) {
    if (f < 0.5) return d7;
    if (f < 1.5) return d6;
    if (f < 2.5) return d5;
    if (f < 3.5) return d4;
    if (f < 4.5) return d3;
    if (f < 5.5) return d2;
    return d1;
}

// The order each floor's windows come on in, chosen so that a floor fills the way a lived-in one does:
// the place of each of its eight windows in that order, as the digits of a number in base 8, the first
// window from the left in the lowest digit. Floor f is counted from the top. Today's floor has the places
// 4 1 6 0 3 7 2 5 from the left, so its fourth window comes on first, then its second, then its seventh.
// Each number is less than 2^24, which a float holds exactly.
float orderOf(float f) {
    if (f < 0.5) return 11252108.0;
    if (f < 1.5) return 9239062.0;
    if (f < 2.5) return 12988227.0;
    if (f < 3.5) return 7628257.0;
    if (f < 4.5) return 10047583.0;
    if (f < 5.5) return 4033834.0;
    return 15740109.0;
}

// How lit windows k and k2 of floor f are, 0 to 1: those whose place is less than the day's share of
// eight, rounded, are lit. Between two values a window comes on softly.
vec2 litOf(float f, float k, float k2, float share) {
    float order = orderOf(f);
    // 8 to the power of each window's number, multiplied up, so that it is exact.
    vec2 digit = vec2(1.0);
    for (int i = 0; i < 7; i++) {
        if (float(i) < k) digit.x *= 8.0;
        if (float(i) < k2) digit.y *= 8.0;
    }
    vec2 place = mod(floor(order / digit), 8.0);
    float eighths = clamp(share, 0.0, 1.0) * 8.0;
    return vec2(smoothstep(place.x + 0.4, place.x + 0.6, eighths), smoothstep(place.y + 0.4, place.y + 0.6, eighths));
}

// The middle of window k across.
float windowX(float k) {
    float b = floor(k * 0.5);
    return -HALF + b * BAY + (k - 2.0 * b > 0.5 ? 0.063 : 0.027);
}

// How far p is outside a box around c with float sizes s: less than 0 inside.
float box(vec2 p, vec2 c, vec2 s) {
    vec2 d = abs(p - c) - s;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
}

// How near p is to the line from a to b.
float stroke(vec2 p, vec2 a, vec2 b) {
    vec2 ab = b - a;
    return length(p - a - ab * clamp(dot(p - a, ab) / dot(ab, ab), 0.0, 1.0));
}

// How much a pot plant on the sill covers q (from the middle of the glass's top): a pot, and a fan of five
// leaves over it.
float plantAt(vec2 q, float hw, float hh, float tone) {
    vec2 r = q - vec2((tone - 0.5) * hw, hh);
    float pot = box(r, vec2(0.0, -hh * 0.06), vec2(hw * 0.20, hh * 0.06));
    vec2 l = r - vec2(0.0, -hh * 0.12);
    float a = atan(l.x, -l.y) + 0.3 * (tone - 0.5);
    float lobe = 0.5 + 0.5 * cos(a * 10.13);
    float reach = hh * 0.36 * (0.25 + 0.75 * lobe * lobe) * (1.0 - smoothstep(1.2, 1.5, abs(a)));
    float plant = min(pot, (length(l) - reach) * 0.6);
    return clamp(0.5 - plant / (hw * 0.05), 0.0, 1.0);
}

// The inside of a lit window by night, seen from the street. q is from the middle of the glass's top, in
// the scene's units, hw float the glass's width and hh its height; kind and tone are the window's own.
vec3 roomByNight(vec2 q, float hw, float hh, float kind, float tone) {
    float gx = q.x / hw;
    float gy = q.y / hh;
    vec3 warm = mix(vec3(1.0, 0.62, 0.30), vec3(1.0, 0.80, 0.52), tone);
    // From below, the ceiling is seen, brightest under the lamp, and the back wall under it.
    vec3 c = warm * (0.50 + 0.50 * exp(-gx * gx * 1.2 - (gy - 0.06) * (gy - 0.06) * 6.0));
    c *= 1.0 - 0.14 * smoothstep(0.26, 0.30, gy);
    if (kind < 0.30) {
        // Curtains drawn to the sides, each with its folds, gathered a little below the middle.
        vec3 cloth = mix(vec3(0.92, 0.42, 0.24), vec3(0.70, 0.55, 0.85), step(0.5, hash(tone * 91.0))) * (0.9 + 0.1 * tone);
        float side = 0.30 + 0.12 * tone - 0.08 * exp(-(gy - 0.62) * (gy - 0.62) * 30.0);
        float curtain = smoothstep(1.0 - side - 0.06, 1.0 - side, abs(gx));
        float folds = 0.72 + 0.28 * sin(abs(gx) * 34.0 + gy * 3.0);
        c = mix(c, cloth * folds * (0.55 + 0.25 * (1.0 - gy)), curtain);
    } else if (kind < 0.48) {
        // A roller blind, part of the way down, glowing through, with its bar along the foot.
        float down = 0.30 + 0.34 * tone;
        vec3 blind = mix(vec3(0.95, 0.70, 0.42), vec3(0.98, 0.86, 0.66), tone) * 0.66;
        c = mix(c, blind * (0.94 + 0.06 * sin(gy * 90.0)), step(gy, down));
        c *= 1.0 - 0.6 * (1.0 - smoothstep(0.0, 0.035, abs(gy - down - 0.02)));
    } else if (kind < 0.62) {
        // The cool light of a screen on the ceiling, and someone's head before it.
        vec3 cool = vec3(0.42, 0.58, 0.92);
        c = cool * (0.34 + 0.50 * exp(-(gx + 0.3) * (gx + 0.3) * 1.5 - (gy - 0.10) * (gy - 0.10) * 4.0));
        float head = length((q - vec2(hw * 0.25, hh * 0.80)) / vec2(1.0, 1.15)) - hw * 0.34;
        float shoulders = length((q - vec2(hw * 0.25, hh * 1.06)) / vec2(2.1, 1.0)) - hw * 0.42;
        c *= 1.0 - 0.75 * clamp(0.5 - min(head, shoulders) / (hw * 0.08), 0.0, 1.0);
    } else if (kind < 0.73) {
        // Someone's shadow on a thin curtain.
        float sx = (tone - 0.5) * hw * 0.8;
        vec2 hd = (q - vec2(sx, hh * 0.55)) / vec2(hw * 0.26, hh * 0.12);
        vec2 sh = (q - vec2(sx, hh * 0.98)) / vec2(hw * 0.80, hh * 0.27);
        float body = min((length(hd) - 1.0) * hw * 0.26, (length(sh) - 1.0) * hh * 0.27);
        body = min(body, box(q, vec2(sx, hh * 0.68), vec2(hw * 0.10, hh * 0.05)));
        float shadow = clamp(0.5 - body / (hw * 0.10), 0.0, 1.0);
        c = mix(c, warm * 0.82, 0.55) * (1.0 - 0.50 * shadow) * (0.93 + 0.07 * sin(gx * 40.0));
    } else if (kind < 0.87) {
        // A plant on the sill, against the light.
        c *= 1.0 - 0.82 * plantAt(q, hw, hh, tone);
    } else {
        // A venetian blind, closed, with the light between its slats.
        c *= 0.55 + 0.45 * smoothstep(0.10, 0.45, fract(gy * 15.0));
    }
    return c;
}

// The inside of a window with its blind up by day (a light theme). evening is how much its lamp is on.
vec3 roomByDay(vec2 q, float hw, float hh, float kind, float tone, float evening, vec3 sky) {
    float gx = q.x / hw;
    float gy = q.y / hh;
    vec3 c = mix(vec3(0.30, 0.26, 0.24), vec3(0.44, 0.38, 0.33), gy);
    vec3 warm = mix(vec3(0.95, 0.66, 0.40), vec3(0.98, 0.80, 0.58), tone);
    c = mix(c, warm * (0.62 + 0.25 * exp(-gx * gx - gy * gy * 4.0)), evening);
    // A curtain tied at each side, in a color of its own.
    vec3 cloth = tone < 0.33 ? vec3(0.78, 0.50, 0.40) : tone < 0.66 ? vec3(0.52, 0.62, 0.70) : vec3(0.80, 0.70, 0.46);
    float side = 0.24 + 0.08 * tone - 0.08 * exp(-(gy - 0.55) * (gy - 0.55) * 30.0);
    float curtain = smoothstep(1.0 - side - 0.05, 1.0 - side, abs(gx));
    c = mix(c, cloth * (0.82 + 0.18 * sin(abs(gx) * 34.0)), curtain);
    if (kind > 0.73 && kind < 0.87) {
        c = mix(c, vec3(0.24, 0.40, 0.24), plantAt(q, hw, hh, tone));
    }
    // The glass gives back the sky in its upper part, except where a casement stands open.
    bool open = kind < 0.5;
    float glazed = open ? step(0.55, gx) : 1.0;
    float shine = (0.30 + 0.25 * (1.0 - smoothstep(0.0, 0.6, gy))) * (0.6 + 0.4 * smoothstep(-0.2, 0.2, sin(gx * 2.0 - gy * 3.0 + tone * 6.0)));
    c = mix(c, sky, shine * glazed * (open && gx > 0.55 ? 1.6 : 1.0));
    return c;
}

// With fade at 1, the page is this shader's where it is the background, and the theme's own lower down,
// where the log ends.
// It starts lower than in other scenes, under the block's lowest floor.
float ground(float y) {
    return y < 0.66 ? 0.80 * clamp((y - 0.50) / 0.16, 0.0, 1.0) : 0.80 + 0.20 * clamp((y - 0.66) / 0.12, 0.0, 1.0);
}

// How much the scene has the screen to itself: 1 as a wallpaper, and over the log 0 with fade at 1.
float filled() {
    return 1.0 - clamp(fade, 0.0, 1.0) * (1.0 - wallpaper);
}

// How much c, a pixel of what is drawn on the page, belongs to a picture rather than to text: 0 on the way
// from the page to the text's color or the dim text's, 1 away from both.
float picture(vec3 c, vec3 page, vec3 ink, vec3 faint) {
    vec3 o = c - page;
    vec3 a = ink - page;
    vec3 b = faint - page;
    float off = min(length(o - a * clamp(dot(o, a) / max(dot(a, a), 0.0001), 0.0, 1.0)),
                    length(o - b * clamp(dot(o, b) / max(dot(b, b), 0.0001), 0.0, 1.0)));
    return smoothstep(0.015, 0.045, off);
}

// The scene at xy, without what is over it. It reads neither content nor a touch, so Kolahal can keep it as a
// picture and work it out again only when something it shows changes.
vec4 scene(vec2 xy) {
    float fill = filled();
    float under = ground(xy.y / resolution.y) * (1.0 - fill);

    // The scene is measured in its height from the middle of the screen, so a wider screen shows more of
    // the street. Over the log it is smaller as far as it gives way there, so the
    // block's floors stand above the newest lines.
    float unit = resolution.y * mix(0.86, 1.0, fill);
    vec2 p = vec2((xy.x - 0.5 * resolution.x) / unit, xy.y / unit - 0.075 * fill);
    float px = 1.0 / unit;
    float u = p.x;
    float v = p.y;

    float h = date.w / 3600.0;
    vec4 raw = hours(h);
    vec4 w = themed(raw);
    bool darkTheme = dark > 0.5;
    // The street lamp is on from dusk to morning; a light theme's is fainter.
    float lampOn = clamp(raw.w + 0.7 * raw.x + 0.85 * raw.z, 0.0, 1.0) * mix(0.45, 1.0, dark);
    // The weights the sky's colors take: see [skyAt].
    vec4 sw = darkTheme ? raw : w;
    vec3 lampColor = vec3(1.0, 0.72, 0.42);
    vec2 toLamp = p - LAMP;
    // The lamp's light on the wall behind it, which is a little farther away than the lantern.
    float lampLight = lampOn * 0.0022 / (dot(toLamp, toLamp) + 0.0016) * (0.45 + 0.55 * smoothstep(-0.04, 0.01, toLamp.y));
    vec3 wallColor = tint(w, vec3(0.80, 0.74, 0.70), vec3(0.84, 0.80, 0.73), vec3(0.82, 0.70, 0.63), vec3(0.085, 0.076, 0.092));
    vec3 color = vec3(0.0);

    if (v >= STREET) {
        // The street: a pavement of slabs, the kerb and the road, all in the lamp's pool of light.
        vec3 stone = mix(wallColor, vec3(0.55, 0.55, 0.56) * (wallColor.g + 0.05), 0.5) * 0.95;
        if (v < KERB) {
            float rowAt = (v - STREET) / 0.0095;
            float rowN = floor(rowAt);
            float joints = 1.0 - smoothstep(0.0, px * 1.2, min(fract(rowAt), 1.0 - fract(rowAt)) * 0.0095);
            float colAt = (u + 0.5 * hash(rowN)) / 0.034;
            joints = max(joints, 1.0 - smoothstep(0.0, px * 1.2, min(fract(colAt), 1.0 - fract(colAt)) * 0.034));
            color = stone * (0.92 + 0.08 * hash2(vec2(floor(colAt), rowN)) + 0.05 * (hash2(floor(p * 1100.0)) - 0.5)) * (1.0 - 0.25 * joints);
            // The foot of the wall throws a little shade on the pavement.
            color *= 0.82 + 0.18 * smoothstep(0.0, 0.010, v - STREET);
        } else if (v < KERB + 0.006) {
            color = stone * mix(1.15, 0.70, (v - KERB) / 0.006);
        } else {
            vec3 tar = (darkTheme ? mix(wallColor * 0.55, vec3(0.10, 0.10, 0.11), 0.4) : wallColor * 0.86) * (0.92 + 0.08 * hash2(floor(p * 1100.0)));
            // The wet road gives back the lamp and the light over the door as long streaks.
            float streak = exp(-(u - LAMP.x) * (u - LAMP.x) / 0.00012) * exp(-(v - KERB) / 0.20);
            float door = exp(-u * u / 0.00008) * exp(-(v - KERB) / 0.12);
            float wet = (0.30 * streak + 0.10 * door) * lampOn * dark;
            if (wet > 0.002) tar += lampColor * wet * (0.7 + 0.3 * noise2(vec2(u * 200.0, v * 30.0)));
            // A broken line along the road.
            float lane = (1.0 - smoothstep(0.0, px, abs(v - KERB - 0.070) - 0.0016)) * step(fract(u / 0.09), 0.55);
            tar = mix(tar, mix(vec3(0.90, 0.88, 0.80), tar, mix(0.35, 0.80, dark)), lane);
            color = tar;
        }
        vec2 pool = (p - vec2(LAMP.x, KERB - 0.004)) / vec2(0.11, 0.030);
        color += lampColor * lampOn * 0.55 * exp(-dot(pool, pool)) * (v < KERB ? 1.0 : 0.55) * mix(stone, vec3(1.0), 0.3);
    } else if (abs(u) < HALF + 0.002 && v >= ROOF) {
        // The block.
        float f = floor((v - TOP) / FH);
        float fy = v - TOP - f * FH;
        float grain = 0.94 + 0.07 * (hash2(floor(p * 1100.0)) - 0.5);
        vec3 wall = wallColor * grain;
        // Older paint is darker near the ground, and the sky lights the top of the wall more.
        wall *= (1.0 - 0.10 * smoothstep(0.45, BASE, v)) * (1.0 + mix(0.0, 0.45, dark) * (1.0 - smoothstep(ROOF, 0.55, v)));
        // Patches of older paint, and long streaks where rain has run down it.
        float weather = noise1(u * 120.0 + 9.0 * floor(v * 7.0));
        wall *= 1.0 + 0.10 * (weather - 0.5) - 0.06 * smoothstep(0.65, 0.95, weather);
        vec3 lit = lampColor * lampLight;
        float edge = HALF - abs(u);

        if (v < TOP) {
            // The cornice: a lit coping, a band, and a shadow under it.
            float c = (v - ROOF) / (TOP - ROOF);
            float shade = c < 0.25 ? 1.25 : c < 0.75 ? 1.05 - 0.15 * fract((u + HALF) / 0.012) : 0.62;
            color = wall * shade;
        } else if (f > 6.5) {
            // The ground floor: a sign band, two shops with their shutters down, and the door in the middle.
            float gy = v - BASE;
            color = wall * 0.92;
            if (gy < 0.010) {
                color = wall * (gy < 0.002 ? 1.2 : 0.75);
            } else if (abs(u) > 0.030 && edge > 0.014 && gy > 0.016 && v < STREET - 0.008) {
                float rib = 0.80 + 0.20 * smoothstep(0.2, 0.8, fract((v - BASE) / 0.0026));
                color = mix(wall, vec3(0.55, 0.57, 0.60) * (wallColor.g + 0.04), 0.6) * rib;
                color *= 1.0 - 0.3 * (1.0 - smoothstep(0.0, 0.004, gy - 0.016));
            } else if (abs(u) < 0.016 && gy > 0.016 && v < STREET - 0.002) {
                // The door: wood below, a lit stair behind its glass, a fanlight over it.
                vec3 hall = darkTheme ? vec3(0.92, 0.80, 0.60) * 0.50 : vec3(0.30, 0.30, 0.32);
                float glass = step(gy, 0.052) * step(0.004, abs(u)) * step(abs(u), 0.013) * step(0.022, gy);
                vec3 wood = vec3(0.30, 0.20, 0.14) * (wallColor.g * 0.9 + 0.08);
                color = mix(wood, hall, glass);
                if (gy < 0.020) color = hall * 0.8;
            } else if (abs(u) < 0.022 && gy > 0.010 && gy < 0.016) {
                color = wall * 0.7;
            }
            if (v > STREET - 0.008) color = wall * 0.62 * (0.9 + 0.1 * noise2(p * 300.0));
            // The lamp over the door.
            vec2 bulb = (p - vec2(0.0, BASE + 0.013)) / 0.0025;
            color += vec3(1.0, 0.80, 0.55) * exp(-dot(bulb, bulb)) * lampOn * 1.2;
            vec2 porch = (p - vec2(0.0, BASE + 0.028)) / vec2(0.030, 0.024);
            color += vec3(1.0, 0.78, 0.52) * wallColor * mix(0.6, 3.0, dark) * exp(-dot(porch, porch)) * lampOn;
            color += wall * lit * 2.5;
        } else {
            // A floor: its ledge along the foot, and two windows near this pixel.
            float b = floor((u + HALF) / BAY);
            float inBay = u + HALF - b * BAY;
            float k = clamp(2.0 * b + step(0.045, inBay), 0.0, 7.0);
            float cx = windowX(k);
            float share = dayOf(f);
            vec2 q = vec2(u - cx, fy - WT);
            float k2 = clamp(q.x < 0.0 ? k - 1.0 : k + 1.0, 0.0, 7.0);
            vec2 both = litOf(f, k, k2, share);
            float on = both.x;
            float kind = hash(f * 8.0 + k + 41.0);
            float tone = hash(f * 8.0 + k + 97.0);
            // The light of this window and of the one beside it on the wall around them.
            float on2 = k2 == k ? 0.0 : both.y;
            vec3 warm = vec3(1.0, 0.70, 0.40);
            float spill = 0.0;
            if (darkTheme) {
                float a1 = max(box(p, vec2(cx, TOP + f * FH + WT + 0.5 * WH), vec2(WW, 0.5 * WH)), 0.0);
                float a2 = max(box(p, vec2(windowX(k2), TOP + f * FH + WT + 0.5 * WH), vec2(WW, 0.5 * WH)), 0.0);
                vec2 fall = max(1.0 - vec2(a1, a2) / 0.016, 0.0);
                fall *= fall;
                spill = on * fall.x * fall.x + on2 * fall.y * fall.y;
            }
            color = wall + wall * lit * 2.2 + warm * spill * 0.10;

            // Stains under each sill, where the rain runs off it.
            float below = fy - (WT + WH + 0.0035);
            if (below > 0.0 && abs(q.x) < WW + 0.002) {
                float stain = (1.0 - smoothstep(0.0, 0.016 + 0.006 * noise1(u * 300.0), below)) * (0.4 + 0.6 * noise1(u * 420.0 + f * 9.0));
                color *= 1.0 - 0.16 * stain;
            }
            // The ledge under the floor, lit from above, and its shadow on the floor below.
            float ledge = FH - fy;
            if (ledge < 0.005) {
                color = wall * (ledge > 0.004 ? 1.35 : 1.10) + wall * lit * (ledge < 0.0012 ? 4.0 : 1.5);
            } else if (fy < 0.005) {
                color *= 0.55 + 0.45 * smoothstep(0.0, 0.005, fy);
            }
            // The lintel over the window.
            if (abs(q.x) < WW + 0.002 && q.y > -0.004 && q.y < 0.0) {
                color = wall * 0.96 * (q.y > -0.0012 ? 0.7 : 1.0) + wall * lit * 2.0;
            }
            // The sill, and its shadow.
            float sill = q.y - WH;
            if (abs(q.x) < WW + 0.003 && sill >= 0.0 && sill < 0.0035) {
                color = wall * (sill < 0.0008 ? 1.4 : 1.12) + warm * spill * 0.10 + wall * lit * 3.0;
            } else if (abs(q.x) < WW + 0.003 && sill >= 0.0035 && sill < 0.0065) {
                color *= 0.70 + 0.30 * smoothstep(0.0035, 0.0065, sill);
            }

            // Under a few windows, an air conditioner on its brackets, and the mark its water has left.
            float box1 = hash(f * 8.0 + k + 5.0);
            if (f > 0.5 && box1 < 0.11) {
                vec2 ac = q - vec2((box1 - 0.055) * 0.08, WH + 0.0115);
                if (abs(ac.x) < WW * 0.62 && abs(ac.y) < 0.0048) {
                    vec3 metal = mix(wall, vec3(0.86, 0.86, 0.84) * (wallColor.g * 0.9 + 0.1), 0.65);
                    color = metal * (ac.y < -0.0040 ? 1.2 : 0.95 - 0.10 * step(0.5, fract(ac.x / 0.0016)) * step(abs(ac.x), WW * 0.32));
                    color += wall * lit * 2.0;
                } else if (abs(ac.x) < WW * 0.62 && ac.y >= 0.0048 && ac.y < 0.0090) {
                    color *= 0.72 + 0.28 * smoothstep(0.0048, 0.0090, ac.y);
                } else if (abs(ac.x - WW * 0.3) < 0.0012 && ac.y >= 0.0090 && ac.y < 0.030) {
                    color *= 0.90;
                }
            }

            // The window: its frame, and in it a room or the glass.
            if (abs(q.x) < WW && q.y >= 0.0 && q.y < WH) {
                float frame = 0.0022;
                vec3 trim = darkTheme ? wall * 1.5 + vec3(0.012) : mix(wall, vec3(0.97, 0.96, 0.93), 0.7);
                vec2 g = vec2(q.x, q.y - frame);
                float hw = WW - frame;
                float hh = WH - 2.0 * frame;
                vec3 pane;
                if (darkTheme) {
                    vec3 shut = skyAt(0.30 + 0.5 * g.y / hh, sw) * 0.40 + wall * 0.25;
                    shut *= 0.75 + 0.25 * smoothstep(-0.25, 0.25, sin(g.x / hw * 1.4 + g.y / hh * 2.6 + tone * 6.0));
                    if (kind > 0.6) shut *= 0.8 + 0.2 * sin(abs(g.x) / hw * 30.0);
                    shut += lampColor * lampLight * 0.10;
                    pane = shut;
                    if (on > 0.0) pane = mix(shut, roomByNight(g, hw, hh, kind, tone), on);
                } else {
                    vec3 sky = skyAt(0.25 + 0.3 * g.y / hh, sw);
                    vec3 blind = mix(vec3(0.95, 0.93, 0.88), wall, 0.25) * (0.94 + 0.06 * smoothstep(0.2, 0.6, fract(g.y / hh * 12.0)));
                    if (kind > 0.55) blind = mix(vec3(0.93, 0.90, 0.84), wall, 0.2) * (0.92 + 0.08 * sin(abs(g.x) / hw * 26.0));
                    blind *= 0.86 + 0.14 * smoothstep(0.0, 0.25, g.y / hh);
                    pane = blind;
                    if (on > 0.0) pane = mix(blind, roomByDay(g, hw, hh, kind, tone, raw.w + 0.6 * raw.z, sky), on);
                }
                // The bars: the frame round the glass, a mullion down the middle and a transom near the top.
                float bar = max(step(abs(q.x), 0.0007), step(abs(q.y - 0.013), 0.0006));
                bar = max(bar, 1.0 - step(abs(q.x), hw) * step(frame, q.y) * step(q.y, WH - frame));
                // Over a lit room the bars are against the light.
                vec3 barColor = mix(trim, trim * (darkTheme ? 0.45 : 0.9), on);
                color = mix(pane, barColor, bar);
                // The top of the opening is in its own shade.
                color *= 0.82 + 0.18 * smoothstep(0.0, 0.004, q.y);
            }

            // Today's floor has a balcony with a rail and plants, in the accent color.
            if (f < 0.5) {
                vec3 rail = mix(vec3(accent.rgb), vec3(dot(vec3(accent.rgb), vec3(0.333))), 0.25);
                float slab = FH - fy;
                float top = 0.026;
                if (slab < 0.007) {
                    color = wall * (slab > 0.0058 ? 1.3 : 1.0) + wall * lit;
                    color = mix(color, rail * mix(0.55, 0.85, dark), 0.12);
                } else if (slab < top + 0.0016 && abs(u) < HALF) {
                    float bars = 1.0 - smoothstep(0.0004, 0.0004 + px, abs(fract(u / 0.0062) - 0.5) * 0.0062);
                    float plants = 0.0;
                    float leaves = 0.007 + 0.005 * noise1(u * 260.0) + 0.003 * noise1(u * 900.0);
                    if (slab < 0.007 + leaves) plants = 1.0;
                    vec3 leafColor = darkTheme ? mix(vec3(0.04, 0.06, 0.05), rail * 0.25, 0.4) + vec3(0.9, 0.6, 0.3) * spill * 0.12 : mix(vec3(0.36, 0.46, 0.32), rail, 0.15);
                    leafColor *= 0.8 + 0.4 * noise2(p * 1400.0);
                    color = mix(color, leafColor, plants * smoothstep(0.0, px, 0.007 + leaves - slab));
                    float railBar = step(top - 0.0002, slab);
                    vec3 metal = rail * mix(0.62, 0.42, dark) * (darkTheme ? 0.75 : 1.0);
                    color = mix(color, metal * (railBar > 0.5 ? 1.25 : 1.0), max(bars, railBar));
                }
            }
        }

        // The drainpipe at the right, with a bracket at each floor.
        float pipe = (u - (HALF - 0.0065)) / 0.0024;
        if (abs(pipe) < 1.0 && v > TOP) {
            float round1 = 1.0 - pipe * pipe;
            vec3 metal = wall * (0.55 + 0.75 * round1 - 0.35 * smoothstep(0.2, 1.0, pipe));
            if (abs(fract((v - TOP) / FH + 0.35) - 0.5) < 0.03) metal *= 0.7;
            color = metal + wall * lit * 2.0;
        }

    } else {
        // The houses beside the block, lower, each with its own roof, and set in the air a little. Where they
        // stand, the sky behind them isn't worked out.
        float side = u < 0.0 ? -1.0 : 1.0;
        float a = abs(u);
        bool near1 = a < (side < 0.0 ? 0.56 : 0.60);
        // 0 the old house at the left, with a pitched roof; 1 the plain one at the right; 2 and 3 the
        // ones beyond them, which only a wide screen shows, the last with a slate mansard.
        float id = side < 0.0 ? (near1 ? 0.0 : 2.0) : (near1 ? 1.0 : 3.0);
        float roofLine = id < 0.5 ? 0.385 : id < 1.5 ? 0.290 : id < 2.5 ? 0.300 : 0.440;
        float over = id < 0.5 ? 0.040 : id > 2.5 ? 0.036 : 0.0;
        bool chimney = id < 0.5 && abs(u + 0.40) < 0.007 && v > 0.318 && v < 0.36;
        if (a >= HALF && v >= roofLine - over) {
            vec3 house = id < 0.5 ? tint(w, vec3(0.74, 0.60, 0.53), vec3(0.78, 0.64, 0.55), vec3(0.74, 0.54, 0.47), vec3(0.072, 0.058, 0.064))
                : id < 1.5 ? tint(w, vec3(0.74, 0.73, 0.72), vec3(0.79, 0.79, 0.76), vec3(0.74, 0.66, 0.62), vec3(0.064, 0.067, 0.080))
                : id < 2.5 ? tint(w, vec3(0.80, 0.74, 0.62), vec3(0.84, 0.78, 0.64), vec3(0.80, 0.68, 0.56), vec3(0.076, 0.070, 0.062))
                : tint(w, vec3(0.64, 0.50, 0.46), vec3(0.68, 0.54, 0.48), vec3(0.64, 0.46, 0.42), vec3(0.066, 0.052, 0.056));
            vec3 dusky = skyAt(0.55, sw);
            vec3 c = house * (0.95 + 0.06 * hash2(floor(p * 1100.0))) * (0.95 + 0.10 * noise2(vec2(a * 110.0 + id * 31.0, v * 7.0)));
            float floors = id < 0.5 ? 0.082 : id < 1.5 ? 0.068 : id < 2.5 ? 0.074 : 0.080;
            float pitch = id < 0.5 ? 0.066 : id < 1.5 ? 0.050 : id < 2.5 ? 0.056 : 0.062;
            float half1 = id < 1.5 && id > 0.5 ? 0.0095 : 0.0115;
            float tall = id < 1.5 && id > 0.5 ? 0.034 : 0.040;
            float wx = mod(a - HALF - 0.035, pitch) - 0.5 * pitch;
            float cell = floor((a - HALF - 0.035) / pitch);
            if (v < roofLine) {
                if (id < 0.5) {
                    // A pitched roof of tiles, the rows of them darker at their foot.
                    c = house * 0.60 * (0.82 + 0.18 * smoothstep(0.2, 0.8, fract((v - roofLine) / 0.0045))) * (0.94 + 0.06 * hash2(vec2(floor(a / 0.006), floor(v / 0.0045))));
                } else {
                    // A slate mansard with a dormer over each column of windows.
                    vec3 slate = mix(house, vec3(0.40, 0.44, 0.50) * (house.g + 0.06), 0.65);
                    c = slate * (0.85 + 0.15 * (v - roofLine + over) / over) * (0.93 + 0.07 * step(0.5, fract(a / 0.004 + 0.5 * floor(v / 0.004))));
                    if (abs(wx) < 0.010 && v > roofLine - 0.026) {
                        c = house * 1.1;
                        if (abs(wx) < 0.0065 && v > roofLine - 0.020 && v < roofLine - 0.002) c = darkTheme ? skyAt(0.30, sw) * 0.40 : mix(vec3(0.92, 0.90, 0.86), house, 0.2);
                    }
                }
            } else if (v < roofLine + 0.010) {
                // The cornice: a lit top, a band, and its shadow.
                float c1 = (v - roofLine) / 0.010;
                c = house * (c1 < 0.2 ? 1.25 : c1 < 0.75 ? 1.04 : 0.70);
            } else if (v > BASE + 0.004) {
                // At the foot, shops: a sign over each window, and the glass, which the street gives back.
                float shopX = mod(a - HALF, 0.12) - 0.06;
                float gy = v - BASE;
                if (gy < 0.014) {
                    c = mix(house, vec3(0.20, 0.22, 0.26) * (house.g * 2.0 + 0.05), 0.55) * (gy < 0.002 ? 1.3 : 1.0);
                } else if (abs(shopX) < 0.046 && gy > 0.020 && v < STREET - 0.008) {
                    vec3 glass = darkTheme ? skyAt(0.45, sw) * 0.35 + house * 0.25 : mix(vec3(0.30, 0.30, 0.32), skyAt(0.45, sw), 0.45);
                    float shopId = floor((a - HALF) / 0.12) + id * 5.0;
                    c = glass * (0.88 + 0.16 * (1.0 - smoothstep(0.0, 0.012, abs(shopX * 0.6 + gy - 0.03 - 0.02 * hash(shopId)))));
                    if (abs(shopX) > 0.043 || abs(abs(shopX) - 0.015) < 0.0008) c = house * 0.8;
                    // Some shops have their shutters down.
                    if (hash(shopId * 3.1) < 0.4) c = mix(house, vec3(0.55, 0.57, 0.60) * (house.g + 0.04), 0.6) * (0.80 + 0.20 * smoothstep(0.2, 0.8, fract(gy / 0.0026)));
                }
                if (v > STREET - 0.008) c = house * 0.62;
            } else {
                float fy = mod(v - roofLine - 0.010, floors);
                float row = floor((v - roofLine - 0.010) / floors);
                float own = hash(cell * 7.0 + row * 13.0 + id * 29.0);
                // A floor whose windows would reach the shops has none.
                bool above = v - fy + 0.022 + tall < BASE;
                if (above && fy > 0.016 && fy < 0.016 + tall && abs(wx) < half1) {
                    // A window: glass with the sky in it, or a blind or curtains down.
                    float gy = (fy - 0.016) / tall;
                    vec3 glass;
                    if (darkTheme) {
                        glass = skyAt(0.30 + 0.4 * gy, sw) * 0.38 + house * 0.25;
                        if (own > 0.55) glass *= 0.75 + 0.25 * sin(wx * 2800.0);
                    } else {
                        glass = own < 0.45 ? mix(vec3(0.93, 0.91, 0.86), house, 0.25) * (0.94 + 0.06 * smoothstep(0.2, 0.6, fract(gy * 11.0)))
                            : mix(mix(vec3(0.34, 0.31, 0.30), house, 0.3), skyAt(0.30 + 0.3 * gy, sw), 0.35 + 0.25 * (1.0 - gy));
                    }
                    c = glass * (0.80 + 0.20 * smoothstep(0.0, 0.10, gy));
                    if (abs(wx) > half1 - 0.0016 || abs(wx) < 0.0006 || fy < 0.0176 || fy > 0.0144 + tall) c = darkTheme ? house * 1.5 : mix(house, vec3(0.96, 0.95, 0.92), 0.6);
                } else if (above && fy >= 0.016 + tall && fy < 0.019 + tall && abs(wx) < half1 + 0.0022) {
                    c = house * 1.22;
                } else if (above && fy >= 0.019 + tall && fy < 0.022 + tall && abs(wx) < half1 + 0.0022) {
                    c *= 0.78;
                } else if (id < 0.5 && fy > floors - 0.004) {
                    // The old house has a ledge at each floor.
                    c = house * (fy > floors - 0.001 ? 0.75 : 1.12);
                }
            }
            c += house * lampColor * lampLight * 2.0;
            color = mix(c, dusky, darkTheme ? 0.10 : 0.20);
        } else if (chimney) {
            // A chimney on the old house.
            color = mix(tint(w, vec3(0.6, 0.5, 0.45), vec3(0.64, 0.54, 0.47), vec3(0.6, 0.45, 0.40), vec3(0.06, 0.05, 0.055)), skyAt(0.55, sw), 0.2);
        } else {
            color = skyAt(v, sw);
            // The sun by day and the moon by night, each on its own arc, from left to right.
            bool moon = h < 5.5 || h > 19.5;
            float arc = moon ? (h > 12.0 ? h - 19.5 : h + 4.5) / 10.0 : (h - 5.5) / 14.0;
            float up = sin(3.1416 * clamp(arc, 0.0, 1.0));
            float halfWide = 0.5 * resolution.x / unit;
            float span = min(0.80 * halfWide, 0.42);
            vec2 sunAt = vec2(mix(-span, span, arc), mix(0.16, 0.055, pow(max(up, 0.0), 0.8)));
            float r = moon ? 0.017 : 0.020;
            float there = smoothstep(0.0, 0.10, up);
            vec2 off = p - sunAt;
            float away = length(off);
            vec3 disc = tint(raw, vec3(1.000, 0.953, 0.863), vec3(1.000, 0.992, 0.949), vec3(1.000, 0.902, 0.753), vec3(0.910, 0.925, 0.957));
            float halo = exp(-away * away / (r * r * 5.0));
            float shine = (0.30 * exp(-(off.x * off.x / 6.0 + off.y * off.y) / 0.008) + 0.35 * halo) * there * mix(1.0, 0.45, dark) * (moon ? 0.7 : 1.0);
            if (shine > 0.002) {
                vec3 glow = tint(raw, vec3(1.000, 0.886, 0.722), vec3(1.000, 0.965, 0.847), vec3(1.000, 0.788, 0.541), vec3(0.616, 0.706, 0.847));
                color = mix(color, glow, clamp(shine, 0.0, 1.0));
            }
            if (moon && darkTheme && v < 0.40) {
                // Small stars, fewer low down, where the town's glow is.
                vec2 cellAt = p / 0.024;
                vec2 starId = floor(cellAt);
                float s = hash2(starId);
                if (s >= 0.66) {
                    vec2 star = fract(cellAt) - (0.2 + 0.6 * vec2(hash2(starId + 7.1), hash2(starId + 3.7)));
                    float dot1 = 1.0 - smoothstep(0.02, 0.05 + 0.03 * s, length(star));
                    color += disc * dot1 * 0.40 * (1.0 - smoothstep(0.12, 0.40, v)) * (1.0 - halo);
                }
            }
            float face = clamp((r - away) / px + 0.5, 0.0, 1.0) * there;
            if (face > 0.0) {
                vec3 facing = disc;
                if (moon) {
                    vec2 m = off / r;
                    float patches = (1.0 - smoothstep(0.10, 0.55, length((m - vec2(-0.26, -0.22)) * vec2(0.8, 1.2))))
                        + (1.0 - smoothstep(0.06, 0.40, length((m - vec2(0.12, 0.10)) * vec2(1.3, 0.9))));
                    facing *= 1.0 - 0.06 * clamp(patches, 0.0, 1.0);
                }
                color = mix(color, facing, face * mix(1.0, moon ? 0.90 : 0.70, dark));
            }

            // On the block's roof: a stair house, a water tank on legs and an aerial.
            if (v < ROOF && v > 0.05 && a < HALF) {
                vec3 thing = tint(w, vec3(0.56, 0.52, 0.52), vec3(0.60, 0.57, 0.53), vec3(0.54, 0.46, 0.44), vec3(0.030, 0.030, 0.042));
                vec3 wood = tint(w, vec3(0.56, 0.44, 0.36), vec3(0.60, 0.47, 0.37), vec3(0.54, 0.38, 0.32), vec3(0.040, 0.032, 0.036));
                float shape = 1e3;
                vec3 c = thing;
                // The stair house.
                float sh = box(p, vec2(-0.140, 0.112), vec2(0.024, 0.013));
                if (sh < 0.0) c = thing * (u < -0.140 + 0.016 ? 1.0 : 0.85);
                shape = min(shape, sh);
                // The tank: staves and hoops, a pointed lid, legs.
                vec2 t = p - vec2(-0.070, 0.0);
                float barrel = box(t, vec2(0.0, 0.094), vec2(0.018, 0.016));
                float lid = max(t.y - 0.0785, abs(t.x) * 0.62 - (t.y - 0.067));
                float legs = min(abs(abs(t.x) - 0.014) - 0.0010, abs(abs(t.x) - 0.004) - 0.0009);
                legs = max(legs, max(t.y - ROOF, 0.110 - t.y));
                float brace = max(stroke(t, vec2(-0.014, 0.111), vec2(0.014, 0.124)) - 0.0006, 0.0);
                float tank = min(min(barrel, lid), min(legs, brace));
                if (barrel < px) {
                    float hoop = step(abs(fract((t.y - 0.078) / 0.008) - 0.5), 0.09);
                    float roundness = 1.0 - (t.x / 0.018) * (t.x / 0.018);
                    c = wood * (0.55 + 0.6 * roundness - 0.25 * smoothstep(0.0, 1.0, t.x / 0.018)) * (0.9 + 0.1 * step(0.5, fract(t.x / 0.003))) * (1.0 - 0.4 * hoop);
                } else if (lid < px) {
                    c = wood * 0.8 * (1.0 - 0.3 * smoothstep(-0.01, 0.01, t.x));
                }
                shape = min(shape, tank);
                // The aerial: a mast with three bars.
                vec2 m = p - vec2(0.100, 0.0);
                float aerial = max(abs(m.x) - 0.0008, max(0.062 - m.y, m.y - ROOF));
                for (int i = 0; i < 3; i++) {
                    float at = 0.066 + 0.008 * float(i);
                    aerial = min(aerial, max(abs(m.y - at) - 0.0006, abs(m.x) - (0.016 - 0.004 * float(i))));
                }
                shape = min(shape, aerial);
                // A vent pipe.
                shape = min(shape, box(p, vec2(0.030, 0.118), vec2(0.003, 0.007)));
                float cover = clamp(0.5 - shape / px, 0.0, 1.0);
                color = mix(color, c, cover);
            }
        }
    }

    // In front: the street lamp, its glow and its cone of light.
    vec2 lt = p - LAMP;
    vec3 iron = vec3(0.05, 0.05, 0.06) + wallColor * 0.25;
    if (u < LAMPX + 0.036 && u > LAMPX - 0.004 && v > 0.596 && v < KERB) {
        float post = max(abs(u - LAMPX) - (v > KERB - 0.026 ? 0.0030 : 0.0017), max(0.612 - v, v - (KERB - 0.003)));
        vec2 crook = p - vec2(LAMPX + 0.014, 0.612);
        post = min(post, max(abs(length(crook) - 0.014) - 0.0014, crook.y));
        float lantern = max(abs(lt.x) - 0.0035 - 0.25 * (lt.y + 0.009), max(-0.009 - lt.y, lt.y - 0.005));
        if (post < px) {
            color = mix(color, iron * (1.0 + 0.6 * smoothstep(0.0, 0.002, LAMPX - u)), clamp(0.5 - post / px, 0.0, 1.0));
        }
        if (lantern < px) {
            vec3 glass = lt.y > -0.004 ? mix(lampColor, vec3(1.0, 0.95, 0.85), 0.6) : iron;
            if (lampOn < 0.05) glass = iron * 1.5;
            color = mix(color, mix(iron * 1.4, glass, max(lampOn, 0.0)), clamp(0.5 - lantern / px, 0.0, 1.0));
        }
    }
    // Its glow is gone by 0.12 away, and the cone is under it.
    float d2 = dot(lt, lt);
    if (lampOn > 0.0 && d2 < 0.0144) {
        color += lampColor * lampOn * (0.55 * exp(-d2 / 0.00012) + 0.12 * exp(-d2 / 0.003)) * mix(0.5, 1.0, dark);
    }
    if (lampOn > 0.0 && lt.y > 0.0 && v < KERB && abs(lt.x) < 0.62 * lt.y) {
        float cone = 1.0 - smoothstep(0.30, 0.62, abs(lt.x) / lt.y);
        color += lampColor * lampOn * cone * 0.07 * (1.0 - lt.y / (KERB - LAMP.y)) * mix(0.3, 1.0, dark);
    }

    // The tree at the right, its crown in front of the house beside the block.
    vec2 tr = p - vec2(0.222, 0.668);
    if (abs(tr.x) < 0.06 && tr.y > -0.06 && v < KERB) {
        float trunk = max(abs(tr.x + 0.08 * (tr.y - 0.10) * (tr.y - 0.10)) - 0.0028 - 0.012 * max(tr.y - 0.09, 0.0), max(-tr.y, v - (KERB - 0.004)));
        float crown = length(tr / vec2(1.0, 0.92)) - 0.042 * (1.0 + 0.30 * (noise2(tr * 60.0 + 7.0) - 0.5));
        float leaves = 0.7 * noise2(p * 300.0) + 0.3 * noise2(p * 950.0);
        vec3 leaf = darkTheme ? vec3(0.025, 0.035, 0.030) + wallColor * 0.2 : tint(w, vec3(0.42, 0.52, 0.40), vec3(0.40, 0.54, 0.36), vec3(0.44, 0.44, 0.34), vec3(0.04, 0.05, 0.045));
        float inCrown = clamp(0.5 - (crown + 0.006 * (leaves - 0.5)) / px, 0.0, 1.0) * smoothstep(0.26, 0.40, leaves + 0.4 * clamp(-crown / 0.008, 0.0, 1.0));
        vec3 foliage = leaf * (0.75 + 0.5 * leaves) * (0.85 + 0.3 * (1.0 - smoothstep(-0.03, 0.02, tr.y)));
        color = mix(color, iron * 0.9, clamp(0.5 - trunk / px, 0.0, 1.0));
        color = mix(color, foliage, inCrown);
    }

    // A bicycle against the wall beside the door.
    vec2 bk = p - vec2(-0.075, STREET + 0.010);
    if (abs(bk.x) < 0.040 && bk.y > -0.040 && bk.y < 0.003) {
        vec2 rear = vec2(-0.023, -0.0135);
        vec2 front = vec2(0.023, -0.0135);
        vec2 crank = vec2(-0.004, -0.0125);
        vec2 seat = vec2(-0.010, -0.031);
        vec2 head = vec2(0.016, -0.032);
        float bike = abs(length(bk - rear) - 0.0130) - 0.0010;
        bike = min(bike, abs(length(bk - front) - 0.0130) - 0.0010);
        bike = min(bike, stroke(bk, rear, crank) - 0.0006);
        bike = min(bike, stroke(bk, rear, seat) - 0.0006);
        bike = min(bike, stroke(bk, crank, seat) - 0.0007);
        bike = min(bike, stroke(bk, crank, head) - 0.0007);
        bike = min(bike, stroke(bk, seat + vec2(0.002, 0.002), head) - 0.0007);
        bike = min(bike, stroke(bk, head, front) - 0.0007);
        bike = min(bike, stroke(bk, seat + vec2(-0.002, -0.003), seat + vec2(0.0015, 0.0)) - 0.0012);
        bike = min(bike, stroke(bk, seat + vec2(-0.006, -0.0035), seat + vec2(0.004, -0.0035)) - 0.0010);
        bike = min(bike, stroke(bk, head, head + vec2(-0.004, -0.004)) - 0.0007);
        bike = min(bike, stroke(bk, head + vec2(-0.004, -0.004), head + vec2(-0.009, -0.0035)) - 0.0008);
        color = mix(color, iron * 0.8 + lampColor * lampLight * 0.6, clamp(0.5 - bike / px, 0.0, 1.0));
    }

    // Over the log the scene stays something the theme's text reads on. In a dark theme what is brighter than
    // a dim wall rises a third as fast, under what light text can stand, so a lit window is still the
    // brightest thing, only not white. In a light theme what is dark goes toward the page, so dark text reads
    // on a room that shows.
    if (wallpaper < 0.5) {
        float lum = dot(color, vec3(0.299, 0.587, 0.114));
        if (dark > 0.5 && lum > 0.30) color *= (0.30 + (lum - 0.30) * 0.314) / lum;
        if (dark < 0.5 && lum < 0.68) {
            float want = 0.58 + 0.10 * exp(-(0.68 - lum) / 0.10);
            float lumPage = dot(vec3(bg.rgb), vec3(0.299, 0.587, 0.114));
            color = mix(color, vec3(bg.rgb), clamp((want - lum) / max(lumPage - lum, 0.01), 0.0, 1.0));
        }
    }
    // The foot: the theme's color over the log, as much as fade says. As a live wallpaper the street is the scene's own.
    color = mix(color, vec3(bg.rgb), under);
    // Dither, so the long gradients have no bands.
    color += (hash2(xy) - 0.5) / 255.0;
    return vec4(vec3(color), 1.0);
}

vec4 sk_main(vec2 xy) {
    vec4 here = vec4(sk_eval_content(xy));
    float y = xy.y / resolution.y;
    float fill = filled();
    if (y > 0.78 && wallpaper < 0.5 && fade >= 1.0) return vec4(here);

    // Not over text: a pixel that differs from the background is text or a line. Faint text over the
    // scene gets more of its own contrast, up to the full text's, as the page behind it is busier now.
    vec3 page = vec3(bg.rgb) * here.a;
    float ink = length(here.rgb - page);
    float under = ground(y) * (1.0 - fill);
    float full = length(vec3(fg.rgb) - vec3(bg.rgb));
    float gain = 1.0 + (clamp(full * 0.85 / max(ink, 0.001), 1.0, 2.1) - 1.0) * (1.0 - under);
    // A picture keeps its own colors: only text, on the way from the page to its color, gets more
    // contrast. Where the gain is 1, and on the bare page, there is nothing to check.
    if (gain > 1.0 && ink > 0.008) gain = mix(gain, 1.0, picture(here.rgb, page, vec3(fg.rgb) * here.a, vec3(dim.rgb) * here.a));
    vec3 letters = clamp(page + (here.rgb - page) * gain, 0.0, 1.0);
    // Text and pictures (icons, photos, emoji) are opaque, and Kolahal draws the page a step under
    // opaque: a pixel at full alpha is covered, whatever its color, and the scene stays behind it.
    float amount = (1.0 - clamp(ink * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, here.a));
    if (amount <= 0.0) return vec4(vec4(letters, here.a));

    vec3 color = vec3(scene(xy).rgb);
    return vec4(vec4(mix(letters, color, amount), mix(here.a, 1.0, amount)));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"contour": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Contours
// @description The contour lines of a map behind the text, slowly changing. A touch raises a hill
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.16.0
// @tags pattern, touch
// @suits dark good, light good, wallpaper good
// @param relief 0.0..1.5 = 1.0 Hill shading
// @param fade 0.0..1.0 = 0.0 Fade toward the newest lines
// @animated
// @fps 10
// @settles 14
//
// A height for every pixel, from smooth noise that drifts; a line is drawn where the height crosses
// a step. The hills are faintly shaded, lit from the top left as on a printed map. Lines and shading only
// show where the page does. Hill shading is how strong the shading is: at 0, the lines alone.
// fade makes the map give way to the page lower down, where the newest lines are.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform vec2 cell;
uniform float time;
uniform vec2 touch;
uniform float touchAge;
uniform float dark;
uniform float relief;
uniform float fade;
uniform vec4 bg;
uniform vec4 surface;
uniform vec4 dim;
uniform vec4 accent;

// The strongest the shading gets at 1.
const float RELIEF = 0.10;

// A number from 0 to 1 that looks random for each p (Dave Hoskins' hash without sine).
float hash(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Smooth noise with its slope: x is the height, from 0 to 1, and yz how fast it rises along p.
vec3 noise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    vec2 u = f * f * (3.0 - 2.0 * f);
    vec2 du = 6.0 * f * (1.0 - f);
    float a = hash(i);
    float b = hash(i + vec2(1.0, 0.0));
    float c = hash(i + vec2(0.0, 1.0));
    float d = hash(i + vec2(1.0, 1.0));
    float k = a - b - c + d;
    return vec3(a + (b - a) * u.x + (c - a) * u.y + k * u.x * u.y,
                  du * (vec2(b - a, c - a) + k * u.yx));
}

// With fade at 1, the page is this shader's where it is the background, and the theme's own lower down,
// where the log ends.
float ground(float y) {
    return y < 0.64 ? 0.80 * clamp((y - 0.42) / 0.22, 0.0, 1.0) : 0.80 + 0.20 * clamp((y - 0.64) / 0.20, 0.0, 1.0);
}

vec4 sk_main(vec2 xy) {
    vec4 here = vec4(sk_eval_content(xy));

    // Not over text: a pixel that differs from the page is text or a line.
    float d = min(length(here.rgb - vec3(bg.rgb) * here.a), length(here.rgb - vec3(surface.rgb) * here.a));
    // Text and pictures (icons, photos, emoji) are opaque, and Kolahal draws the page a step under
    // opaque: a pixel at full alpha is covered, whatever its color, and the scene stays behind it.
    float open = (1.0 - clamp(d * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, here.a));
    // Low down it gives way to the page, as much as fade says.
    open *= 1.0 - ground(xy.y / resolution.y) * clamp(fade, 0.0, 1.0);
    if (open <= 0.0) return vec4(here);

    // The land: broad hills, with smaller ones on them that drift another way. One hill is about
    // nine rows across. Time is wrapped, so it stays exact when the shader is on for days.
    float t = mod(time, 65536.0);
    float size = cell.y * 9.0;
    vec2 p = xy / size;
    vec3 broad = noise(p + t * vec2(0.010, 0.004));
    vec3 small = noise(p * 2.1 + 7.3 - t * vec2(0.006, 0.013));
    float height = broad.x + 0.45 * small.x;
    vec2 slope = (broad.yz + 0.45 * 2.1 * small.yz) / size;

    // A touch raises a hill, which sinks again within a few seconds.
    if (touch.x >= 0.0) {
        vec2 away = xy - touch;
        float wide = cell.y * 5.0;
        float hill = 0.6 * exp(-touchAge * 0.6) * exp(-dot(away, away) / (wide * wide));
        height += hill;
        slope += -2.0 * away / (wide * wide) * hill;
    }

    // Ten lines for each unit of height. How far this pixel is from the nearest one, in pixels: its
    // distance in height, over how fast the height changes here.
    float steps = height * 10.0;
    float steep = max(length(slope) * 10.0, 0.00001);
    float off = abs(fract(steps + 0.5) - 0.5) / steep;
    float thick = max(1.0, cell.y / 36.0);
    float line = 1.0 - smoothstep(thick * 0.5, thick * 0.5 + 1.0, off);
    // On flat ground a line would spread into a blot: it fades there.
    line *= smoothstep(0.0008, 0.004, steep);

    // Every fifth line is in the accent color and stronger, as on a map.
    float fifth = step(mod(floor(steps + 0.5), 5.0), 0.5);
    vec3 color = mix(vec3(dim.rgb), vec3(accent.rgb), fifth);
    float amount = line * mix(mix(0.30, 0.34, dark), mix(0.42, 0.50, dark), fifth);
    amount *= open;

    // The shading, in the dim color: darker than a light page, so it falls on the side away from the
    // light, and lighter than a dark page, so there it falls on the side that faces it.
    float away = dot(slope, vec2(-0.7071)) * size * mix(1.0, -1.0, dark);
    float shade = RELIEF * relief * smoothstep(0.0, 1.3, away) * open;
    vec4 land = here * (1.0 - shade) + vec4(vec3(dim.rgb) * shade, shade);
    // A little noise, less than one step of a color, hides the bands of so slow a shade.
    land.rgb = clamp(land.rgb + (hash(xy) - 0.5) / 255.0 * open, vec3(0.0), vec3(land.a));
    return vec4(land * (1.0 - amount) + vec4(color * amount, amount));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"humpback": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Humpback and calf
// @description A humpback whale and her calf pass overhead in blue haze, under shafts of light from the surface
// @author Kolahal
// @version 1.0
// @license MIT
// @requires 1.12.0
// @tags ocean, whale, biology, calm
// @suits dark good, light good, wallpaper poor
// @param fade 0.0..1.0 = 1.0 Fade toward the newest lines
// @animated
// @fps 12
//
// She is about fifteen meters long, and seen from a little below. What makes a humpback one: flippers a third of her
// length with knobs along the front, grooves from the chin to the middle of the belly, bumps on the head, and white
// undersides. Sunlight that the waves gather runs in a net over her back. The flukes beat once in thirteen seconds, the
// calf's in eight, and the bend runs through the whole body. The farther a part is, the more of the water is over it.
//
// Every motion makes whole turns in the 6283 seconds after which Kolahal's clock begins again, so it never jumps.
// Over the log it is calmer and sinks into the page toward the newest lines, as much as 'fade' says.
//
// What it costs: each whale is marched, in at most 44 steps, and only inside a slab around her; flippers and flukes are
// measured only near them. The rest of the picture is a gradient and the shafts.

uniform sampler2D content;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}

uniform vec2 resolution;
uniform float time;
uniform float dark;
uniform float wallpaper;
uniform float fade;
uniform vec4 bg;

// Times a whole number, this is a motion that ends where it began when the clock begins again.
const float WHOLE = 0.001000029;

float sat(float x) {
    return clamp(x, 0.0, 1.0);
}

// A number from 0 to 1 that looks random for each p (Dave Hoskins' hash without sine).
float hash2(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

float noise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash2(i), hash2(i + vec2(1.0, 0.0)), f.x),
               mix(hash2(i + vec2(0.0, 1.0)), hash2(i + vec2(1.0, 1.0)), f.x), f.y);
}

vec2 turned(vec2 p, float a) {
    float c = cos(a);
    float s = sin(a);
    return vec2(c * p.x + s * p.y, c * p.y - s * p.x);
}

// The nearer of two distances, with a soft seam 'k' wide between the two shapes.
float blend(float a, float b, float k) {
    float h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

// Light that comes down in slow shafts from a place above the picture.
float shafts(vec2 p, vec2 place, float beat) {
    vec2 d = p - place;
    float a = atan(d.x, -d.y);
    float s = 0.6 * noise(vec2(a * 13.0 + 0.8 * sin(beat * 60.0), 1.0)) + 0.4 * noise(vec2(a * 31.0 - 0.9 * sin(beat * 45.0), 5.0));
    return exp(-length(d * vec2(1.25, 1.0)) * 1.25) * (0.35 + 1.5 * s * s);
}

// Specks that drift down through the light, at two depths.
vec3 specks(vec3 color, vec2 p, float px, vec3 tint, float amount) {
    if (amount <= 0.0) return color;
    float beat = time * WHOLE;
    for (int i = 0; i < 2; i++) {
        float k = float(i);
        float many = i == 0 ? 13.0 : 6.0;
        float rows = i == 0 ? 624.0 : 452.0;    // how many go by until the clock begins again
        vec2 g = p * many + vec2(0.35 * sin(beat * 40.0 + k), rows * time / 6283.0);
        vec2 id = vec2(floor(g.x), mod(floor(g.y), rows));
        float h = hash2(id + 60.0 + k * 9.0);
        if (h > 0.70) {
            vec2 off = fract(g) - 0.25 - 0.5 * vec2(hash2(id + 5.0), hash2(id + 17.0));
            float size = (i == 0 ? 0.018 : 0.013) * (0.5 + 3.0 * (h - 0.70));
            color = mix(color, tint, (1.0 - smoothstep(size, size + many * px * 1.3, length(off))) * amount);
        }
    }
    return color;
}

// How far the body is bent up at x, which runs from 1 at the nose to -1 at the flukes.
float bend(float x, float beat) {
    float b = 1.0 - smoothstep(-1.1, 0.25, x);
    return 0.10 * b * b * sin(beat) - 0.05 * x * x;
}

// Half her thickness, from the nose at 0 to the flukes at 1.
float girth(float s) {
    float blunt = 1.0 - sat(s / 0.36);
    return 0.182 * pow(max(1.0 - blunt * blunt, 0.0), 0.62) * (1.0 - 0.86 * smoothstep(0.34, 0.93, s));
}

// How far P is from her (x), and from what (y): 0 the body, 1 a flipper, 2 the flukes.
vec2 whale(vec3 P, float beat) {
    vec3 q = vec3(P.x, P.y - bend(P.x, beat), P.z);
    float s = (1.0 - q.x) * 0.5;
    float r = girth(sat(s));
    // The head is a wedge: flat above, a deep jaw below.
    float head = 1.0 - smoothstep(0.02, 0.30, s);
    float d = length(vec2(q.y * (q.y > 0.0 ? 1.0 + 0.55 * head : 1.0 - 0.10 * head), q.z * (1.02 - 0.12 * head))) - r;
    d = max(d * 0.72, max(q.x - 1.0, -1.02 - q.x));
    // The small fin on the back.
    d = blend(d, length((q - vec3(-0.34, r + 0.004, 0.0)) * vec3(0.526, 1.0, 2.222)) * 0.45 - 0.016, 0.05);
    float what = 0.0;
    // The flippers.
    float far_ = max(q.x - 0.62, -0.16 - q.x);
    if (far_ > 0.12) {
        d = min(d, far_);
    } else {
        vec3 f = vec3(q.x - 0.42, q.y + 0.075, abs(q.z) - 0.12);
        vec3 along = normalize(vec3(-0.50, -0.62 + 0.20 * sin(beat - 0.8), 0.62));
        vec3 chord = normalize(cross(vec3(0.15, 0.75, 0.60), along));
        float l = dot(f, along);
        float k = sat(l / 0.62);
        float c = dot(f, chord) + 0.10 * k * k;
        float n = dot(f, cross(along, chord)) + 0.06 * k * k;
        float k2 = k * k;
        float w = mix(0.072, 0.030, k) * sqrt(max(1.0 - k2 * k2 * k2 * k, 0.0))
            + 0.0045 * sin(l * 62.0) * step(0.0, c) * smoothstep(0.1, 0.3, k);
        float a = length(vec2(max(abs(c) - w, 0.0), n)) - 0.013 * (1.0 - 0.6 * k);
        a = max(a, max(-l - 0.04, l - 0.62)) * 0.75;
        if (a < d) what = 1.0;
        d = blend(d, a, 0.035);
    }
    // The flukes: flat, swept back, with a notch in the middle.
    if (q.x > -0.70) return vec2(min(d, q.x + 0.86), what);
    float gx = q.x + 0.93;
    float gy = q.y - 0.05 * sin(beat - 0.9) * smoothstep(0.9, 1.2, -q.x);
    float z = abs(q.z) / 0.31;
    float lead = 0.075 - 0.13 * z - 0.13 * z * z;
    float hind = lead - 0.215 * sqrt(max(1.0 - z, 0.0)) + 0.060 * (1.0 - smoothstep(0.0, 0.20, z));
    float a = max(gx - lead, hind - gx);
    float b = length(vec2(max(max(a * 0.8, abs(q.z) - 0.305), 0.0), gy)) - 0.012 * (1.0 - 0.75 * sat(z));
    b *= 0.75;
    if (b < d) what = 2.0;
    return vec2(blend(d, b, 0.03), what);
}

// One whale at q, in halves of her length: how light she is (x), how much water lies before her (y) and how much of
// the pixel she covers (z). 'right', 'up' and 'eye' are the eye's axes in her own frame.
vec3 seen(vec2 q, float e, vec3 right, vec3 up, vec3 eye, float beat, float young) {
    // Too far from the line of the body, and not where the flippers hang?
    if (abs(q.x - 0.12) > 1.08 || q.y > 0.30 - 0.12 * q.x || q.y < (q.x < 0.36 ? -0.62 : -0.34)) return vec3(0.0);
    vec3 o = right * q.x + up * q.y;
    // The body lies slantwise in depth: the ray begins a little before it there and ends a little behind.
    float s = 0.559 * q.x - 0.62;
    float last = s + 1.17;
    float best = 9.0;
    float bestAt = s;
    float hit = 0.0;
    vec2 m = vec2(0.0);
    for (int i = 0; i < 44; i++) {
        m = whale(o - eye * s, beat);
        float k = float(i);
        if (m.x < 0.0011 + 0.000003 * k * k) {
            hit = 1.0;
            break;
        }
        if (m.x < best) {
            best = m.x;
            bestAt = s;
        }
        s += m.x;
        if (s > last) break;
    }
    float cover = max(hit, 1.0 - smoothstep(0.2 * e, 1.2 * e, best));
    if (cover <= 0.0) return vec3(0.0);
    if (hit < 0.5) {
        s = bestAt;
        m = whale(o - eye * s, beat);
    }
    vec3 P = o - eye * s;
    vec2 h = vec2(0.004, 0.0);
    vec3 N = normalize(vec3(whale(P + h.xyy, beat).x, whale(P + h.yxy, beat).x, whale(P + h.yyx, beat).x) - m.x + 0.000001);
    float y = P.y - bend(P.x, beat);
    float along = (1.0 - P.x) * 0.5;
    float a = atan(P.z, -y);    // 0 under the belly
    float body = 1.0 - step(0.5, m.y);

    // Grooves from the chin to the middle of the belly.
    float groove = body * (1.0 - smoothstep(0.50, 0.62, along)) * (1.0 - smoothstep(0.95, 1.30, abs(a))) * smoothstep(0.03, 0.07, along)
        * (1.0 - smoothstep(0.006, 0.014, e));
    N = normalize(N + 0.30 * sin(a * 30.0) * groove * vec3(0.0, sin(a), cos(a)));

    // The skin: slate above, white below, with bumps on the head and old scratches.
    float white = 0.0;
    float bump = 0.0;
    if (m.y < 0.5) {
        white = 1.0 - smoothstep(0.60, 1.25, abs(a) + 0.5 * (noise(vec2(P.x * 9.0, a * 4.0)) - 0.5) + 0.4 * smoothstep(0.45, 0.8, along));
    } else if (m.y < 1.5) {
        white = 0.80 - 0.5 * smoothstep(0.4, 0.75, noise(P.xz * 19.0));
    } else {
        white = 0.32 * smoothstep(0.1, 0.6, -N.y) * smoothstep(0.03, 0.09, abs(P.z));
    }
    float mouth = -0.012 - 0.10 * smoothstep(0.10, 0.23, along) + 0.03 * smoothstep(0.03, 0.12, along);
    if (along < 0.24 && y > mouth && body > 0.5) {
        vec2 g = vec2(P.x * 26.0, a * 7.0);
        vec2 id = floor(g);
        bump = (1.0 - smoothstep(0.10, 0.24, length(fract(g) - 0.5 - 0.2 * (hash2(id) - 0.5)))) * step(0.45, hash2(id + 7.0));
    }
    float scratch = 0.25 * smoothstep(0.80, 0.90, noise(vec2(P.x * 14.0 + P.y * 30.0, P.x * 60.0 + a * 6.0)));

    // The light: from above, the net of the waves over the back, and a pale edge.
    float lit = 0.5 + 0.5 * dot(N, vec3(0.123, 0.967, 0.224));
    float net = 0.0;
    if (N.y > 0.45) {
        float slow = time * WHOLE;
        vec2 w = P.xz * 8.5 + vec2(1.2 * sin(slow * 170.0), cos(slow * 150.0));
        net = 1.0 - abs(2.0 * noise(w + 1.3 * vec2(noise(w * 0.7), noise(w * 0.7 + 7.0))) - 1.0);
        net = pow(max(net, 0.0), 5.0) * smoothstep(0.45, 0.95, N.y);
    }
    float rim = pow(max(1.0 - sat(dot(N, eye)), 0.0), 3.0);
    float lit2 = lit * lit;
    float l = (0.110 + 0.72 * white + 0.12 * bump + 0.3 * scratch) * (0.20 + 1.25 * lit2)
        + 0.55 * net + 0.34 * rim * (0.3 + lit) + 0.17 * lit2 * lit2 * lit;
    l *= 1.0 - 0.40 * groove * smoothstep(0.2, 1.0, cos(a * 30.0));
    float lip = (y - mouth) / 0.0065;
    l *= 1.0 - 0.75 * body * (1.0 - smoothstep(0.23, 0.26, along)) * exp(-lip * lip);
    // The eye, just over the corner of the mouth.
    vec2 v = vec2(P.x - 0.535, y + 0.082);
    l *= 1.0 - 0.8 * body * (1.0 - smoothstep(0.008, 0.013, length(v)));
    v -= vec2(0.002, 0.005);
    l += 0.25 * body * exp(-dot(v, v) * 90000.0);
    return vec3(sat(l), sat(0.39 + 0.42 * s + 0.10 * young), cover);
}

// The picture at p, in widths of a phone from the middle of the screen, y up. px is a pixel.
vec3 paint(vec2 p, float px) {
    vec3 back = vec3(bg.rgb);
    float beat = time * WHOLE;
    vec3 abyss = mix(mix(vec3(0.800, 0.860, 0.910), back, 0.30), mix(vec3(0.007, 0.014, 0.036), back * 0.24, 0.30), dark);
    vec3 sea = mix(vec3(0.500, 0.700, 0.830), vec3(0.016, 0.090, 0.195), dark);
    vec3 top = mix(vec3(0.950, 0.985, 0.990), vec3(0.200, 0.500, 0.680), dark);
    float down = sat((1.05 - p.y) / 1.7);
    float shaft = shafts(p, vec2(0.18, 1.55), beat);
    vec3 water = mix(sea, abyss, smoothstep(0.05, 0.85, down + 0.12 * abs(p.x + 0.1)));
    water = mix(water, top, sat(1.35 * shaft + 0.35 * exp(-down * 7.0)));
    vec3 color = water;
    vec3 pale = mix(vec3(0.950, 0.980, 0.995), vec3(0.520, 0.790, 0.900), dark);
    vec3 ink = mix(vec3(0.055, 0.135, 0.235), vec3(0.004, 0.016, 0.040), dark);
    // Lower down there is less light on them.
    vec3 below = mix(water, abyss, 0.4);
    float sink = 0.45 * (1.0 - smoothstep(-0.35, 0.25, p.y));

    // The calf first, it is farther off.
    float stroke = beat * 780.0 + 1.5;
    vec2 q = turned(p - vec2(0.150, 0.640 + 0.010 * sin(stroke - 1.4)), -0.30) / 0.215;
    vec3 w = seen(q, px / 0.215, vec3(-0.913089, 0.0, 0.407760), vec3(0.088985, 0.975897, 0.199263), vec3(0.397931, -0.218230, 0.891081), stroke, 1.0);
    vec3 c = mix(mix(mix(ink, pale, w.x), water, w.y * mix(0.62, 1.0, dark)), below, sink);
    color = mix(color, c, w.z);

    stroke = beat * 480.0;
    q = turned(p - vec2(-0.045, 0.290 + 0.010 * sin(stroke - 1.4)), -0.34) / 0.480;
    w = seen(q, px / 0.480, vec3(-0.867819, 0.0, 0.496880), vec3(0.108434, 0.975897, 0.189384), vec3(0.484904, -0.218230, 0.846902), stroke, 0.0);
    c = mix(mix(mix(ink, pale, w.x), water, w.y * mix(0.62, 1.0, dark)), below, sink);
    color = mix(color, c, w.z);

    // The light between the eye and them, and what drifts in it.
    color = mix(color, top, mix(0.10, 0.16, dark) * shaft);
    color = specks(color, p, px, mix(vec3(0.450, 0.590, 0.690), top * 0.8, dark), 0.30 * smoothstep(-1.1, 0.5, p.y));
    return mix(color, abyss, (1.0 - smoothstep(-0.75, 0.05, p.y)) * mix(0.45, 0.70, dark));
}

// How much of the page is the theme's own toward the newest lines, over the log, with fade counted in.
float ground(float y) {
    return clamp(fade, 0.0, 1.0) * smoothstep(0.32, 0.80, y);
}

vec4 sk_main(vec2 xy) {
    vec4 under = vec4(sk_eval_content(xy));
    float y = xy.y / resolution.y;
    if (y > 0.80 && wallpaper < 0.5 && fade >= 1.0) return vec4(under);
    // Text and pictures are opaque, and Kolahal draws the page a step under opaque. The color test keeps
    // the soft edges of letters. Nothing is drawn over either.
    vec3 back = vec3(bg.rgb);
    float amount = (1.0 - clamp(length(under.rgb - back * under.a) * 5.0, 0.0, 1.0)) * (1.0 - step(0.999, under.a));
    if (amount <= 0.0) return vec4(under);

    // A wide screen shows more of the water to both sides.
    float px = 1.0 / min(resolution.x, resolution.y * 0.62);
    vec3 color = paint(vec2(xy.x - 0.5 * resolution.x, 0.5 * resolution.y - xy.y) * px, px);
    if (wallpaper < 0.5) {
        // Behind text it keeps its shapes but not its contrast: never bright under light text or dark under
        // dark text. And it sinks into the page lower down.
        vec3 over = color - back;
        float l = abs(dot(over, vec3(0.30, 0.59, 0.11)));
        color = back + over * mix(0.60, 0.80, dark) / (1.0 + 1.7 * l);
        amount *= 1.0 - ground(y);
    }
    // Dither, last of all, so the long gradients have no steps: noise of one level of the screen to either side.
    color = mix(under.rgb, clamp(color, 0.0, 1.0), amount) + (hash2(xy) + hash2(xy + 41.0) - 1.0) / 255.0;
    float alpha = mix(under.a, 1.0, amount);
    return vec4(vec4(clamp(color, 0.0, alpha), alpha));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,

"rain": `#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Rain
// @description A calm rain in a soft light from the upper right, with mist and small splashes along the bottom. A touch holds it off
// @author Kolahal
// @version 1.1
// @license MIT
// @tags weather, photo
// @suits dark good, light good, wallpaper poor
// @requires 1.4.0
// @image photo Photo
// @animated
// @fps 60
// @param amount 0.0..2.0 = 1.0 Amount of rain
// @param speed 0.5..3.0 = 1.0 Speed
// @param lines 0.0..1.0 = 0.0 Fade toward the newest lines
// @param fade 0.0..1.0 = 0.4 Photo fade
//
// Rain and light, and no place at all. A drop is seen because it bends the light behind it: pale on a
// dark theme, a soft blue grey on a light one, and clearest where the light is. The light takes its
// color from the theme and the hour: cool by day and at night, warm at sunrise and sunset.
//
// Farthest away the rain has no lines in it, only soft curtains that drift down. In front of them fall
// three depths of drops: many fine ones, fewer that are longer and faster, and now and then a large soft
// one, close by. Each has its own length, weight and place, and each lane its own pace. Large, slow
// waves of heavier and lighter rain pass over all of it. Where drops land, in the mist along the bottom,
// a ring opens and a few beads of water jump. An amount of 0 is after the rain: the light and the mist.
//
// The scene shows only where the page does, never over text or pictures; on a card, only the drops do.
// With a photo chosen it rains in front of that instead of the light: the photo fills the screen,
// cropped from the middle, and fade gives it back to the page, on a light theme float as much again. The
// drops are pale over a dark part of it and deep over a light one. 'lines' makes all of it, the photo too,
// give way to the page lower down, where the newest lines are.
//
// Its clock starts again each hour, and every motion fits a whole number of times in one, so nothing
// jumps there. What it costs: one soft noise a pixel and at most one random number for each depth of drops.

uniform sampler2D content;
uniform sampler2D photo;
vec4 sk_eval_content(vec2 p){return texture(content,p/vec2(textureSize(content,0)));}
vec4 sk_eval_photo(vec2 p){return texture(photo,p/vec2(textureSize(photo,0)));}

uniform vec2 photoSize;
uniform vec2 resolution;
uniform vec2 cell;
uniform float time;
uniform vec4 date;
uniform vec2 touch;
uniform float touchAge;
uniform float pressed;
uniform float dark;
uniform float wallpaper;
uniform vec4 bg;
uniform vec4 surface;
uniform vec4 fg;
uniform vec4 dim;
uniform vec4 accent;
uniform vec4 info;
uniform vec4 link;
uniform vec4 warn;
uniform float amount;
uniform float speed;
uniform float lines;
uniform float fade;

// A number from 0 to 1 that looks random for each p (Dave Hoskins' hash without sine).
float hash(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Smooth noise from 0 to 1 that is the same again every 60 squares, across and down. What drifts through it
// at a whole number of sixtieths of a square a second is back at its start after an hour.
float noise(vec2 p) {
    vec2 i = mod(floor(p), 60.0);
    vec2 j = mod(i + 1.0, 60.0);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(vec2(j.x, i.y)), f.x), mix(hash(vec2(i.x, j.y)), hash(j), f.x), f.y);
}

// One depth of drops at q, 0 to 1. room: how much of the page a drop has to itself, across and down. fall:
// how far it falls in a second. len and wide: its streak's length and float its width. share: how many of the
// rooms have a drop, 0 to 1. A drop that comes or goes with the share fades where it is.
float drops(vec2 q, float t, vec2 room, float fall, float len, float wide, float share, float seed) {
    float at = q.x / room.x + seed;
    float lane = floor(at);
    float across = at - lane;
    // A drop lies in the middle of its lane, so a pixel near the lane's edge misses it.
        if (abs(across - 0.5) * room.x >= 0.26 * room.x + wide * 1.2) return 0.0;

    // Each lane has its own pace, the nearest that makes a whole number of 128 drops in an hour.
    float own = fract(lane * (0.6180 + 0.0731 * lane) + seed * 0.37);
    float pace = floor(fall * (0.86 + 0.28 * own) / room.y * 28.125 + 0.5) / 28.125;
    float y = q.y / room.y - t * pace + own * 17.0;
    float drop = floor(y);
    float r = hash(vec2(lane * 1.7 + seed, mod(drop, 128.0)));
    float there = clamp((share - r) * 6.0, 0.0, 1.0);
    if (there <= 0.0) return 0.0;

    // Its streak, from 0 at the tail to 1 at the lower end, anywhere in its room.
    float own1 = fract(r * 37.7);
    float own2 = fract(r * 191.3);
    float part = len * (0.55 + 0.45 * own1) / room.y;
    float u = (y - drop - mix(0.0, 1.0 - part, fract(r * 83.1))) / part;
    if (u <= 0.0 || u >= 1.0) return 0.0;

    // It narrows toward the tail, and leans a little of its own.
    float x = (across - mix(0.25, 0.75, own2)) * room.x + (own1 - 0.5) * 0.05 * (u - 0.5) * len;
    float w = wide * (0.75 + 0.45 * own2) * (0.55 + 0.45 * u);
    float line = max(0.0, 1.0 - x * x / (w * w));
    return line * line * smoothstep(0.0, 0.75, u) * (1.0 - smoothstep(0.80, 1.0, u)) * (0.45 + 0.55 * fract(r * 77.1)) * there;
}

// Where drops land: rings that open and fade, lying flat, and beads of water that jump. up: how far q is
// above the bottom edge. Three rows of them, the higher the farther off and the smaller.
float splashes(float x, float up, float t, float pixel, float share) {
    float sum = 0.0;
    for (int i = 0; i < 3; i++) {
        float n = float(i);
        float size = 1.0 - 0.24 * n;
        float dy = up - 0.045 - 0.062 * n;
        if (abs(dy - 0.02) >= 0.090 * size) continue;
        float w = 0.21 * size;
        float at = x / w + n * 3.37 + 0.2;
        float room = floor(at);
        float own = hash(vec2(room + 0.7, n + 21.0));

        // A room's turns are 1.3 to 2.4 seconds long, a whole number of them in an hour; in some of them a
        // drop lands, at some moment in the turn's first float.
        float turns = floor(3600.0 * speed / (1.3 + 1.1 * own) + 0.5);
        float when = t * turns / 3600.0 + own * 11.0;
        float turn = floor(when);
        float r = hash(vec2(room * 1.7 + n * 31.0, mod(turn, turns)));
        float there = clamp((share - r) * 6.0, 0.0, 1.0);
        float age = (when - turn - 0.45 * fract(r * 17.3)) / 0.55;
        if (there <= 0.0 || age <= 0.0 || age >= 1.0) continue;

        float own1 = fract(r * 53.9);
        vec2 d = vec2((at - room - mix(0.32, 0.68, fract(r * 211.0))) * w, dy - (fract(r * 419.0) - 0.5) * 0.075 * size);
        float big = size * (0.026 + 0.038 * own1);
        // The rings: the distance to a flat oval, so its line is as thick all around.
        float flatY = d.y * 3.2;
        float l = max(length(vec2(d.x, flatY)), 0.0001);
        float even = l / max(length(vec2(d.x, flatY * 3.2)), 0.0001);
        float thick = max(0.0030 * size, 1.1 * pixel);
        float open = big * (0.10 + 0.90 * sqrt(age));
        float left = 1.0 - age;
        float ring = max(0.0, 1.0 - abs(l - open) * even / thick) + 0.5 * max(0.0, 1.0 - abs(l - open * 0.55) * even / thick) * smoothstep(0.15, 0.4, age);
        // Its line is brightest on the side away from the light, where the water's slope faces it.
        ring *= 0.62 + 0.38 * (flatY - d.x) / l * 0.7071;
        // The beads: one each way, not as far or as high as each other, and at a heavier drop one between them.
        float leap = min(age * 1.5, 1.0);
        float arc = 4.0 * leap * (1.0 - leap) * big;
        float bead = max(0.0034 * size, 1.25 * pixel) * (0.8 + 0.4 * own1);
        float tilt = fract(r * 97.0) - 0.5;
        float side = 0.85 + tilt * sign(d.x);
        vec2 b1 = vec2(abs(d.x) - big * 0.95 * leap * side, (d.y - arc * 0.95 * side * side) * 0.8);
        vec2 b2 = vec2(d.x + tilt * big * 0.7 * leap, (d.y - arc * 1.35) * 0.7);
        float beads = (max(0.0, 1.0 - dot(b1, b1) / (bead * bead)) + max(0.0, 1.0 - dot(b2, b2) / (bead * bead * 0.7)) * smoothstep(0.35, 0.6, own1)) * (1.0 - smoothstep(0.75, 1.0, leap));
        // The drop's blow: a small light where it lands, gone at once.
        float blow = exp(-dot(vec2(d.x, flatY), vec2(d.x, flatY)) / (big * big * 0.10)) * max(0.0, 1.0 - age * 4.0);
        sum += (1.1 * ring * left * sqrt(left) + 1.3 * beads + 0.7 * blow) * there;
    }
    return sum;
}

// With lines at 1, the page is this shader's where it is the background, and the theme's own lower down,
// where the log ends. As a live wallpaper, with no log over it, it is this shader's all the way down.
float foot(float y) {
    return y < 0.64 ? 0.80 * clamp((y - 0.42) / 0.22, 0.0, 1.0) : 0.80 + 0.20 * clamp((y - 0.64) / 0.20, 0.0, 1.0);
}

vec4 sk_main(vec2 xy) {
    vec4 here = vec4(sk_eval_content(xy));
    // Not over text: a pixel that differs from the page and from a card is text or a line. Where it
    // differs fully, there is nothing to draw.
    float off = length(here.rgb - vec3(bg.rgb) * here.a);
    float d = min(off, length(here.rgb - vec3(surface.rgb) * here.a));
    // Text and pictures (icons, photos, emoji) are opaque, and Kolahal draws the page a step under
    // opaque: a pixel at full alpha is covered, whatever its color, and the scene stays behind it.
    float covered = step(0.999, here.a);
    // Low down all of it gives way to the page, as much as lines says; not as a live wallpaper.
    float rest = 1.0 - foot(xy.y / resolution.y) * clamp(lines, 0.0, 1.0) * (1.0 - wallpaper);
    float clear = (1.0 - clamp(d * 5.0, 0.0, 1.0)) * (1.0 - covered) * rest;
    if (clear <= 0.0) return vec4(here);
    // The light and the photo are on the bare page only.
    float page = (1.0 - clamp(off * 5.0, 0.0, 1.0)) * (1.0 - covered) * rest;

    // Lengths are in units of the screen's shorter side, or float its height if that is less. On a small
    // picture, such as a card, a unit is not less than some lines of text, so a drop is still one.
    float unit = max(min(min(resolution.x, resolution.y), 0.5 * resolution.y), 7.0 * cell.y);
    // A picture only some lines of text high, under a card's words: its drops are wider and clearer.
    float small = 1.0 - smoothstep(12.0, 24.0, resolution.y / cell.y);
    float pixel = max(1.0, cell.y / 44.0) * (1.0 + 0.35 * small) / unit;
    vec2 u = xy / unit;
    vec2 size = resolution / unit;
    float low = xy.y / resolution.y;
    float t = mod(time, 3600.0);
    float heavy = clamp(amount * 0.5, 0.0, 1.0);
    // Over the log all of it is quieter than as the wallpaper.
    float hush = max(mix(0.78, 1.0, wallpaper), small);

    // The waves of heavier and lighter rain, and the far rain's curtains, which fall and lean with it.
    float x = u.x + 0.10 * (u.y - 0.5 * size.y);
    float gust = noise(vec2(x * 1.3 + t * 0.05, u.y * 1.1 - t * 7.0 / 60.0));
        float broad = unit / min(resolution.x, resolution.y);
    float across = x * broad;
    float down = u.y * broad;
    float hourly = t * 6.2831853 / 3600.0;
    float curtain = 0.5 + 0.27 * sin(across * 8.3 + 5.0 * gust + 1.3 * down - hourly * 170.0) + 0.23 * sin(across * 14.9 - 4.0 * gust - 2.1 * down + hourly * 290.0 + 2.0);
    float sheet = 0.60 + 0.80 * gust;

    // The light: a broad glow out of the upper right corner that reaches down across the page.
    vec2 z = vec2(xy.x - resolution.x, xy.y - 0.10 * resolution.y) / min(resolution.x, resolution.y);
    vec2 z2 = vec2(z.x * 0.75 + z.y * 0.42, z.y * 0.62 - z.x * 0.30);
    float pool = exp(-dot(z2, z2) * 2.9);

    // Its color, by the hour.
    float hour = date.w / 3600.0;
    float day = smoothstep(5.5, 9.0, hour) * (1.0 - smoothstep(16.0, 19.5, hour));
    float e1 = (hour - 19.0) / 1.8;
    float e2 = (hour - 6.3) / 1.2;
    float dusk = min(1.0, exp(-e1 * e1) + 0.8 * exp(-e2 * e2));
    vec3 paper = vec3(bg.rgb);
    vec3 cool = vec3(info.rgb);
    vec3 tint = mix(mix(vec3(link.rgb), cool, 0.40 * dark + 0.3), mix(cool, vec3(fg.rgb), 0.35 * dark), day);
    tint = mix(tint, tint * tint * 1.25, dark * (1.0 - day));
    tint = mix(tint, mix(vec3(accent.rgb), vec3(warn.rgb), 0.55) * mix(vec3(1.0), vec3(1.0, 0.80, 0.68), dark), 0.88 * dusk);

    // How much mist there is: along the bottom, and it stays when the rain has gone.
    float mist = smoothstep(0.64, 1.02, low);
    if (mist > 0.0) {
        float n = 0.5 + 0.25 * sin(across * 5.1 + 4.0 * gust - hourly * 60.0) + 0.25 * sin(across * 8.7 - 6.0 * down + 3.0 * curtain + hourly * 35.0);
        mist *= mist * (0.45 + 0.65 * n) * (0.55 + 0.45 * pool);
    }
    float far = smoothstep(0.0, 1.0, curtain) * (0.35 + 0.9 * gust) * (0.25 + 0.75 * heavy);

    bool hasPhoto = photoSize.x > 0.5 && photoSize.y > 0.5;
    vec3 ground;
    vec3 ink;
    float lit;
    if (hasPhoto) {
        // One scale for both sides, the smaller, so the photo covers the screen and is cropped from the middle.
        float k = min(photoSize.x / resolution.x, photoSize.y / resolution.y);
        vec2 pt = clamp(0.5 * photoSize + (xy - 0.5 * resolution) * k, vec2(0.5), photoSize - 0.5);
        vec4 shot = vec4(sk_eval_photo(pt));
        // Where the photo is see-through the page shows. Fade gives it back to the page, more on a light theme.
        ground = mix(shot.rgb + paper * (1.0 - shot.a), paper, clamp(fade * mix(1.5, 1.0, dark), 0.0, 1.0));
        float light = smoothstep(0.50, 0.60, dot(ground, vec3(0.299, 0.587, 0.114)));
        // The far rain and the mist are a breath over it, no more.
        ground = mix(ground, mix(vec3(0.80, 0.85, 0.90), tint, 0.4), 0.10 * far + 0.22 * mist);
        ink = mix(vec3(0.88, 0.92, 0.97), vec3(0.15, 0.20, 0.29), light);
        lit = 1.15;
    } else {
        float core = exp(-dot(z, z) * 6.0);
        vec3 white = vec3(1.0);
        ground = mix(mix(paper, mix(vec3(dim.rgb), cool, 0.55), 0.30 * hush), paper * 0.66, dark);
        ground = mix(ground, mix(mix(paper, tint, 0.10 + 0.22 * dusk), mix(paper, tint, 0.34 * hush), dark), pool);
        ground = mix(ground, mix(mix(white, tint, 0.25 * dusk), mix(paper, tint, 0.55 * hush), dark), core * 0.55);
        ground = mix(ground, mix(mix(paper, white, 0.4), mix(paper, tint, 0.46), dark), far * (0.24 + 0.36 * pool) * hush);
        ground = mix(ground, mix(mix(paper, white, 0.5), mix(paper, tint, 0.60), dark), mist * hush);
        ink = mix(mix(vec3(dim.rgb), cool, 0.35) * 0.72, mix(vec3(fg.rgb), tint, 0.35), dark);
        // A drop is clearest with the light behind it, and the mist lights the ones over it.
        lit = 0.60 + 0.42 * smoothstep(0.02, 0.60, pool) + 0.18 * smoothstep(0.5, 0.9, low) + 0.35 * small;
    }

    float rain = 0.0;
    if (heavy > 0.0) {
        // More drops where a wave of rain passes. The nearer a depth, the longer, wider and faster its drops.
        float share = heavy * (0.75 + 0.25 * heavy) * sheet;
        rain = 0.48 * drops(vec2(x + 0.020 * u.y, u.y), t, vec2(0.030, 0.21), 0.38 * speed, 0.085, max(0.0012, 0.85 * pixel), share, 1.7);
        rain += 0.72 * drops(vec2(x, u.y), t, vec2(0.054, 0.37), 0.56 * speed, 0.190, max(0.0021, 1.05 * pixel), share * 0.95, 4.3);
        rain += 0.40 * drops(vec2(x - 0.020 * u.y, u.y), t, vec2(0.210, 0.83), 0.86 * speed, 0.300, 0.0055, share * 0.75, 7.9);
        // The fine drops end in the mist.
        rain *= (1.0 - 0.45 * smoothstep(0.88, 1.0, low)) * (0.65 + 0.25 * sheet + 0.20 * heavy);
        float up = size.y - u.y;
        if (up < 0.24) rain += 1.1 * splashes(u.x, up, t, pixel, 0.20 + 0.85 * heavy) * min(1.0, heavy * 8.0);
    }

    // A finger holds the rain off, as an umbrella would: a dry round space while it is down, with water that
    // runs along its upper edge and drops that jump off it. When it lifts, the rain falls back in from above.
    float held = step(0.0, touch.x) * max(pressed, step(touchAge, 1.6));
    if (held > 0.0 && heavy > 0.0) {
        float after = (1.0 - pressed) * touchAge;
        float dome = 3.4 * cell.y / unit;
        vec2 away = u - touch / unit;
        float dist = length(away);
        // Below the round space the dry air leans as the rain does, and closes slowly.
        float side = away.y > 0.0 ? abs(away.x + 0.10 * away.y) + 0.12 * away.y : dist;
        float dry = (1.0 - smoothstep(dome * 0.92, dome * 1.06 + 0.10 * max(away.y, 0.0), side)) * (1.0 - smoothstep(dome * 1.5, dome * 6.0, away.y));
        dry *= smoothstep(-0.30, 0.0, away.y + dome - after * 1.1);
        rain *= 1.0 - 0.95 * dry;

        float stay = 1.0 - smoothstep(0.0, 0.35, after);
        float out1 = dist - dome;
        // Where the water runs off its two sides, it falls in short threads.
        float edgeX = abs(abs(away.x + 0.10 * away.y) - dome * 0.99);
        float thread = max(0.0022, 1.1 * pixel);
        if (stay > 0.0 && edgeX < thread && away.y > 0.0 && away.y < dome * 3.0) {
            float y = away.y / (dome * 1.15) - t * 2.0 + (away.x > 0.0 ? 0.37 : 0.0);
            float r = hash(vec2(mod(floor(y), 90.0), away.x > 0.0 ? 5.0 : 9.0));
            float v = (fract(y) - 0.45 * r) / (0.25 + 0.30 * fract(r * 7.3));
            if (v > 0.0 && v < 1.0) rain += 0.55 * (1.0 - edgeX / thread) * smoothstep(0.0, 0.7, v) * (1.0 - smoothstep(0.8, 1.0, v)) * (1.0 - away.y / (dome * 3.0)) * stay * min(1.0, heavy * 3.0);
        }
        if (stay > 0.0 && away.y < dome * 0.25 && out1 > -0.05 && out1 < 0.07) {
            float turn = atan(away.x, -away.y);
            // The film of water: thin, brightest on top, with thicker water running down it to both sides.
            float film = max(0.0, 1.0 - abs(out1) / max(0.0020, 1.1 * pixel)) + 0.10 * step(out1, 0.0) * (1.0 - smoothstep(0.0, 0.05, -out1));
            float run = noise(vec2(abs(turn) * 5.0 - t * 1.5, 41.5 + 0.8 * turn));
            float edge = film * (0.30 + 0.70 * smoothstep(0.35, 0.8, run)) * (1.0 - smoothstep(0.9, 1.75, abs(turn)));
            // The drops that jump off it, each in its own part of the edge.
            float at = turn * 7.0 + 20.0;
            float room = floor(at);
            float own = hash(vec2(room, 77.0));
            float turns = floor(3600.0 * (1.6 + own) + 0.5);
            float when = t * turns / 3600.0 + own * 9.0;
            float leap = fract(when);
            float r = hash(vec2(room, mod(floor(when), turns) + 60.0));
            vec2 b = vec2((at - room - 0.5 - (r - 0.5) * 0.8 * leap - (own - 0.5) * 0.4) / 7.0 * dome, out1 - 4.0 * leap * (1.0 - leap) * 0.055 * r);
            float bead = max(0.0026, 1.2 * pixel) * (0.8 + 0.5 * own);
            float jump = max(0.0, 1.0 - dot(b, b) / (bead * bead)) * step(0.35, r) * (1.0 - leap) * (1.0 - smoothstep(0.9, 1.4, abs(turn)));
            rain += (0.55 * edge + 0.9 * jump) * stay * min(1.0, heavy * 3.0);
        }
    }

    // Dither, so the long gradients have no bands.
    ground += (fract(52.9829 * fract(dot(xy, vec2(0.06711, 0.00584)))) - 0.5) / 255.0;
    vec4 under = mix(here, vec4(ground, 1.0), page);
    float a = clamp(rain * lit, 0.0, 0.85) * mix(0.95, 0.85, dark) * hush * clear;
    return vec4(under * (1.0 - a) + vec4(ink * a, a));
}

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}`,
};
