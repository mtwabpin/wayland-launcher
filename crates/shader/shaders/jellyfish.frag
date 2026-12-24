#version 300 es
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
// @tags biology, sea, jellyfish, calm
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

void main(){sk_out=sk_main(vec2(gl_FragCoord.x,sk_height-gl_FragCoord.y));}

// Converted by script from Kolahal's shared shaders to GLSL ES 3.00. Header comments adapted for this launcher.
//
// MIT License
//
// Copyright (c) 2026 the authors of the scripts in this repository
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
