
// Value noise shared by everything that's painted.

float niri_hash(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

float niri_noise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(niri_hash(i), niri_hash(i + vec2(1.0, 0.0)), f.x),
               mix(niri_hash(i + vec2(0.0, 1.0)), niri_hash(i + 1.0), f.x), f.y);
}
