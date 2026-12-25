#version 100

// One blot of wet paint, to be summed up: rg is the pigment, b the wetness and a is 1, all times
// the thickness of what's still wet. So a blot that dries has less and less of a say in all of it,
// and ink.frag can still tell how thick it was.

precision highp float;

varying vec2 v_local;
varying vec3 v_pigment;
varying vec3 v_paint;

float niri_spread(vec2 around, float seed);

void main() {
    float r = length(v_local);

    // No lobe gets farther than this: 1.52 at most, see REACH in pool.rs. The corners are past it.
    if (r >= 1.07 + 0.45 * v_paint.z) {
        gl_FragColor = vec4(0.0);
        return;
    }
    vec2 around = v_local / max(r, 0.001);

    // Little drops are held round by their surface.
    float edge = 1.07 + 0.9 * (niri_spread(around, v_paint.y) - 0.5) * v_paint.z;

    // Flat in the middle, like a drop that spreads.
    float d = r / edge;
    float body = max(1.0 - d * d, 0.0);
    float thickness = v_paint.x * body * (2.0 - body) * v_pigment.z;

    gl_FragColor = vec4(v_pigment, 1.0) * thickness;
}
