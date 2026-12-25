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
// Top-left, top-right, bottom-right, bottom-left; negative for painted edges.
uniform vec4 win_radius;
// 0: brush strokes, 1: arc.
uniform float style;
uniform float width;
uniform float glow_width;
uniform float level;
uniform float peak;
uniform vec4 color_low;
uniform vec4 color_high;
uniform vec4 color_peak;
// Strokes along the outline: 24 for equal stretches from the bottom center clockwise. The fraction is
// how much paint there is, and the integer part is a seed that changes with every new stroke.
uniform vec4 profile0;
uniform vec4 profile1;
uniform vec4 profile2;
uniform vec4 profile3;
uniform vec4 profile4;
uniform vec4 profile5;
// Paint flicked off: position along the outline (like the strokes), distance out, radius, alpha;
// then the position where it broke off, and the thickness of the neck joining it there.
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
#define STROKES 24.0
// The light of the oil effect's strokes comes from the top left.
#define LIGHT vec2(-0.7)

// From rounding_alpha.frag.
float niri_edge_hash(vec2 p);
float niri_edge_noise(vec2 p);
float niri_rounding_alpha(vec2 coords, vec2 size, vec4 corner_radius);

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
    r = abs(r);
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

// Position along the outline of the window as a rectangle: the length from the bottom center
// clockwise in logical pixels; then the signed distance from it, positive outside. Paint is not
// bound by rounded corners: it turns around them.
vec2 outline(vec2 p, out vec2 normal, out float perimeter) {
    // Length that turning around a corner takes.
    const float TURN = 14.0;
    bool left = p.x < win_size.x * 0.5;
    float hw = win_size.x * 0.5;
    float h = win_size.y;
    perimeter = 2.0 * (win_size.x + h + 2.0 * TURN);

    // Distances inwards from the edges of this half.
    vec3 e = vec3(left ? p.x : win_size.x - p.x, h - p.y, p.y);
    float s;
    float d;
    if (e.x < 0.0 && min(e.y, e.z) < 0.0) {
        bool bottom = e.y < 0.0;
        vec2 v = vec2(e.x, bottom ? -e.y : e.z);
        d = length(v);
        normal = v / d;
        float a = atan(-v.x, abs(v.y)) / HALF_PI;
        s = bottom ? hw + a * TURN : hw + TURN + h + (1.0 - a) * TURN;
    } else {
        d = -min(e.x, min(e.y, e.z));
        if (-d == e.y) {
            normal = vec2(0.0, 1.0);
            s = hw - e.x;
        } else if (-d == e.z) {
            normal = vec2(0.0, -1.0);
            s = hw + 2.0 * TURN + h + e.x;
        } else {
            normal = vec2(-1.0, 0.0);
            s = hw + TURN + e.y;
        }
    }
    if (!left) {
        normal.x = -normal.x;
        s = perimeter - s;
    }
    return vec2(s, d);
}

// Value of the stroke with an index in [0, STROKES).
float stroke_value(float i) {
    float k = floor(i / 4.0);
    vec4 v = k < 0.5 ? profile0
        : k < 1.5 ? profile1
        : k < 2.5 ? profile2
        : k < 3.5 ? profile3
        : k < 4.5 ? profile4
        : profile5;
    return dot(v, step(abs(vec4(0.0, 1.0, 2.0, 3.0) - (i - 4.0 * k)), vec4(0.5)));
}

vec4 over(vec4 top, vec4 bottom) {
    return top + bottom * (1.0 - top.a);
}

