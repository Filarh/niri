#version 100

// Box downsampling for the oil paint filter.
//
// The four bilinear taps sit a quarter of a destination pixel away from the center, so for a
// downsampling factor of 2 (and 4) they average exactly the source pixels covered by the
// destination pixel. With a zero offset, this is a plain bilinear copy (used for upsampling).

precision highp float;

varying vec2 v_coords;

uniform sampler2D tex;
uniform vec2 offset;

void main() {
    vec4 sum = texture2D(tex, v_coords + vec2(-offset.x, -offset.y));
    sum += texture2D(tex, v_coords + vec2( offset.x, -offset.y));
    sum += texture2D(tex, v_coords + vec2(-offset.x,  offset.y));
    sum += texture2D(tex, v_coords + vec2( offset.x,  offset.y));
    gl_FragColor = sum * 0.25;
}
