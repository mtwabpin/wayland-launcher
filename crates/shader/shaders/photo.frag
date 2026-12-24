// @name Photo
// @description One of your own pictures. Where it doesn't have the shape of the screen, a soft copy of it fills the edges
// @license GPL-3.0-or-later
// @tags photo
// @image photo Photo
// @needs photo
// @param fit fill|edges|whole = edges How it fits
// @param soft 0.0..1.0 = 0.0 Blur
// @param shade 0.0..1.0 = 0.0 Darker
//
// Part of this launcher. Also an example of a shader that takes a photo and has a choice as a parameter.

// Sixteen soft copies around the place, from a smaller version of the photo: smooth, whatever the size.
vec3 blurred(vec2 at, float radius) {
    vec3 sum = vec3(0.0);
    float level = max(log2(radius * max(photoSize.x, photoSize.y)) - 1.5, 0.0);
    for (int i = 0; i < 16; i++) {
        float r = sqrt((float(i) + 0.5) / 16.0) * radius, a = float(i) * 2.39996;
        sum += textureLod(photo, at + r * vec2(cos(a), sin(a) * photoSize.x / photoSize.y), level).rgb;
    }
    return sum / 16.0;
}

void mainImage(out vec4 color, in vec2 p) {
    vec2 full = resolution / photoSize, middle = p - 0.5 * resolution;
    float cover = max(full.x, full.y), inside = min(full.x, full.y);
    // Filling the screen may cut off a little. "edges" shows everything once more than an eighth would be lost.
    bool all = fit > 1.5 || (fit > 0.5 && cover / inside > 1.14);
    vec2 q = middle / ((all ? inside : cover) * photoSize) * vec2(1.0, -1.0);
    vec3 c;
    if (abs(q.x) <= 0.5 && abs(q.y) <= 0.5) {
        c = soft > 0.0 ? blurred(0.5 + q, 0.002 + 0.12 * soft * soft) : texture(photo, 0.5 + q).rgb;
    } else if (fit > 1.5) {
        c = bg.rgb;
    } else {
        vec2 wide = middle / (cover * photoSize) * vec2(1.0, -1.0);
        c = blurred(0.5 + 0.9 * wide, 0.06) * 0.7;
    }
    // Less than a step of noise, so that soft slopes have no bands.
    c += (fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0 * step(0.001, soft + shade);
    color = vec4(c * (1.0 - 0.9 * shade), 1.0);
}
