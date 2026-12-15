#version 100

// Anisotropic Kuwahara filter with polynomial sector weights, followed by brush stroke texture.
//
// Kyprianidis, Kang, Döllner: "Image and Video Abstraction by Anisotropic Kuwahara Filtering"
// (Pacific Graphics 2009); Kyprianidis, Semmo, Kang, Döllner: "Anisotropic Kuwahara Filtering
// with Polynomial Weighting Functions" (EG UK TPCG 2010).
//
// The filter kernel is an ellipse aligned with the local tangent direction, stretched according
// to the local anisotropy. It is mapped to the unit disk and split into 8 overlapping sectors
// whose weights are polynomials that approximate the sector shapes. The output is the weighted
// average of the sector means, where sectors with a low variance get a much higher weight. This
// turns regions into flat, elongated patches with crisp edges.
//
// The pass runs at full resolution so that the patch edges stay sharp; to keep it cheap, the
// kernel samples the source every `sample_step` pixels.
//
// On top of that, a brush texture is added: value noise integrated along the local stroke
// direction (a short line integral convolution) gives bristle streaks, and its derivative along
// a fixed light direction gives a slight impasto relief.

precision highp float;

// Upper bound for the half-extent of the kernel ellipse in samples: twice the maximum radius.
#define MAX_EXTENT 16

varying vec2 v_coords;

uniform sampler2D tex;
uniform sampler2D tfm;
// Size of one source pixel in texture coordinates.
uniform vec2 texel;
// Kernel radius in samples, at most MAX_EXTENT / 2.
uniform float radius;
// Distance between kernel samples in source pixels.
uniform float sample_step;
// Exponent controlling how strongly the low-variance sectors win.
uniform float sharpness;
// Strength of the brush stroke texture.
uniform float brush;

// Tuning parameter for the eccentricity of the ellipse.
const float ALPHA = 1.0;
// cos(pi / 8) and sin^2(pi / 8).
const float COS_PI_8 = 0.9238795;
const float SIN2_PI_8 = 0.1464466;
const float SQRT_HALF = 0.7071068;

