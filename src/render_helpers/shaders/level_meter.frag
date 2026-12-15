precision highp float;

#if defined(DEBUG_FLAGS)
uniform float niri_tint;
#endif

uniform float niri_alpha;
uniform float niri_scale;

uniform vec2 niri_size;
varying vec2 niri_v_coords;

// Maps element coordinates to window coordinates (origin at the window's top-left corner).
uniform mat3 input_to_geo;
uniform vec2 win_size;
// Top-left, top-right, bottom-right, bottom-left.
uniform vec4 win_radius;
// 0: glow, 1: arc.
uniform float style;
uniform float width;
uniform float glow_width;
uniform float level;
uniform float peak;
uniform vec4 color_low;
uniform vec4 color_high;
uniform vec4 color_peak;
// Glow width along the outline: 24 values for equal stretches from the bottom center clockwise.
uniform vec4 profile0;
uniform vec4 profile1;
uniform vec4 profile2;
uniform vec4 profile3;
uniform vec4 profile4;
uniform vec4 profile5;
// Ink drops: position along the outline (like the profile), distance out, radius, alpha; then
// the position where it broke off, and the thickness of the neck joining it there.
uniform vec4 drop0a;
uniform vec4 drop0b;
uniform vec4 drop1a;
uniform vec4 drop1b;
uniform vec4 drop2a;
uniform vec4 drop2b;
uniform vec4 drop3a;
uniform vec4 drop3b;
uniform vec4 drop4a;
uniform vec4 drop4b;
uniform vec4 drop5a;
uniform vec4 drop5b;
uniform vec4 drop6a;
uniform vec4 drop6b;
uniform vec4 drop7a;
uniform vec4 drop7b;
uniform vec4 drop8a;
uniform vec4 drop8b;
uniform vec4 drop9a;
uniform vec4 drop9b;

#define HALF_PI 1.5707963

// Arc length along one half of the window outline, from the bottom center up to the top center.
//
// p is in coordinates where this half's corners are on the left, rb and rt are the radii of its
// bottom and top corners. Corners are measured along the middle of the meter, so that square
// corners still take some length and the meter turns them smoothly. Returns (position, length).
vec2 half_arc(vec2 p, float rb, float rt) {
    float hw = win_size.x * 0.5;
    float h = win_size.y;
    float mid = width * 0.5;

    float l_bottom = max(hw - rb, 0.0);
    float l_bottom_corner = HALF_PI * (rb + mid);
    float l_side = max(h - rb - rt, 0.0);
    float l_top_corner = HALF_PI * (rt + mid);
    float l_top = max(hw - rt, 0.0);
    float total = l_bottom + l_bottom_corner + l_side + l_top_corner + l_top;

    float s;
    if (p.x <= rb && h - rb <= p.y) {
        // From pointing down (0) to pointing left (1).
        vec2 v = p - vec2(rb, h - rb);
        float a = clamp(atan(-v.x, v.y) / HALF_PI, 0.0, 1.0);
        s = l_bottom + a * l_bottom_corner;
    } else if (p.x <= rt && p.y <= rt) {
        // From pointing left (0) to pointing up (1).
        vec2 v = p - vec2(rt);
        float a = clamp(atan(-v.y, -v.x) / HALF_PI, 0.0, 1.0);
        s = l_bottom + l_bottom_corner + l_side + a * l_top_corner;
    } else if (h <= p.y) {
        s = clamp(hw - p.x, 0.0, l_bottom);
    } else if (p.y <= 0.0) {
        s = total - clamp(hw - p.x, 0.0, l_top);
    } else {
        s = l_bottom + l_bottom_corner + clamp(h - rb - p.y, 0.0, l_side);
    }

    return vec2(s, total);
}

// Signed distance from the window's rounded rectangle, positive outside.
float window_distance(vec2 p) {
    vec2 half_size = win_size * 0.5;
    vec2 q = p - half_size;
    float r = q.x < 0.0
        ? (q.y < 0.0 ? win_radius.x : win_radius.w)
        : (q.y < 0.0 ? win_radius.y : win_radius.z);
    vec2 d = abs(q) - half_size + vec2(r);
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0) - r;
}

vec3 srgb_to_linear(vec3 color) {
    return pow(color, vec3(2.2));
}

vec3 linear_to_srgb(vec3 color) {
    return pow(color, vec3(1.0 / 2.2));
}

// Color of the scale at t in [0, 1]: low, rising to high, turning to peak near the top.
vec4 scale_color(float t) {
    float to_high = smoothstep(0.0, 0.5, t);
    float to_peak = smoothstep(0.55, 0.95, t);
    vec3 rgb = mix(srgb_to_linear(color_low.rgb), srgb_to_linear(color_high.rgb), to_high);
    rgb = mix(rgb, srgb_to_linear(color_peak.rgb), to_peak);
    float a = mix(mix(color_low.a, color_high.a, to_high), color_peak.a, to_peak);
    return vec4(rgb, a);
}

