#version 100

// Tiles over the picture, left out where there is no text, so that text is all that costs.

precision highp float;

// Index of the tile, position along it in [-1, 1], side of it (-1 or 1): same as for the strokes.
attribute vec3 vert;

uniform sampler2D ink;
uniform vec2 grid;
uniform float first;
uniform vec2 size;

varying vec2 v_coords;
varying float v_keep;

// Which words are worth sketching: some patches of the painting, mostly around its center.
float niri_noise(vec2 p);

float keep(vec2 p) {
    float n = niri_noise(p / vec2(150.0, 58.0));
    vec2 c = p / size * 2.0 - 1.0;
    float center = 1.0 - smoothstep(0.15, 1.1, dot(c, c));
    return smoothstep(0.38, 0.85, n * 0.75 + center * 0.35);
}

void main() {
    float cell = vert.x + first;
    vec2 id = vec2(mod(cell, grid.x), floor(cell / grid.x));
    float text = 0.0;
    for (int y = 0; y <= 2; y++) {
        for (int x = 0; x <= 4; x++) {
            vec2 p = (id + vec2(float(x) / 4.0, float(y) / 2.0)) / grid;
            text = max(text, abs(texture2DLod(ink, p, 0.0).a - 0.5) * keep(p * size));
        }
    }
    v_coords = (id + vert.yz * 0.5 + 0.5) / grid;
    v_keep = keep(v_coords * size);
    gl_Position = text < 0.02 || cell >= grid.x * grid.y ? vec4(2.0, 2.0, 2.0, 1.0)
                                                         : vec4(v_coords * 2.0 - 1.0, 0.0, 1.0);
}
