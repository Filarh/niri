#version 100

// On the canvas.
attribute vec2 pos;

uniform vec2 size;
uniform float cell;

// In cells.
varying vec2 v_cell;

void main() {
    v_cell = pos / cell;
    gl_Position = vec4(pos / size * 2.0 - 1.0, 0.0, 1.0);
}
