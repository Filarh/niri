#version 100

attribute vec2 pos;
attribute vec2 local;
// Pitch, heat and wetness.
attribute vec3 pigment;
// Thickness, seed, and how uneven the shape is.
attribute vec3 paint;

// Of the canvas that `pos` is on.
uniform vec2 size;

varying vec2 v_local;
varying vec3 v_pigment;
varying vec3 v_paint;

void main() {
    v_local = local;
    v_pigment = pigment;
    v_paint = paint;
    gl_Position = vec4(pos / size * 2.0 - 1.0, 0.0, 1.0);
}
