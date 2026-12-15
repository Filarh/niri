#version 100

// Final oil paint pass, at full resolution.
//
// 1. Upsamples the Kuwahara result, which is computed at a reduced resolution, with a soft best
//    match: the four nearest low-resolution results are weighted bilinearly, but the ones much
//    further in color from the (bilinearly upsampled) source than the closest one are dropped.
//    Since the Kuwahara result consists of flat patches, this is smooth inside the patches and
//    keeps the edges between them crisp, without the smear of a bilinear upscale.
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
// Direction of the long axis of the surface, for strokes where there is no clear flow.
uniform vec2 long_axis;
// Length of the strokes relative to the default.
uniform float stroke;

const float SQRT_HALF = 0.7071068;
const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

// Value noise with lattice cells of 1 unit, from the repeating noise texture.
float value_noise(vec2 p) {
    return texture2D(noise, (p + 0.5) / 256.0).r;
}

// Noise integrated along the stroke direction t over 6 * spacing noise cells, in [0, 1].
float lic(vec2 p, vec2 t, float spacing) {
    float sum = 0.0;
    for (int k = -3; k <= 3; k++)
        sum += value_noise(p + t * float(k) * spacing);
    // Averaging reduces the contrast, bring it back up.
    return clamp((sum / 7.0 - 0.5) * 2.6 + 0.5, 0.0, 1.0);
}

void main() {
    vec4 src = texture2D(tex, v_coords);

    vec3 tf = texture2D(tfm, v_coords).xyz;
    vec2 t = tf.xy * 2.0 - 1.0;
    float anisotropy = tf.z;
    float len = length(t);
    t = len > 0.0 ? t / len : long_axis;

    // Where there is no clear flow, stroke along the long axis of the surface, like a painter
    // would on a narrow strip.
    float coherence = smoothstep(0.15, 0.6, anisotropy);
    if (dot(t, long_axis) < 0.0)
        t = -t;
    t = normalize(mix(long_axis, t, coherence) + vec2(1e-6));

    // Position in pixels.
    vec2 px = v_coords / texel;

    // Reference color from the bilinearly upsampled source, looked up with a jitter along the
    // stroke direction so that patch edges look like brush edges rather than a pixel grid.
    vec2 jitter = t * (value_noise(px / 3.0) - 0.5) * 3.0 * texel;
    vec3 ref = texture2D(small, v_coords + jitter).rgb;

    // The four nearest reduced-resolution texels and their bilinear weights.
    vec2 pos = v_coords / small_texel - 0.5;
    vec2 f = fract(pos);
    vec2 base = (floor(pos) + 0.5) * small_texel;
    vec4 c0 = texture2D(filtered, base);
    vec4 c1 = texture2D(filtered, base + vec2(small_texel.x, 0.0));
    vec4 c2 = texture2D(filtered, base + vec2(0.0, small_texel.y));
    vec4 c3 = texture2D(filtered, base + small_texel);
    vec4 w = vec4((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);

    // Soft best match: candidates that are much further from the reference color than the best
    // one get no weight. Inside a flat patch all candidates are close, giving a smooth bilinear
    // result; at patch boundaries the closest side wins, giving a crisp edge.
    vec3 d0 = c0.rgb - ref;
    vec3 d1 = c1.rgb - ref;
    vec3 d2 = c2.rgb - ref;
    vec3 d3 = c3.rgb - ref;
    vec4 dist = vec4(dot(d0, d0), dot(d1, d1), dot(d2, d2), dot(d3, d3));
    float best = min(min(dist.x, dist.y), min(dist.z, dist.w));
    w *= exp(-(dist - best) * 3000.0);
    w /= max(w.x + w.y + w.z + w.w, 1e-6);
    vec4 color = c0 * w.x + c1 * w.y + c2 * w.z + c3 * w.w;

    vec3 rgb = color.rgb;
    float alpha = src.a;

    // Bristles: noise cells of 1.2 px integrated over about 24 px along the stroke.
    float bristles = lic(px / 1.2, t, 3.3 * stroke);

    if (levels > 0.0) {
        // Quantize the luminance in a perceptual-ish (gamma 2) space so that gradients become
        // flat patches. The chroma is kept: quantizing channels separately shifts the hue of
        // low-saturation colors.
        float luma = dot(rgb, LUMA);
        if (luma > 0.0 && alpha > 0.0) {
            float level = sqrt(clamp(luma / alpha, 0.0, 1.0));
            // Dither the level boundaries with the bristle noise, so that they follow the strokes
            // like paint layers rather than forming bands.
            level += (bristles - 0.5) * 0.8 * coherence / levels;
            float q = max(floor(level * levels + 0.5) / levels, 0.5 / levels);
            rgb *= q * q * alpha / luma;
        }
    }

    if (brush > 0.0) {
        // Paint ridges: noise cells of 5 px integrated over about 40 px, sampled on both sides
        // along the light direction to get the slope.
        vec2 light = vec2(-SQRT_HALF, -SQRT_HALF) * 1.5;
        float ridge_lit = lic((px + light) / 5.0, t, 1.33 * stroke);
        float ridge_shadow = lic((px - light) / 5.0, t, 1.33 * stroke);

        float streak = (bristles - 0.5) * 0.3;
        float relief = (ridge_lit - ridge_shadow) * 0.5;
        // Tone the texture down where there is no clear flow (there the strokes follow the long
        // axis of the surface), and in dark areas, which should stay calm.
        float luma = alpha > 0.0 ? dot(rgb, LUMA) / alpha : 0.0;
        float strength = smoothstep(0.04, 0.25, luma) * mix(0.3, 1.0, coherence);
        // Keep the modulation moderate, so that strong relief can't darken pixels to black.
        float paint = clamp(brush * strength * (streak + relief), -0.35, 0.35);
        // Mostly multiplicative, so that dark areas stay calm, with a small additive part so
        // that the strokes stay visible on low-contrast mid tones.
        rgb = rgb * (1.0 + paint) + paint * 0.08 * alpha;
    }

    gl_FragColor = vec4(clamp(rgb, vec3(0.0), vec3(alpha)), alpha);
}
