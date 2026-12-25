#version 100

// One blot of wet paint, to be summed up: rgb is the color times the thickness, a is the thickness.

precision highp float;

varying vec2 v_local;
varying vec3 v_color;
varying vec3 v_paint;

float niri_noise(vec2 p);

void main() {
    float r = length(v_local);
    vec2 around = v_local / max(r, 0.001);

    // Paint runs out unevenly: a few lobes, and smaller fingers between them.
    float lobes = niri_noise(around * 1.3 + v_paint.y) * 0.65 + niri_noise(around * 3.1 + v_paint.y * 1.7) * 0.35;
    // Little drops are held round by their surface.
    float edge = 1.07 + 0.9 * (lobes - 0.5) * v_paint.z;

    // Flat in the middle, like a drop that spreads. The edge is at 1.52 at most: see REACH in
    // pool.rs.
    float d = r / edge;
    float body = max(1.0 - d * d, 0.0);
    float thickness = v_paint.x * body * (2.0 - body);

    gl_FragColor = vec4(v_color * thickness, thickness);
}
