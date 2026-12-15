#version 100

// Final oil paint pass, at full resolution.
//
// 1. Upsamples the Kuwahara result, which is computed at a reduced resolution. For every pixel,
//    out of the four nearest low-resolution results, it picks the one closest in color to the
//    full-resolution source pixel. Since the Kuwahara result consists of flat patches, this keeps
//    the edges between the patches crisp and aligned with the actual content, without the smear
//    of a bilinear upscale.
//
// 2. Adds a brush texture: value noise integrated along the local stroke direction (a short line
//    integral convolution) gives bristle streaks, and its derivative along a fixed light
//    direction gives an impasto relief.

precision highp float;

varying vec2 v_coords;

// Full-resolution source.
uniform sampler2D tex;
// Kuwahara result at reduced resolution.
uniform sampler2D filtered;
// Orientation and anisotropy at reduced resolution.
uniform sampler2D tfm;
// Size of one full-resolution pixel in texture coordinates.
uniform vec2 texel;
// Size of one reduced-resolution texel in texture coordinates.
uniform vec2 small_texel;
// Strength of the brush texture.
uniform float brush;

const float SQRT_HALF = 0.7071068;

float hash(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

float value_noise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash(i);
    float b = hash(i + vec2(1.0, 0.0));
    float c = hash(i + vec2(0.0, 1.0));
    float d = hash(i + vec2(1.0, 1.0));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Bristle height: noise averaged along the stroke direction t, in [0, 1].
float bristles(vec2 p, vec2 t) {
    float sum = 0.0;
    for (int k = -3; k <= 3; k++)
        sum += value_noise(p + t * float(k) * 2.0);
    // Averaging reduces the contrast, bring it back up.
    return clamp((sum / 7.0 - 0.5) * 2.6 + 0.5, 0.0, 1.0);
}

vec4 closest(vec4 best, vec4 candidate, vec3 src, inout float best_dist) {
    vec3 diff = candidate.rgb - src;
    float dist = dot(diff, diff);
    if (dist < best_dist) {
        best_dist = dist;
        return candidate;
    }
    return best;
}

void main() {
    vec4 src = texture2D(tex, v_coords);

    // Centers of the four nearest reduced-resolution texels.
    vec2 base = (floor(v_coords / small_texel - 0.5) + 0.5) * small_texel;
    float best_dist = 1e30;
    vec4 color = vec4(0.0);
    color = closest(color, texture2D(filtered, base), src.rgb, best_dist);
    color = closest(color, texture2D(filtered, base + vec2(small_texel.x, 0.0)), src.rgb, best_dist);
    color = closest(color, texture2D(filtered, base + vec2(0.0, small_texel.y)), src.rgb, best_dist);
    color = closest(color, texture2D(filtered, base + small_texel), src.rgb, best_dist);

    vec3 rgb = color.rgb;
    float alpha = src.a;

    if (brush > 0.0) {
        vec2 t = texture2D(tfm, v_coords).xy * 2.0 - 1.0;
        float len = length(t);
        t = len > 0.0 ? t / len : vec2(0.0, 1.0);

        // Pixel position, scaled so that bristles are about 1.5 pixels wide.
        vec2 p = v_coords / texel / 1.5;
        vec2 light = vec2(-SQRT_HALF, -SQRT_HALF);

        float h = bristles(p, t);
        float h_lit = bristles(p + light, t);
        float h_shadow = bristles(p - light, t);

        // Bristle streaks modulate the paint thickness, the relief catches the light.
        float streak = (h - 0.5) * 0.16;
        float relief = (h_lit - h_shadow) * 0.12;
        rgb = rgb * (1.0 + brush * streak) + brush * relief * alpha;
    }

    gl_FragColor = vec4(clamp(rgb, vec3(0.0), vec3(alpha)), alpha);
}
