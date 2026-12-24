#version 100

// Underpainting: the downsampled source, slightly darkened, shows in the gaps between strokes.

precision mediump float;

varying vec2 v_coords;
uniform sampler2D tex;

void main() {
    vec4 c = texture2D(tex, v_coords);
    gl_FragColor = vec4(c.rgb * 0.9, c.a);
}
