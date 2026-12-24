#version 100

// One brush stroke per grid cell, bent along the flow of the picture.
//
// Hertzmann: "Painterly Rendering with Curved Brush Strokes of Multiple Sizes" (SIGGRAPH 1998): the
// stroke takes the color under its center, follows the normal of the gradient, and stops where the
// picture stops looking like that color. Placement and tracing run in the vertex shader, so the
// cost per pixel is one lookup into the brush atlas.

precision highp float;

// Index of the stroke, position along it in [-1, 1], side of it (-1 or 1).
attribute vec3 vert;

// Downsampled source.
uniform sampler2D tex;
// Tangent, anisotropy and detail.
uniform sampler2D tfm;
// Size of the painting in pixels.
uniform vec2 size;
// Columns and rows of the grid.
uniform vec2 grid;
// Coprime with the number of cells: visits them in a scattered order, so strokes overlap randomly.
uniform float stride;
// Index of the first stroke in this batch.
uniform float first;
// Half-length and half-width of a stroke in pixels.
uniform vec2 brush_size;
// Direction for strokes where there is no clear flow.
uniform vec2 long_axis;
// Detail below which the stroke is left out.
uniform float min_detail;
uniform float seed;

varying vec2 v_brush;
varying vec4 v_color;
varying vec2 v_tangent;

float hash(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

vec2 flow(vec2 p, vec2 prev) {
    vec3 tf = texture2DLod(tfm, p / size, 0.0).xyz;
    vec2 t = tf.xy * 2.0 - 1.0;
    if (dot(t, prev) < 0.0)
        t = -t;
    return normalize(mix(prev, t, smoothstep(0.1, 0.45, tf.z)) + vec2(1e-5));
}

void main() {
    float cell = mod((vert.x + first) * stride, grid.x * grid.y);
    vec2 id = vec2(mod(cell, grid.x), floor(cell / grid.x));
    vec2 rnd = vec2(hash(id + seed), hash(id.yx + seed + 71.0));
    float rnd2 = hash(id + seed + 137.0);

    vec2 center = (id + 0.5 + (rnd - 0.5) * 0.9) / grid * size;
    vec2 uv = center / size;
    vec4 color = texture2DLod(tex, uv, 0.0);
    float detail = texture2DLod(tfm, uv, 0.0).a;

    // Without a clear flow, strokes wander a little around the long axis.
    float wander = (rnd2 - 0.5) * 0.7;
    vec2 rest = vec2(long_axis.x * cos(wander) - long_axis.y * sin(wander),
                     long_axis.x * sin(wander) + long_axis.y * cos(wander));
    vec2 t = flow(center, rest);
    if (rnd.x > 0.5)
        t = -t;

    // Trace the stroke from its center in up to four steps.
    vec2 p = center;
    float dir = vert.y < 0.0 ? -1.0 : 1.0;
    float remaining = abs(vert.y) * brush_size.x * (0.7 + 0.6 * rnd.y);
    float step_len = brush_size.x * 1.3 / 4.0;
    float go = 1.0;
    vec2 dirt = t * dir;
    for (int i = 0; i < 4; i++) {
        float l = min(remaining, step_len);
        dirt = flow(p + dirt * l * 0.5, dirt);
        vec2 next = p + dirt * l;
        vec3 d = texture2DLod(tex, next / size, 0.0).rgb - color.rgb;
        go *= 1.0 - smoothstep(0.02, 0.08, dot(d, d));
        p += dirt * l * max(go, 0.12);
        remaining -= l;
    }
    t = dirt * dir;

    float width = brush_size.y * (0.75 + 0.5 * rnd2);
    p += vec2(-t.y, t.x) * vert.z * width;

    // Every load of paint is mixed slightly differently.
    float mixed = 1.0 + (rnd.y - 0.5) * 0.14;
    v_color = vec4(min(color.rgb * mixed + (rnd2 - 0.5) * 0.012 * color.a, vec3(color.a)), color.a);
    v_brush = vec2(vert.y * 0.5 + 0.5, (floor(rnd2 * 3.999) + vert.z * 0.5 + 0.5) / 4.0);
    v_tangent = t;

    gl_Position = detail < min_detail ? vec4(2.0, 2.0, 2.0, 1.0)
                                      : vec4(p / size * 2.0 - 1.0, 0.0, 1.0);
}
