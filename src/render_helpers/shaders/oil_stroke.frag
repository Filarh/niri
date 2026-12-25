#version 100

// Paint of one brush stroke: coverage and relief from the brush atlas, lit by the canvas light.

precision mediump float;

varying vec2 v_brush;
varying vec4 v_color;
varying vec2 v_tangent;

uniform sampler2D brushes;
// Strength of the relief.
uniform float brush;

vec4 niri_canvas_light(vec4 color, vec2 slope, float limit);

void main() {
    vec3 paint = texture2D(brushes, v_brush).rgb;
    vec2 slope = paint.gb * 2.0 - 1.0;
    // From across and along the stroke.
    slope = vec2(-v_tangent.y, v_tangent.x) * slope.x + v_tangent * slope.y;
    gl_FragColor = niri_canvas_light(v_color, slope * brush, 0.30) * paint.r;
}