float hash(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

float value_noise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash(i);
    float b = hash(i + vec2(1.0, 0.0));
    float c = hash(i + vec2(0.0, 1.0));
    float d = hash(i + vec2(1.0, 1.0));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Bristle height: noise averaged along the stroke direction t, in [0, 1].
float bristles(vec2 p, vec2 t) {
    float sum = 0.0;
    for (int k = -4; k <= 4; k++)
        sum += value_noise(p + t * float(k) * 1.5);
    // Averaging reduces the contrast, bring it back up.
    return clamp((sum / 9.0 - 0.5) * 3.0 + 0.5, 0.0, 1.0);
}

void main() {
    vec4 tf = texture2D(tfm, v_coords);
    vec2 t = tf.xy * 2.0 - 1.0;
    float len = length(t);
    t = len > 0.0 ? t / len : vec2(0.0, 1.0);
    float anisotropy = tf.z;

    float a = radius * clamp((ALPHA + anisotropy) / ALPHA, 0.1, 2.0);
    float b = radius * clamp(ALPHA / (ALPHA + anisotropy), 0.1, 2.0);

    // Half-extents of the bounding box of the rotated ellipse.
    int max_x = int(min(sqrt(a * a * t.x * t.x + b * b * t.y * t.y), float(MAX_EXTENT)));
    int max_y = int(min(sqrt(a * a * t.y * t.y + b * b * t.x * t.x), float(MAX_EXTENT)));

    // Overlap of the sectors at the center, and the matching parabola steepness so that the
    // zero set of a sector weight passes through the sector boundary on the unit circle.
    float zeta = 1.0 / radius;
    float eta = (zeta + COS_PI_8) / SIN2_PI_8;

    vec4 m[8];
    vec3 s[8];
    for (int k = 0; k < 8; k++) {
        m[k] = vec4(0.0);
        s[k] = vec3(0.0);
    }

    vec2 step_uv = texel * sample_step;

    for (int jj = 0; jj <= 2 * MAX_EXTENT; jj++) {
        if (jj > 2 * max_y)
            break;
        float y = float(jj - max_y);

        for (int ii = 0; ii <= 2 * MAX_EXTENT; ii++) {
            if (ii > 2 * max_x)
                break;
            float x = float(ii - max_x);

            // Map the offset into the unit disk: rotate into the ellipse frame and scale.
            vec2 d = vec2(x, y);
            vec2 v = vec2(dot(t, d) / a, dot(vec2(-t.y, t.x), d) / b);
            float r2 = dot(v, v);
            if (r2 > 1.0)
                continue;

            vec3 c = texture2D(tex, v_coords + d * step_uv).rgb;

            float w[8];
            float z;
            float vxx = zeta - eta * v.x * v.x;
            float vyy = zeta - eta * v.y * v.y;
            z = max(0.0,  v.y + vxx); w[0] = z * z;
            z = max(0.0, -v.x + vyy); w[2] = z * z;
            z = max(0.0, -v.y + vxx); w[4] = z * z;
            z = max(0.0,  v.x + vyy); w[6] = z * z;

            // The odd sectors are the even ones rotated by 45 degrees.
            vec2 u = SQRT_HALF * vec2(v.x - v.y, v.x + v.y);
            vxx = zeta - eta * u.x * u.x;
            vyy = zeta - eta * u.y * u.y;
            z = max(0.0,  u.y + vxx); w[1] = z * z;
            z = max(0.0, -u.x + vyy); w[3] = z * z;
            z = max(0.0, -u.y + vxx); w[5] = z * z;
            z = max(0.0,  u.x + vyy); w[7] = z * z;

            float sum = 0.0;
            for (int k = 0; k < 8; k++)
                sum += w[k];

            // Gaussian falloff towards the ellipse boundary.
            float g = exp(-2.0 * r2) / max(sum, 1e-6);
            for (int k = 0; k < 8; k++) {
                float wk = w[k] * g;
                m[k] += vec4(c * wk, wk);
                s[k] += c * c * wk;
            }
        }
    }

    vec3 color = vec3(0.0);
    float weight_sum = 0.0;
    vec3 best = vec3(0.0);
    float best_sigma = 1e30;
    for (int k = 0; k < 8; k++) {
        if (m[k].w <= 0.0)
            continue;

        vec3 mean = m[k].rgb / m[k].w;
        vec3 variance = abs(s[k] / m[k].w - mean * mean);
        // Standard deviation in 8-bit units.
        float sigma = 255.0 * sqrt(variance.r + variance.g + variance.b);

        float w = 1.0 / (1.0 + pow(max(sigma, 1e-3), sharpness));
        color += mean * w;
        weight_sum += w;

        if (sigma < best_sigma) {
            best_sigma = sigma;
            best = mean;
        }
    }

    // When all weights underflow, fall back to the most uniform sector.
    color = weight_sum > 1e-30 ? color / weight_sum : best;

    // The textures are premultiplied; keep the source alpha.
    float alpha = texture2D(tex, v_coords).a;

    if (brush > 0.0) {
        // Pixel position, scaled so that bristles are about 1.5 pixels wide.
        vec2 p = v_coords / texel / 1.5;
        vec2 light = vec2(-SQRT_HALF, -SQRT_HALF);

        float h = bristles(p, t);
        float h_lit = bristles(p + light, t);
        float h_shadow = bristles(p - light, t);

        // Bristle streaks modulate the paint thickness, the relief catches the light.
        float streak = (h - 0.5) * 0.16;
        float relief = (h_lit - h_shadow) * 0.12;
        color = color * (1.0 + brush * streak) + brush * relief * alpha;
    }

    gl_FragColor = vec4(clamp(color, vec3(0.0), vec3(alpha)), alpha);
}
