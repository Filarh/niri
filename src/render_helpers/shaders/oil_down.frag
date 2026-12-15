#version 100

// Downsampling for the oil paint filter.
//
// The four bilinear taps sit a quarter of a destination pixel away from the center, so for a
// downsampling factor of 2 (and 4) they cover exactly the source pixels under the destination
// pixel. Out of the four taps, the lightest one is kept: this drops thin dark lines (outlines,
// text) that a painter wouldn't render as individual strokes, and that the Kuwahara filter would
// otherwise preserve.

precision highp float;

varying vec2 v_coords;

uniform sampler2D tex;
uniform vec2 offset;

const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

vec4 lighter(vec4 a, vec4 b) {
    return dot(a.rgb, LUMA) >= dot(b.rgb, LUMA) ? a : b;
}

void main() {
    vec4 a = texture2D(tex, v_coords + vec2(-offset.x, -offset.y));
    vec4 b = texture2D(tex, v_coords + vec2( offset.x, -offset.y));
    vec4 c = texture2D(tex, v_coords + vec2(-offset.x,  offset.y));
    vec4 d = texture2D(tex, v_coords + vec2( offset.x,  offset.y));
    gl_FragColor = lighter(lighter(a, b), lighter(c, d));
}
