#version 100

// Average height of the paint in every cell of a coarse grid; lighter paint is thicker, as in
// clipped_surface.frag.

precision highp float;

varying vec2 v_coords;
uniform sampler2D tex;
// Size of a cell.
uniform vec2 texel;

void main() {
    float sum = 0.0;
    for (int y = 0; y < 4; y++) {
        for (int x = 0; x < 4; x++) {
            vec2 p = v_coords + (vec2(float(x), float(y)) - 1.5) * 0.25 * texel;
            sum += dot(texture2D(tex, p).rgb, vec3(0.299, 0.587, 0.114));
        }
    }
    gl_FragColor = vec4(vec3(sum / 16.0), 1.0);
}
