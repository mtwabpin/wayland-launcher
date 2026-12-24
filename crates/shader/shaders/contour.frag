#version 300 es
precision highp float;
precision highp int;
out vec4 sk_out;
uniform float sk_height;
float sk_saturate(float x){return clamp(x,0.,1.);}
vec2 sk_saturate(vec2 x){return clamp(x,0.,1.);}
vec3 sk_saturate(vec3 x){return clamp(x,0.,1.);}
vec4 sk_saturate(vec4 x){return clamp(x,0.,1.);}
// @name Contours
// @description The contour lines of a map, slowly changing
// @author Kolahal
// @version 1.0
// @license MIT
// @tags pattern, touch
// @param relief 0.0..1.5 = 1.0 Hill shading
// @animated
// @fps 10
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
