#version 100

// Random lattice values for the oil paint brush texture, rendered once into a 256×256 texture
// that is then sampled with bilinear filtering and repeat wrapping as value noise.

precision highp float;

varying vec2 v_coords;

float hash(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

void main() {
    vec2 cell = floor(v_coords * 256.0);
    gl_FragColor = vec4(hash(cell), 0.0, 0.0, 1.0);
}
