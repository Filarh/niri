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
uniform float width;
uniform float level;
uniform float peak;
uniform vec4 color_low;
uniform vec4 color_high;
uniform vec4 color_peak;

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
    float to_high = smoothstep(0.0, 0.6, t);
    float to_peak = smoothstep(0.6, 0.95, t);
    vec3 rgb = mix(srgb_to_linear(color_low.rgb), srgb_to_linear(color_high.rgb), to_high);
    rgb = mix(rgb, srgb_to_linear(color_peak.rgb), to_peak);
    float a = mix(mix(color_low.a, color_high.a, to_high), color_peak.a, to_peak);
    return vec4(rgb, a);
}

// Coverage across the meter: a solid core hugging the window, thicker at higher levels, with a
// soft glow outside it that fades out at the full width.
float profile(float d, float lvl) {
    float core = width * mix(0.45, 0.8, lvl);
    float core_alpha = clamp((core - d) * niri_scale + 0.5, 0.0, 1.0);

    float g = clamp((d - core) / max(width - core, 1.0 / niri_scale), 0.0, 1.0);
    float glow = (1.0 - g) * (1.0 - g) * mix(0.25, 0.6, lvl);

    // Start slightly under the window so that no gap shows along its anti-aliased edge.
    float inner = clamp(d * niri_scale + 1.0, 0.0, 1.0);
    float outer = clamp((width - d) * niri_scale + 0.5, 0.0, 1.0);
    return max(core_alpha, glow) * inner * outer;
}

void main() {
    vec2 p = (input_to_geo * vec3(niri_v_coords, 1.0)).xy;

    vec2 arc = p.x < win_size.x * 0.5
        ? half_arc(p, win_radius.w, win_radius.x)
        : half_arc(vec2(win_size.x - p.x, p.y), win_radius.z, win_radius.y);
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
