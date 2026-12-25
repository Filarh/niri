#version 100

// Smooths out the cells of wet paint, so that neither its edge nor its relief show them: rg is the
// pigment and b the wetness, both times the thickness, which is a.

precision highp float;

varying vec2 v_cell;

uniform sampler2D cells;
// Number of cells.
uniform vec2 grid;

void main() {
    // A cubic B-spline: 16 cells, two by two.
    vec2 p = v_cell - 0.5;
    vec2 f = fract(p);
    p -= f;
    vec2 g = 1.0 - f;
    vec2 w0 = g * g * g / 6.0;
    vec2 w1 = 2.0 / 3.0 - 0.5 * f * f * (2.0 - f);
    vec2 w3 = f * f * f / 6.0;
    vec2 w2 = 1.0 - w0 - w1 - w3;
    vec2 near = w0 + w1;
    vec2 far = w2 + w3;
    vec2 a = (p - 0.5 + w1 / near) / grid;
    vec2 b = (p + 1.5 + w3 / far) / grid;

    gl_FragColor = (texture2D(cells, a) * near.x + texture2D(cells, vec2(b.x, a.y)) * far.x) * near.y
        + (texture2D(cells, vec2(a.x, b.y)) * near.x + texture2D(cells, b) * far.x) * far.y;
}