// Lays one brush stroke along the outline under the color so far, in premultiplied linear light.
//
// The bass is painted with a broad brush at the bottom, and the highs with a fine one at the top.
// The louder, the more paint: a longer and wider stroke, with thicker ridges. The brush is pressed
// down at the start, and flicked away from the window at the end, where it runs dry.
vec4 lay_stroke(vec4 above, float index, float s, float d, float cell, vec2 normal) {
    float i = mod(index, STROKES);
    float value = stroke_value(i);
    float seed = floor(value);
    value -= seed;
    if (value < 0.02)
        return above;

    float key = i * 7.31 + seed * 3.77;
    vec3 rnd = vec3(niri_edge_hash(vec2(key, 1.7)), niri_edge_hash(vec2(key, 5.3)), niri_edge_hash(vec2(key, 9.1)));
    float bass = abs(i - 11.5) / 11.5;

    float half_len = cell * mix(0.5, 0.85, bass) * (0.55 + 0.6 * value) * (0.8 + 0.4 * rnd.z);
    float x = s - (index + 0.5 + (rnd.x - 0.5) * 0.6) * cell;
    float u = x / half_len * (rnd.y < 0.5 ? -1.0 : 1.0);
    if (1.0 <= abs(u))
        return above;

    // Up to PAINT_REACH in level_meter.rs together.
    float full = glow_width * pow(value, 0.8);
    float lift = smoothstep(-0.1, 1.0, u);
    float flick = full * (0.35 + rnd.z) * lift * lift;
    float outer = flick + full * (0.6 + 0.25 * rnd.x) * smoothstep(-1.2, -0.5, u) * (1.0 - 0.7 * lift);
    // Until the brush leaves the window, the stroke goes on under it.
    float inner = mix(-40.0, flick, smoothstep(0.0, 0.45, u));
    // Hands are not rulers.
    float bow = d + (niri_edge_noise(vec2(s / 46.0, key)) - 0.5) * full * 0.3;
    if (outer + 2.0 < bow || bow < inner - 3.0)
        return above;

    // Ridges left by the bristles run along the stroke.
    vec2 lane = vec2(x / mix(26.0, 46.0, bass) + key, bow / mix(1.0, 1.9, bass) + key * 3.0);
    float ridge = niri_edge_noise(lane);
    float slope = niri_edge_noise(lane + vec2(0.0, 0.5)) - ridge;

    // Every bristle starts, ends, and runs dry at its own place.
    float cover = clamp((1.0 - abs(u)) * half_len / 12.0 + (ridge - 0.6) * 1.6, 0.0, 1.0);
    cover *= clamp((outer - bow) / 1.4 + (ridge - 0.5) * 2.4, 0.0, 1.0);
    cover *= clamp((bow - inner) / 1.4 + 0.5 + (ridge - 0.5) * 2.4, 0.0, 1.0);
    float dry = 0.55 * lift + 0.3 * clamp(bow / max(outer, 1.0), 0.0, 1.0) - 0.35 * value;
    cover *= smoothstep(dry - 0.12, dry + 0.12, ridge + 0.08);
    if (cover <= 0.0)
        return above;

    // Colors are picked up together and only half mixed, so that they streak.
    float streak = niri_edge_noise(vec2(x / 70.0 + key, lane.y * 0.4)) - 0.5;
    vec4 paint = scale_color(clamp(value * 0.8 + streak * 0.75, 0.0, 1.0));

    // Paint is thick where it was pushed to: at the ridges and along the outer side.
    float facing = dot(normal, LIGHT);
    float pushed = clamp(1.0 - (outer - bow) / 2.5, 0.0, 1.0);
    float light = clamp(facing * (pushed * 0.45 - slope * 2.2), -0.45, 0.45);
    paint.rgb = paint.rgb * (1.0 + light * 1.6) + max(light, 0.0) * 0.12;

    float a = cover * paint.a;
    return over(above, vec4(paint.rgb * a, a));
}

// Signed distance to a fleck of paint flicked off the outline: heavy at the front, with a tail
// towards where it came from that thins as it breaks off. (x, y) relative to its center is `rel`.
float fleck(vec4 a, vec4 b, float s, float d, float perimeter, out vec2 rel) {
    rel = vec2(0.0);
    if (a.w <= 0.0 || a.z <= 0.0)
        return 1e4;

    // Relative to the fleck, along and across the outline.
    rel = vec2(s - a.x * perimeter, d - a.y);
    rel.x -= perimeter * floor(rel.x / perimeter + 0.5);
    float reach = a.z * 4.0 + a.y * b.y;
    if (reach < abs(rel.x) || reach < abs(rel.y))
        return 1e4;

    float from = (b.x - a.x);
    from -= floor(from + 0.5);
    vec2 back = vec2(from * perimeter, -a.y);
    float len = max(length(back), 0.1);
    back /= len;
    // As long as it's joined the tail goes all the way.
    float tail = mix(min(a.z * 3.2, len), len, step(0.01, b.y));
    float h = clamp(dot(rel, back) / tail, 0.0, 1.0);
    float r = a.z * mix(1.0, 0.12, sqrt(h));
    float rough = niri_edge_noise(rel * 0.55 + a.xy * vec2(901.0, 0.0) + b.x * 517.0) - 0.5;
    float dist = length(rel - back * tail * h) - r - rough * a.z * 0.8;

    // A smaller one next to it.
    vec2 spot = vec2(niri_edge_hash(vec2(b.x * 977.0, 3.1)), niri_edge_hash(vec2(b.x * 733.0, 8.3))) - 0.5;
    return min(dist, length(rel - spot * a.z * 5.5) - a.z * 0.26);
}

