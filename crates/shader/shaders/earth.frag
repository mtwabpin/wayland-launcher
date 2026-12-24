#version 300 es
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
// @tags space, earth, night, battery
// @param lights 0..100 = 80 City lights @follow battery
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
