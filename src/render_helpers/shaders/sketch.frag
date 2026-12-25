#version 100

// Sketches a patch around what a surface shows, a step at a time; see `sketch.rs`.
// All lengths are in logical pixels.

//_DEFINES_

precision highp float;

varying vec2 v_coords;

uniform sampler2D tex;
// Size of the patch, and of one texture pixel in it.
uniform vec2 size;
uniform float step_size;

uniform float seed;
// How far strokes can reach out, their width, and how far paint always reaches.
uniform float reach;
uniform float width;
uniform float cover;

// Matches the range of the option. `reach` is the longest of the above.
const int TAPS = 24;

vec4 at(vec2 pos) {
    return texture2D(tex, pos / size);
}

#if defined(STEP_CONTENT)
// Where the surface shows anything.
uniform mat3 patch_to_geo;
uniform mat3 geo_to_mask;
uniform float mask_threshold;
uniform float mask_softness;

float alpha_at(vec2 pos) {
    vec2 geo = (patch_to_geo * vec3(pos / size, 1.0)).xy;
    vec2 inside = step(vec2(0.0), geo) * step(geo, vec2(1.0));
    return texture2D(tex, (geo_to_mask * vec3(geo, 1.0)).xy).a * inside.x * inside.y;
}

void main() {
    vec2 pos = v_coords * size;
    float q = step_size * 0.25;
    float alpha = (alpha_at(pos + vec2(-q, -q)) + alpha_at(pos + vec2(q, -q))
        + alpha_at(pos + vec2(-q, q)) + alpha_at(pos + vec2(q, q))) * 0.25;
    gl_FragColor = vec4(clamp((alpha - mask_threshold) / mask_softness, 0.0, 1.0));
}
#endif

#if defined(STEP_DOWN)
// Up and down: r is where paint always reaches, g is how near something is to a stroke that passes by.
void main() {
    vec2 pos = v_coords * size;
    float close = 0.0;
    float beside = 0.0;
    float above = 0.0;
    float below = 0.0;
    for (int i = 0; i <= TAPS; i++) {
        float y = float(i) * step_size;
        if (y > reach)
            break;
        float up = at(pos - vec2(0.0, y)).r;
        float down = at(pos + vec2(0.0, y)).r;
        float nearest = max(up, down);
        close = max(close, nearest - y * y / (cover * cover));
        beside = max(beside, nearest * (1.0 - y / width));
        above = max(above, up * step(y, reach));
        below = max(below, down * step(y, reach));
    }
    // What's between two rows belongs to them.
    float between = min(above, below);
    gl_FragColor = vec4(max(close, between), max(beside, between), 0.0, 1.0);
}
#endif

#if defined(STEP_ACROSS)
// Sideways: g and b are how near something is to the right and to the left.
void main() {
    vec2 pos = v_coords * size;
    vec3 near = vec3(0.0);
    for (int i = 0; i <= TAPS; i++) {
        float x = float(i) * step_size;
        if (x > reach)
            break;
        vec2 right = at(pos + vec2(x, 0.0)).rg;
        vec2 left = at(pos - vec2(x, 0.0)).rg;
        near.x = max(near.x, max(right.x, left.x) - x * x / (cover * cover));
        near.yz = max(near.yz, vec2(right.y, left.y) * (1.0 - x / reach));
    }
    gl_FragColor = vec4(near, 1.0);
}
#endif

#if defined(STEP_STROKES)
// Position of the patch relative to the surface: strokes stay in place when it grows.
uniform vec2 origin;
// Left, top, right and bottom of what paint shouldn't spread onto.
uniform vec4 keep_out;

float niri_hash(vec2 p);
float niri_noise(vec2 p);
float niri_spread(vec2 around, float seed);

// Different for every stroke and opening.
float dice(float stroke, float which) {
    return niri_hash(vec2(stroke * 13.7 + 211.0, which * 71.3 + seed * 37.1 + 17.0));
}

void main() {
    vec2 pos = v_coords * size;
    vec2 p = pos + origin;

    vec2 outside = max(keep_out.xy - p, p - keep_out.zw);
    float ragged = niri_spread(p / 30.0, seed);
    // A few bristles get there anyway, so that this doesn't end in a line either.
    float room = smoothstep(0.0, width, max(outside.x, outside.y) + width * ragged);

    // Nothing that can be read is left without paint, no matter where the strokes go.
    float apart = sqrt(clamp(1.0 - at(pos).r, 0.0, 1.0));
    float end = mix(0.2, 0.65 + 0.35 * ragged, room);
    float close = 1.0 - smoothstep(end * 0.1, end, apart);
    if (close >= 1.0) {
        gl_FragColor = vec4(1.0);
        return;
    }

    // Quick, slanted strokes over whatever is there. Each starts and ends elsewhere.
    float slant = mix(0.06, 0.24, dice(0.5, 9.0)) * (step(0.5, dice(0.5, 10.0)) * 2.0 - 1.0);
    float row = floor((p.y - slant * p.x) / width);
    float strokes = 0.0;
    for (int i = -3; i <= 3; i++) {
        float k = row + float(i);
        float bend = niri_noise(vec2(p.x / 110.0 + seed, k * 7.3 + seed * 3.0)) - 0.5;
        float center = (k + 0.5 + (dice(k, 1.0) - 0.5) * 0.6 + bend * 1.1) * width + slant * p.x;
        float across = abs(p.y - center) / (width * (0.45 + 0.35 * dice(k, 2.0)));

        vec2 near = at(vec2(pos.x, center - origin.y)).gb;
        float left = step(near.y, near.x);
        float past = (1.0 - max(near.x, near.y)) * reach;
        float tip = reach * mix(0.4, 1.0, smoothstep(0.25, 0.75, niri_spread(vec2(left * 4.0, k), seed)));
        float along = max(past - tip * 0.15, 0.0) / (tip * 0.85);
        // Paint runs out along the stroke.
        strokes = max(strokes, 1.0 - smoothstep(0.0, 1.0, length(vec2(across * across, along))));
    }

    gl_FragColor = vec4(max(strokes * room, close));
}
#endif
