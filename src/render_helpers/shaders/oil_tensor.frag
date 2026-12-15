#version 100

// Structure tensor of the image, computed with Sobel derivatives summed over the RGB channels.
//
// Kyprianidis, Kang, Döllner: "Image and Video Abstraction by Anisotropic Kuwahara Filtering"
// (Pacific Graphics 2009), section 3.
//
// The result is stored in an 8-bit texture, so the components are encoded with a (signed) square
// root to keep precision for the small gradients that matter most for the orientation.

precision highp float;

varying vec2 v_coords;

uniform sampler2D tex;
// Size of one texel in texture coordinates.
uniform vec2 texel;

vec3 px(float x, float y) {
    return texture2D(tex, v_coords + vec2(x, y) * texel).rgb;
}

void main() {
    vec3 tl = px(-1.0, -1.0);
    vec3 t  = px( 0.0, -1.0);
    vec3 tr = px( 1.0, -1.0);
    vec3 l  = px(-1.0,  0.0);
    vec3 r  = px( 1.0,  0.0);
    vec3 bl = px(-1.0,  1.0);
    vec3 b  = px( 0.0,  1.0);
    vec3 br = px( 1.0,  1.0);

    // Normalized to [-1, 1] per channel.
    vec3 gx = (tr + 2.0 * r + br - tl - 2.0 * l - bl) * 0.25;
    vec3 gy = (bl + 2.0 * b + br - tl - 2.0 * t - tr) * 0.25;

    // E, G in [0, 1]; F in [-1, 1].
    vec3 efg = vec3(dot(gx, gx), dot(gy, gy), dot(gx, gy)) / 3.0;

    gl_FragColor = vec4(
        sqrt(efg.x),
        sqrt(efg.y),
        sign(efg.z) * sqrt(abs(efg.z)) * 0.5 + 0.5,
        1.0
    );
}
