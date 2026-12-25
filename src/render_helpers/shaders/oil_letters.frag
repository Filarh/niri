#version 100

// Sketches some of the text of the picture back over the strokes, with a dry brush.

precision highp float;

varying vec2 v_coords;
// How much of the text to sketch here.
varying float v_keep;
uniform sampler2D tex;
uniform sampler2D clean;
uniform sampler2D ink;
uniform sampler2D brushes;
uniform vec2 size;
uniform float amount;

vec4 niri_shade(vec4 color, float light);

vec3 bg, dir;

// How much of a mark there is at a point.
float mark(vec2 p) {
    return dot(texture2D(tex, p / size).rgb - bg, dir);
}

void main() {
    vec2 p = v_coords * size;
    vec4 color = texture2D(ink, v_coords);
    float text = smoothstep(0.05, 0.5, abs(color.a * 2.0 - 1.0));

    // The hand isn't steady, and the brush is pressed harder in some places.
    vec4 w = sin(p.yxxy * vec4(0.31, 0.27, 0.113, 0.171) + p.xyyx * vec4(0.083, 0.119, 0.071, 0.047));
    p += w.xy * 1.1;
    float lift = 0.5 + 0.25 * (w.z + w.w);
    vec2 drag = vec2(-0.90, 0.44);
    // Bristles run along the drag.
    vec2 q = vec2(dot(p, drag), dot(p, vec2(0.44, 0.90)));
    vec3 paint = texture2D(brushes, vec2(0.25 + 0.5 * fract(q.x * 0.013), fract(q.y * 0.052))).rgb;

    // Most of a tile is between the letters. That lookup needs the pixels next to this one, too.
    if (text <= 0.0 || v_keep <= 0.0) {
        gl_FragColor = vec4(0.0);
        return;
    }

    bg = texture2D(clean, v_coords).rgb;
    dir = color.rgb - bg;
    dir /= max(dot(dir, dir), 0.02);

    // The brush drags paint along: the farther, the more it has lifted.
    float near = max(mark(p), mark(p + drag * 1.2));
    float far = max(0.85 * mark(p + drag * 3.0), 0.7 * lift * mark(p + drag * 5.5));
    float m = max(near, far);

    // Bristles catch the light like the other strokes do.
    m = smoothstep(0.10 + 0.55 * (1.0 - paint.r) * (0.4 + lift), 0.8, m);
    // The sketch doesn't end at a line: it runs out of paint, bristle by bristle.
    m *= smoothstep(0.0, 0.35, v_keep - 0.6 * (1.0 - paint.r) - 0.15 * (1.0 - lift));
    float light = clamp((paint.g - 0.5) * 0.9 + (near - far) * 0.12, -0.25, 0.25);

    // Where it presses less, more of the color underneath mixes in.
    vec4 paint_color = niri_shade(vec4(mix(bg, color.rgb, 0.72 + 0.28 * lift), 1.0), light);
    float a = clamp(m, 0.0, 1.0) * text * amount;
    gl_FragColor = paint_color * a;
}
