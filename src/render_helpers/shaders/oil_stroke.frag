#version 100

// Paint of one brush stroke: coverage and relief from the brush atlas, lit from the top left.

precision mediump float;

varying vec2 v_brush;
varying vec4 v_color;
varying vec2 v_tangent;

uniform sampler2D brushes;
// Strength of the relief.
uniform float brush;

void main() {
    vec3 paint = texture2D(brushes, v_brush).rgb;
    vec2 slope = paint.gb * 2.0 - 1.0;
    // Slope across and along the stroke, to the light at (-0.7, -0.7).
    vec2 normal = vec2(-v_tangent.y, v_tangent.x);
    float light = dot(normal, vec2(-0.7)) * slope.x + dot(v_tangent, vec2(-0.7)) * slope.y;
    light = clamp(-light * brush, -0.30, 0.30);
    vec3 rgb = v_color.rgb * (1.0 + light) + max(light, 0.0) * 0.06 * v_color.a;
    gl_FragColor = vec4(min(rgb, vec3(v_color.a)), v_color.a) * paint.r;
}