// Coverage across the meter: a solid core hugging the window, thicker at higher levels, with a
// soft glow outside it that fades out at the full width.
float profile(float d, float lvl) {
    float core = width * mix(0.6, 0.9, lvl);
    float core_alpha = clamp((core - d) * niri_scale + 0.5, 0.0, 1.0);

    float g = clamp((d - core) / max(width - core, 1.0 / niri_scale), 0.0, 1.0);
    float glow = (1.0 - g) * (1.0 - g) * mix(0.25, 0.6, lvl);

    // Start slightly under the window so that no gap shows along its anti-aliased edge.
    float inner = clamp(d * niri_scale + 1.0, 0.0, 1.0);
    float outer = clamp((width - d) * niri_scale + 0.5, 0.0, 1.0);
    return max(core_alpha, glow) * inner * outer;
}

// Catmull-Rom weight of a profile value at distance x (in values) from it: interpolates the
// values exactly, with crisp transitions between them.
float catmull_rom(float x) {
    x = abs(x);
    if (x < 1.0)
        return 1.5 * x * x * x - 2.5 * x * x + 1.0;
    if (x < 2.0)
        return -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0;
    return 0.0;
}

// Values sit at the middle of 24 equal stretches of the outline.
float knot(float value, float index, float pos) {
    float x = pos * 24.0 - index - 0.5;
    // Wrap around the closed outline.
    x -= 24.0 * floor((x + 12.0) / 24.0);
    return value * catmull_rom(x);
}

// Glow width profile at pos along the outline.
float profile_at(float pos) {
    float v = 0.0;
    v += knot(profile0.x, 0.0, pos) + knot(profile0.y, 1.0, pos);
    v += knot(profile0.z, 2.0, pos) + knot(profile0.w, 3.0, pos);
    v += knot(profile1.x, 4.0, pos) + knot(profile1.y, 5.0, pos);
    v += knot(profile1.z, 6.0, pos) + knot(profile1.w, 7.0, pos);
    v += knot(profile2.x, 8.0, pos) + knot(profile2.y, 9.0, pos);
    v += knot(profile2.z, 10.0, pos) + knot(profile2.w, 11.0, pos);
    v += knot(profile3.x, 12.0, pos) + knot(profile3.y, 13.0, pos);
    v += knot(profile3.z, 14.0, pos) + knot(profile3.w, 15.0, pos);
    v += knot(profile4.x, 16.0, pos) + knot(profile4.y, 17.0, pos);
    v += knot(profile4.z, 18.0, pos) + knot(profile4.w, 19.0, pos);
    v += knot(profile5.x, 20.0, pos) + knot(profile5.y, 21.0, pos);
    v += knot(profile5.z, 22.0, pos) + knot(profile5.w, 23.0, pos);
    return clamp(v, 0.0, 1.0);
}

