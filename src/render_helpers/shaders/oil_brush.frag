#version 100

// Final oil paint pass, at full resolution.
//
// 1. Upsamples the Kuwahara result, which is computed at a reduced resolution. For every pixel,
//    out of the four nearest low-resolution results, it picks the one closest in color to the
//    (bilinearly sampled) downsampled source. Since the Kuwahara result consists of flat patches,
//    this keeps the edges between the patches crisp, without the smear of a bilinear upscale.
//
// 2. Adds a brush texture with line integral convolution: noise integrated along the local stroke
//    direction. Fine noise gives bristle streaks, and coarse noise gives the paint ridges of
//    individual strokes, lit from the top left for an impasto relief. The texture modulates the
//    color multiplicatively, so dark areas stay calm.

precision highp float;

varying vec2 v_coords;

// Full-resolution source.
uniform sampler2D tex;
// Downsampled source.
uniform sampler2D small;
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
// Number of color levels per channel, or 0 to disable quantization.
uniform float levels;
// 256×256 random lattice values, repeating.
uniform sampler2D noise;

const float SQRT_HALF = 0.7071068;

// Value noise with lattice cells of 1 unit, from the repeating noise texture.
float value_noise(vec2 p) {
    return texture2D(noise, (p + 0.5) / 256.0).r;
}

// Noise integrated along the stroke direction t over 8 * spacing noise cells, in [0, 1].
float lic(vec2 p, vec2 t, float spacing) {
    float sum = 0.0;
    for (int k = -4; k <= 4; k++)
        sum += value_noise(p + t * float(k) * spacing);
    // Averaging reduces the contrast, bring it back up.
    return clamp((sum / 9.0 - 0.5) * 2.8 + 0.5, 0.0, 1.0);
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
    vec3 ref = texture2D(small, v_coords).rgb;

    // Centers of the four nearest reduced-resolution texels.
    vec2 base = (floor(v_coords / small_texel - 0.5) + 0.5) * small_texel;
    float best_dist = 1e30;
    vec4 color = vec4(0.0);
    color = closest(color, texture2D(filtered, base), ref, best_dist);
    color = closest(color, texture2D(filtered, base + vec2(small_texel.x, 0.0)), ref, best_dist);
    color = closest(color, texture2D(filtered, base + vec2(0.0, small_texel.y)), ref, best_dist);
    color = closest(color, texture2D(filtered, base + small_texel), ref, best_dist);

    vec3 rgb = color.rgb;
    float alpha = src.a;

    if (levels > 0.0) {
        // Quantize in a perceptual-ish (gamma 2) space so that gradients become flat patches.
        vec3 straight = alpha > 0.0 ? rgb / alpha : rgb;
        vec3 q = floor(sqrt(clamp(straight, 0.0, 1.0)) * levels + 0.5) / levels;
        rgb = q * q * alpha;
    }

    if (brush > 0.0) {
        vec2 t = texture2D(tfm, v_coords).xy * 2.0 - 1.0;
        float len = length(t);
        t = len > 0.0 ? t / len : vec2(0.0, 1.0);

        // Position in pixels.
        vec2 px = v_coords / texel;

        // Bristles: noise cells of 1.2 px integrated over about 24 px.
        float bristles = lic(px / 1.2, t, 2.5);

        // Paint ridges: noise cells of 5 px integrated over about 40 px, sampled on both sides
        // along the light direction to get the slope.
        vec2 light = vec2(-SQRT_HALF, -SQRT_HALF) * 1.5;
        float ridge_lit = lic((px + light) / 5.0, t, 1.0);
        float ridge_shadow = lic((px - light) / 5.0, t, 1.0);

        float streak = (bristles - 0.5) * 0.2;
        float relief = (ridge_lit - ridge_shadow) * 0.5;
        float paint = brush * (streak + relief);
        // Mostly multiplicative, so that dark areas stay calm, with a small additive part so
        // that the strokes stay visible on low-contrast mid tones.
        rgb = rgb * (1.0 + paint) + paint * 0.08 * alpha;
    }

    gl_FragColor = vec4(clamp(rgb, vec3(0.0), vec3(alpha)), alpha);
}