// Keeps the most opaque fleck so far, as (coverage, light).
vec2 max_fleck(vec2 best, vec4 a, vec4 b, float s, float d, float perimeter, vec2 normal) {
    vec2 rel;
    float dist = fleck(a, b, s, d, perimeter, rel);
    if (1.0 <= dist)
        return best;
    float cov = clamp(0.5 - dist * niri_scale, 0.0, 1.0) * smoothstep(0.0, 0.35, a.w);
    // Domed: lit on the side towards the light. The tangent of the outline goes clockwise.
    vec2 tangent = vec2(normal.y, -normal.x);
    vec2 dome = (tangent * -rel.x + normal * rel.y) / a.z;
    float light = clamp(dot(dome, LIGHT) * 0.5, -0.45, 0.45);
    return best.x < cov ? vec2(cov, light) : best;
}

// Premultiplied paint at window coordinates p: the music, painted along the window's outline.
vec4 paint_meter(vec2 p) {
    // The window's own painted edge lets this through; there is nothing to see further inside.
    float gap = 1.0;
    if (0.0 < min(min(p.x, p.y), min(win_size.x - p.x, win_size.y - p.y))) {
        gap = 1.0 - niri_rounding_alpha(p, win_size, win_radius);
        if (gap <= 0.0)
            return vec4(0.0);
        // The window is antialiased against what is below.
        gap = min(gap * 2.0, 1.0);
    }

    vec2 normal;
    float perimeter;
    vec2 at = outline(p, normal, perimeter);
    float cell = perimeter / STROKES;
    float index = floor(at.x / cell);

    // Front to back, to skip what is covered. Flecks are on top, and only fly outside.
    vec4 color = vec4(0.0);
    if (-1.0 < at.y) {
        vec2 spot = vec2(0.0);
        spot = max_fleck(spot, drop0a, drop0b, at.x, at.y, perimeter, normal);
        spot = max_fleck(spot, drop1a, drop1b, at.x, at.y, perimeter, normal);
        spot = max_fleck(spot, drop2a, drop2b, at.x, at.y, perimeter, normal);
        spot = max_fleck(spot, drop3a, drop3b, at.x, at.y, perimeter, normal);
        spot = max_fleck(spot, drop4a, drop4b, at.x, at.y, perimeter, normal);
        spot = max_fleck(spot, drop5a, drop5b, at.x, at.y, perimeter, normal);
        spot = max_fleck(spot, drop6a, drop6b, at.x, at.y, perimeter, normal);
        spot = max_fleck(spot, drop7a, drop7b, at.x, at.y, perimeter, normal);
        spot = max_fleck(spot, drop8a, drop8b, at.x, at.y, perimeter, normal);
        spot = max_fleck(spot, drop9a, drop9b, at.x, at.y, perimeter, normal);
        if (0.0 < spot.x) {
            vec4 paint = scale_color(0.72);
            paint.rgb = paint.rgb * (1.0 + spot.y * 1.6) + max(spot.y, 0.0) * 0.12;
            float a = spot.x * paint.a;
            color = vec4(paint.rgb * a, a);
        }
    }

    // Strokes reach into the neighboring stretches; every other one is laid on top.
    if (at.y < glow_width * 1.8 + 2.0) {
        bool on_top = 0.5 < mod(index, 2.0);
        if (on_top)
            color = lay_stroke(color, index, at.x, at.y, cell, normal);
        if (color.a < 0.99)
            color = lay_stroke(color, index + 1.0, at.x, at.y, cell, normal);
        if (color.a < 0.99)
            color = lay_stroke(color, index - 1.0, at.x, at.y, cell, normal);
        if (!on_top && color.a < 0.99)
            color = lay_stroke(color, index, at.x, at.y, cell, normal);
    }

    if (color.a <= 0.0)
        return vec4(0.0);
    return vec4(linear_to_srgb(min(color.rgb / color.a, 1.0)) * color.a, color.a) * gap;
}

void main() {
    vec2 p = (input_to_geo * vec3(niri_v_coords, 1.0)).xy;

    if (style < 0.5) {
        vec4 paint = paint_meter(p) * niri_alpha;
#if defined(DEBUG_FLAGS)
        if (niri_tint == 1.0)
            paint = vec4(0.0, 0.2, 0.0, 0.2) + paint * 0.8;
#endif
        gl_FragColor = paint;
        return;
    }

    vec2 arc = p.x < win_size.x * 0.5
        ? half_arc(p, abs(win_radius.w), abs(win_radius.x))
        : half_arc(vec2(win_size.x - p.x, p.y), abs(win_radius.z), abs(win_radius.y));
    float s = arc.x;
    float total = max(arc.y, 1.0);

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
