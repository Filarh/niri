
// Text painted with a brush, for translucent windows such as terminals.
//
// Text is where the surface is more opaque than around it, so no window-specific setup is needed,
// and opaque blocks stay as they are. The body of the letters stays sharp to be legible; the
// paint shows around it: bristle streaks, relief, a shadow on the painting below, and splatter.
//
// Samples up to OIL_TEXT_REACH pixels away, see `clipped_surface.rs`.
uniform vec2 niri_texel;
uniform float oil_text;

float oil_hash(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

float oil_noise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(oil_hash(i), oil_hash(i + vec2(1.0, 0.0)), f.x),
               mix(oil_hash(i + vec2(0.0, 1.0)), oil_hash(i + vec2(1.0, 1.0)), f.x), f.y);
}

vec4 oil_paint_text(vec2 coords) {
    vec2 p = coords / niri_texel;

    // The hand trembles by less than half a pixel.
    vec2 wobble = vec2(oil_noise(p / vec2(11.0, 7.0)), oil_noise(p / vec2(7.0, 11.0) + 41.0)) - 0.5;
    vec2 q = p + wobble * 0.8 * oil_text;

    // Bristles of a slanted brush.
    vec2 dir = vec2(0.86, -0.51);
    vec2 normal = vec2(0.51, 0.86);
    float bristle = oil_noise(vec2(dot(p, dir) / 9.0, dot(p, normal) / 1.1));

    vec4 color = texture2D(tex, q * niri_texel);
    vec4 trail = texture2D(tex, (q - dir * (1.0 + 3.6 * bristle)) * niri_texel);
    float above = texture2D(tex, (q - 1.0) * niri_texel).a;
    float below = texture2D(tex, (q + 0.8) * niri_texel).a;
    float ahead = texture2D(tex, (q + dir * 2.2) * niri_texel).a;
    float ahead2 = texture2D(tex, (q + dir * 4.6) * niri_texel).a;

    // The most translucent pixel around is the background.
    float bg = min(min(min(color.a, trail.a), min(above, below)), min(ahead, ahead2));
    float range = 1.0 - bg;
    vec4 splat = vec4(0.0);
    float splat_cov = 0.0;

    // Splatter: up to one drop per cell, with the color of a letter nearby.
    vec2 cell = floor(p / 7.0);
    if (0.02 < range && oil_hash(cell + 7.0) < 0.3 * oil_text) {
        vec2 rnd = vec2(oil_hash(cell + 19.0), oil_hash(cell + 53.0));
        vec2 center = (cell + 0.22 + 0.56 * rnd) * 7.0;
        float angle = 6.2831853 * oil_hash(cell + 91.0);
        vec2 from = center + vec2(cos(angle), sin(angle)) * (4.0 + 4.0 * rnd.y);
        splat = texture2D(tex, from * niri_texel);
        float under = texture2D(tex, center * niri_texel).a;

        // A few big drops, and many fine ones.
        float radius = 0.55 + 1.2 * rnd.x * rnd.x * rnd.x;
        vec2 d = p - center;
        d = vec2(dot(d, dir) * 0.75, dot(d, normal));
        splat_cov = clamp(radius - length(d) + 0.5, 0.0, 1.0)
            * step(bg + 0.5 * range, splat.a)
            * clamp((1.0 - under) / range, 0.0, 1.0);
        splat.rgb = min(splat.rgb * (1.0 - 0.25 * clamp((d.x + d.y) / radius, -1.0, 1.0)), splat.a);
    }

    if (range <= 0.02)
        return color;

    float ink = (color.a - bg) / range;
    vec4 around = clamp((vec4(above, below, ahead, ahead2) - bg) / range, 0.0, 1.0);

    // Paint dragged out of the letter as the brush lifts, but not into its counters.
    float drag = clamp((trail.a - bg) / range, 0.0, 1.0) * smoothstep(0.42, 0.75, bristle)
        * (1.0 - ink) * 0.75 * oil_text * (1.0 - max(around.z, around.w));

    // Lit from the top left, like the painting.
    color.rgb *= 1.0 - around.x * (1.0 - ink) * 0.6 * oil_text;
    float paint = 1.0 + oil_text * ((around.y - around.x) * 0.16 + (bristle - 0.55) * 0.38);
    color = mix(color, trail, drag);
    color.rgb = min(color.rgb * mix(1.0, paint, max(ink, drag)), color.a);

    return mix(color, splat, splat_cov * (1.0 - ink) * 0.95);
}
