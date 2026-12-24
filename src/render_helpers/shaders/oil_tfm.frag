#version 100

// Smooths the structure tensor with a Gaussian and derives the local orientation and anisotropy.
//
// Kyprianidis, Kang, Döllner: "Image and Video Abstraction by Anisotropic Kuwahara Filtering"
// (Pacific Graphics 2009), section 3.
//
// Output: rg = tangent direction (minor eigenvector) encoded to [0, 1], b = anisotropy in [0, 1],
// a = amount of detail, from the magnitude of the gradients.

precision highp float;

varying vec2 v_coords;

uniform sampler2D tex;
// Size of one texel in texture coordinates.
uniform vec2 texel;

vec3 decode(vec4 c) {
    float f = c.b * 2.0 - 1.0;
    return vec3(c.r * c.r, c.g * c.g, sign(f) * f * f);
}

void main() {
    // Wide Gaussian (sigma = 2.5 texels) so that the flow follows coherent curves. The 5×5 taps
    // sit 2 texels apart; with bilinear filtering they cover a 10×10 texel area.
    vec3 sum = vec3(0.0);
    float weight_sum = 0.0;
    for (int j = -2; j <= 2; j++) {
        for (int i = -2; i <= 2; i++) {
            vec2 d = vec2(float(i), float(j)) * 2.0;
            float w = exp(-dot(d, d) / 12.5);
            sum += w * decode(texture2D(tex, v_coords + d * texel));
            weight_sum += w;
        }
    }
    vec3 efg = sum / weight_sum;
    float e = efg.x;
    float g = efg.y;
    float f = efg.z;

    float d = sqrt((e - g) * (e - g) + 4.0 * f * f);
    float lambda1 = (e + g + d) * 0.5;
    float lambda2 = (e + g - d) * 0.5;

    vec2 t = vec2(lambda1 - e, -f);
    float len = length(t);
    t = len > 0.0 ? t / len : vec2(0.0, 1.0);

    float trace = lambda1 + lambda2;
    float anisotropy = trace > 0.0 ? (lambda1 - lambda2) / trace : 0.0;

    gl_FragColor = vec4(t * 0.5 + 0.5, anisotropy, clamp(sqrt(trace) * 3.0, 0.0, 1.0));
}