// Smooth minimum: blends two shapes with a rounded join of size k.
float smin(float a, float b, float k) {
    float h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

// Signed distance to an ink drop pinching off the outline, at pos along the outline and d outside
// the window: a round drop, joined while the neck lasts by a capsule that thins towards it.
float drop_at(vec4 a, vec4 b, float pos, float d, float perimeter) {
    if (a.w <= 0.0 || a.z <= 0.0)
        return 1e4;

    // Pixel relative to the drop, along and across the outline.
    float dp = pos - a.x;
    dp -= floor(dp + 0.5);
    vec2 to_drop = vec2(dp * perimeter, d - a.y);
    float dist = length(to_drop) - a.z;

    if (0.0 < b.y) {
        // The neck runs from the outline at the base to the drop.
        float db = pos - b.x;
        db -= floor(db + 0.5);
        vec2 p = vec2(db * perimeter, d + 1.0);
        vec2 to = p - to_drop;
        float h = clamp(dot(p, to) / max(dot(to, to), 1e-4), 0.0, 1.0);
        float radius = b.y * a.z * mix(0.8, 0.3, h);
        float neck = length(p - to * h) - radius;
        dist = smin(dist, neck, a.z * 0.7);
    }

    return dist;
}

// Keeps the more opaque of the drop so far, as (coverage times alpha, rim), and another drop.
vec2 max_drop(vec2 best, vec4 a, vec4 b, float pos, float d, float perimeter) {
    float dist = drop_at(a, b, pos, d, perimeter);
    if (1.0 <= dist)
        return best;
    float cov = clamp(0.5 - dist * niri_scale, 0.0, 1.0) * a.w;
    // A rim within about a pixel of the edge.
    float rim = clamp(1.0 + dist * niri_scale, 0.0, 1.0);
    return best.x < cov ? vec2(cov, rim) : best;
}

vec4 over(vec4 top, vec4 bottom) {
    return top + bottom * (1.0 - top.a);
}

// Premultiplied glow color and ink drops at window coordinates p.
vec4 glow_meter(vec2 p, float pos, float perimeter) {
    float d = window_distance(p);
    if (d < -1.0)
        return vec4(0.0);

    // Start slightly under the window so that no gap shows along its anti-aliased edge.
    float inner = clamp(d * niri_scale + 1.0, 0.0, 1.0);

    vec4 color = vec4(0.0);

    float prof = profile_at(pos);
    float w = glow_width * prof;
    if (w > 0.05) {
        // A crisp core hugging the window, and a halo fading out at the local width.
        float core = w * 0.4;
        float core_alpha = clamp((core - d) * niri_scale + 0.5, 0.0, 1.0);
        float t = max(d - core, 0.0) / max(w - core, 0.5);
        float halo = (1.0 - smoothstep(0.0, 1.0, t)) * mix(0.35, 0.7, prof);
        float a = max(core_alpha, halo) * inner;

        vec4 c = scale_color(prof);
        c.rgb = min(c.rgb * (1.0 + 0.4 * core_alpha), 1.0);
        c.a *= a;
        color = vec4(linear_to_srgb(c.rgb) * c.a, c.a);
    }

    // Ink drops: dark crimson ink with a gold rim, soft and round, each with its own opacity.
    vec2 drop = vec2(0.0);
    drop = max_drop(drop, drop0a, drop0b, pos, d, perimeter);
    drop = max_drop(drop, drop1a, drop1b, pos, d, perimeter);
    drop = max_drop(drop, drop2a, drop2b, pos, d, perimeter);
    drop = max_drop(drop, drop3a, drop3b, pos, d, perimeter);
    drop = max_drop(drop, drop4a, drop4b, pos, d, perimeter);
    drop = max_drop(drop, drop5a, drop5b, pos, d, perimeter);
    drop = max_drop(drop, drop6a, drop6b, pos, d, perimeter);
    drop = max_drop(drop, drop7a, drop7b, pos, d, perimeter);
    drop = max_drop(drop, drop8a, drop8b, pos, d, perimeter);
    drop = max_drop(drop, drop9a, drop9b, pos, d, perimeter);
    if (0.0 < drop.x) {
        vec3 ink = srgb_to_linear(color_peak.rgb) * 0.55;
        vec3 rgb = mix(ink, srgb_to_linear(color_high.rgb), drop.y * 0.7);
        float a = drop.x * inner * color_peak.a;
        color = over(vec4(linear_to_srgb(rgb) * a, a), color);
    }

    return color;
}

void main() {
    vec2 p = (input_to_geo * vec3(niri_v_coords, 1.0)).xy;

    vec2 arc = p.x < win_size.x * 0.5
        ? half_arc(p, win_radius.w, win_radius.x)
        : half_arc(vec2(win_size.x - p.x, p.y), win_radius.z, win_radius.y);
    float s = arc.x;
    float total = max(arc.y, 1.0);

    if (style < 0.5) {
        // Position along the whole outline: 0 at the bottom center, clockwise.
        float frac = 0.5 * s / total;
        float pos = p.x < win_size.x * 0.5 ? frac : 1.0 - frac;
        vec4 glow = glow_meter(p, pos, 2.0 * total) * niri_alpha;
#if defined(DEBUG_FLAGS)
        if (niri_tint == 1.0)
            glow = vec4(0.0, 0.2, 0.0, 0.2) + glow * 0.8;
#endif
        gl_FragColor = glow;
        return;
    }

    // The lit part grows from the bottom center, with an anti-aliased leading edge.
    float lit_len = level * total;
    float lit = clamp((lit_len - s) * niri_scale + 0.5, 0.0, 1.0);

    // Peak-hold mark, 3 logical pixels long, ending at the peak.
    float mark = 0.0;
    if (level < peak) {
        float center = peak * total - 1.5;
        mark = clamp((1.5 - abs(s - center)) * niri_scale + 0.5, 0.0, 1.0);
    }

    if (lit <= 0.0 && mark <= 0.0) {
        gl_FragColor = vec4(0.0);
        return;
    }

    float d = window_distance(p);

    vec4 color;
    if (mark <= lit) {
        color = scale_color(s / total);
        // A hot leading edge.
        float head = exp(-(lit_len - s) / 10.0);
        color.rgb = min(color.rgb * (1.0 + 0.5 * head), 1.0);
        color.a *= lit * profile(d, level);
    } else {
        color = scale_color(peak);
        color.rgb = min(color.rgb * 1.25, 1.0);
        color.a *= mark * profile(d, 1.0);
    }

    color = vec4(linear_to_srgb(color.rgb) * color.a, color.a);
    color = color * niri_alpha;

#if defined(DEBUG_FLAGS)
    if (niri_tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
