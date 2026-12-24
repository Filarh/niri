#version 100

// Atlas of four brush strokes, rendered once: r = coverage, g and b = slope of the paint across and
// along the stroke. Each stroke is a row of the texture, painted from left to right.

precision highp float;

varying vec2 v_coords;

float hash(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

float noise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), f.x),
               mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), f.x), f.y);
}

// Paint thickness: bristle grooves that run along the stroke, and paint pushed to the sides.
float height(float s, float v, float seed) {
    float wide = noise(vec2(v * 4.0 + seed * 17.0, s * 2.0 + seed));
    float fine = noise(vec2(v * 11.0 + seed * 31.0, s * 3.5 + seed));
    float rim = smoothstep(0.5, 0.85, abs(v)) * (1.0 - smoothstep(0.85, 1.0, abs(v)));
    return wide * 0.55 + fine * 0.45 + rim * 0.35;
}

void main() {
    float row = floor(v_coords.y * 4.0);
    float seed = row + 1.0;
    float s = v_coords.x;
    // Leave a margin, so that rows don't bleed into each other.
    float v = (fract(v_coords.y * 4.0) * 2.0 - 1.0) * 1.08;

    float h = height(s, v, seed);
    float dv = height(s, v + 0.05, seed) - height(s, v - 0.05, seed);
    float ds = height(s + 0.02, v, seed) - height(s - 0.02, v, seed);

    // Uneven sides, a rounded start, and bristles that lift off at different points at the end.
    float bristle = noise(vec2(v * 9.0 + seed * 7.0, seed));
    float side = 1.0 - abs(v) - 0.10 * noise(vec2(s * 7.0, seed * 5.0 + sign(v)));
    float round_start = s - 0.07 * v * v - 0.03 * bristle;
    float lift = 0.97 - 0.05 * v * v - 0.24 * bristle - s;
    float cover = smoothstep(0.0, 0.10, side) * smoothstep(0.0, 0.025, round_start)
        * smoothstep(0.0, 0.05, lift);
    // The brush runs dry towards the end.
    cover *= 1.0 - 0.75 * smoothstep(0.45, 1.0, s) * smoothstep(0.55, 0.35, h);

    gl_FragColor = vec4(cover, dv * 0.5 + 0.5, ds * 0.5 + 0.5, 1.0);
}
