
// What everything that's painted has in common.

// How thick the paint of a color is: lighter paint is thicker.
float niri_paint_height(vec3 rgb) {
    return dot(rgb, vec3(0.299, 0.587, 0.114));
}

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

// How far paint spreads in a direction (a unit vector), from 0 to 1 and 0.5 on average: a few lobes,
// and smaller fingers between them.
float niri_spread(vec2 around, float seed) {
    return niri_noise(around * 1.3 + seed) * 0.65 + niri_noise(around * 3.1 + seed * 1.7) * 0.35;
}
