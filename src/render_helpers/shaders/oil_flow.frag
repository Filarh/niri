#version 100

// Flow-aligned smoothing of the Kuwahara output, for longer strokes.
//
// Line integral convolution (Cabral, Leedom: "Imaging Vector Fields Using Line Integral
// Convolution", SIGGRAPH 1993) of the filtered colors along streamlines of the smoothed structure
// tensor's tangent field, with a Gaussian weight, as in flow-based image abstraction (Kang, Lee,
// Chui: "Flow-Based Image Abstraction", IEEE TVCG 2009). The streamline is followed in small
// steps with bilinear sampling, so the smoothing is dense and doesn't alias into regular patterns
// like a sparse, stretched kernel would.

precision highp float;

// Upper bound for the number of steps on each side of the streamline.
#define MAX_STEPS 16

varying vec2 v_coords;

uniform sampler2D tex;
uniform sampler2D tfm;
// Size of one texel in texture coordinates.
uniform vec2 texel;
// Half-length of the streamline in texels, at most MAX_STEPS.
uniform float radius;

vec2 tangent(vec2 p, vec2 prev) {
    vec2 t = texture2D(tfm, p).xy * 2.0 - 1.0;
    float len = length(t);
    t = len > 1e-3 ? t / len : prev;
    // The tangent field has no sign; keep following the same way.
    return dot(t, prev) < 0.0 ? -t : t;
}

void main() {
    vec4 center = texture2D(tex, v_coords);

    vec3 tf = texture2D(tfm, v_coords).xyz;
    vec2 t0 = tf.xy * 2.0 - 1.0;
    float len = length(t0);
    t0 = len > 1e-3 ? t0 / len : vec2(1.0, 0.0);
    // Only smear where there is a clear flow; elsewhere the streamline wanders.
    float coherence = smoothstep(0.05, 0.4, tf.z);

    float sigma = radius * 0.5;
    float inv_two_sigma2 = 1.0 / (2.0 * sigma * sigma);

    vec4 sum = center;
    float weight_sum = 1.0;
    for (int side = 0; side < 2; side++) {
        vec2 t = side == 0 ? t0 : -t0;
        vec2 p = v_coords;
        for (int i = 1; i <= MAX_STEPS; i++) {
            float fi = float(i);
            if (fi > radius)
                break;
            // Midpoint step, to follow curved streamlines.
            t = tangent(p + 0.5 * t * texel, t);
            p += t * texel;
            float w = exp(-fi * fi * inv_two_sigma2);
            sum += texture2D(tex, p) * w;
            weight_sum += w;
        }
    }

    gl_FragColor = mix(center, sum / weight_sum, coherence);
}
