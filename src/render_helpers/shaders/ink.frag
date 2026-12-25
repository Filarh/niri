#extension GL_OES_standard_derivatives : enable

precision highp float;

#if defined(DEBUG_FLAGS)
uniform float niri_tint;
#endif

uniform float niri_alpha;
uniform float niri_scale;
uniform vec2 niri_size;
varying vec2 niri_v_coords;

// The paint: see ink_blot.frag.
uniform sampler2D ink;
uniform vec2 canvas_size;
// One texel of it, relative to its size.
uniform vec2 texel;
// Thickness below which it doesn't cover the canvas.
uniform float thin;
// How far paint creeps along the grain of the canvas at most.
uniform float creep;

// The palette.
uniform vec3 low;
uniform vec3 high;
uniform vec3 peak;
uniform vec3 deep;

// The picture on the canvas, whose relief the paint runs over, if there's one.
uniform sampler2D relief;
uniform float relief_on;
uniform float relief_flip;

float niri_noise(vec2 p);
float niri_paint_height(vec3 rgb);
vec4 niri_canvas_light(vec4 color, vec2 slope, float limit);
float niri_light_falloff();
vec4 niri_light_paint(vec4 color, vec2 slope, float falloff);

float picture_height(vec2 p) {
    vec2 uv = p / canvas_size;
    uv.y = mix(uv.y, 1.0 - uv.y, relief_flip);
    return niri_paint_height(texture2D(relief, uv).rgb);
}

// How thick the paint is, or was before it dried to a film.
float ink_height(vec4 paint) {
    return paint.a * paint.a / max(paint.b, 0.00001);
}

// Part of the creep that follows the strokes.
const float ALONG = 0.55;

float paint_at(vec2 p) {
    return texture2D(ink, p / canvas_size).a;
}

void main() {
    vec2 p = niri_v_coords * canvas_size;

    // One pixel of the framebuffer on the canvas; the two can be turned differently.
    mat2 pixel = mat2(dFdx(p), dFdy(p));

    gl_FragColor = vec4(0.0);

    // The canvas isn't smooth: paint creeps along its grain, and farther along its strokes. The
    // factors add up to all of `creep` at most.
    vec2 broad = vec2(niri_noise(p / 34.0), niri_noise(p / 34.0 + 71.0)) - 0.5;
    vec2 grain = vec2(niri_noise(p / 9.0 + 13.0), niri_noise(p / 9.0 + 37.0)) - 0.5;
    vec2 source = p + (broad * 0.8 + grain * 0.2) * creep;

    // Most of the canvas has no paint, also not where the strokes can bring it from.
    vec2 near = vec2(ALONG * 0.5 * creep, 0.0);
    if (paint_at(source) + paint_at(source + near) + paint_at(source - near)
        + paint_at(source + near.yx) + paint_at(source - near.yx) <= 0.0)
        return;

    // The strokes of the picture right here: how they rise, and how this place is compared to
    // those around it.
    vec2 rise = vec2(0.0);
    float ridge = 0.0;
    if (relief_on > 0.0) {
        // About as wide as a stroke, so that the grain of the picture doesn't matter.
        const vec2 STROKE = vec2(6.5, 0.0);
        const vec2 HALF = vec2(2.0, -2.0);
        float r = picture_height(p + STROKE);
        float l = picture_height(p - STROKE);
        float b = picture_height(p + STROKE.yx);
        float t = picture_height(p - STROKE.yx);
        rise = vec2(r - l, b - t) * 0.5;
        ridge = (picture_height(p + HALF.xx) + picture_height(p + HALF.xy)
            + picture_height(p + HALF.yx) + picture_height(p + HALF.yy) - r - l - b - t) * 0.25;
    }
    float steepness = length(rise);
    vec2 along = steepness > 0.0 ? vec2(-rise.y, rise.x) / (steepness + 0.05) : vec2(0.0);

    float finger = niri_noise(p / 15.0 + 91.0) - 0.5;
    vec2 uv = (source + along * finger * ALONG * creep) / canvas_size;

    vec4 paint = texture2D(ink, uv);
    if (paint.a <= 0.0)
        return;
    float h = ink_height(paint);
    float right = ink_height(texture2D(ink, uv + vec2(texel.x, 0.0)));
    float below = ink_height(texture2D(ink, uv + vec2(0.0, texel.y)));
    vec2 slope = vec2(right - h, below - h);

    float wet = clamp(paint.b / paint.a, 0.0, 1.0);
    float body = smoothstep(thin, 1.1, h);

    // It settles into the grooves and leaves the ridges first, the more so the thinner it is.
    float level = h - ridge * mix(1.6, 0.3, body) * mix(1.8, 1.0, wet);

    // Sharp edges at any thickness: how far it is to the edge in pixels, from how steep it is there.
    float steep = max(length(slope) * 0.5 / niri_scale, 0.004);
    // Drying paint soaks in rather than ending at a line.
    steep = mix(0.14, steep, smoothstep(0.0, 0.7, wet));
    float cover = clamp((level - thin) / steep + 0.5, 0.0, 1.0);
    if (cover <= 0.0)
        return;

    // Pigment is carried to the edge of a puddle, and what's left in the middle lets the canvas
    // through as it thins out.
    float rim = (1.0 - smoothstep(0.0, 0.16, level - thin)) * wet;
    float bristle = niri_noise(vec2(p.x * 0.8 + p.y * 0.35, p.y * 0.12 - p.x * 0.05));
    float alpha = clamp(mix(0.42, 0.96, body) + rim * 0.32 - bristle * 0.12 * (1.0 - body), 0.0, 1.0);

    vec2 pigment = paint.rg / paint.a;
    vec3 rgb = mix(mix(low, high, pigment.x), peak, min(pigment.y / 0.65, 1.0) * 0.8);
    // Only the hardest beats get here.
    rgb = mix(rgb, deep, smoothstep(0.65, 1.0, pigment.y) * 0.85);
    // Paint is never mixed evenly.
    rgb *= 1.0 + 0.22 * broad.x;
    rgb *= 1.0 - 0.30 * rim - 0.12 * (bristle - 0.5);
    vec4 color = vec4(min(rgb, 1.0) * alpha, alpha);

    // Wet paint levels out where it's thick and bulges at the edge, and where it's thin it's as
    // rough as what's below. It's lit like all other paint.
    vec2 bulge = slope * (1.0 / ((1.0 + h) * (1.0 + h)) + 1.2 * rim) + rise * 0.25 * (1.0 - body);
    color = niri_canvas_light(color, bulge * 4.0, 0.30);
    float light = niri_light_falloff();
    if (light > 0.0)
        color = niri_light_paint(color, bulge * pixel, light);

    color *= cover * wet * niri_alpha;

#if defined(DEBUG_FLAGS)
    if (niri_tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
