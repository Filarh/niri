#version 100

// Finds text: thin marks of one color that cover the lesser part of an even background.
//
// rgb: color of the marks; a: 0.5 for no text, down to 0 for dark text, up to 1 for light text.

precision highp float;

varying vec2 v_coords;
uniform sampler2D light;
uniform sampler2D dark;
uniform vec2 texel;

const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

void main() {
    vec3 hi = vec3(0.0), lo = vec3(1.0);
    float hi_l = -1.0, lo_l = 2.0, mean = 0.0;
    // Range of the lightest and of the darkest pixels: the background is the one that is even.
    float hi_min = 2.0, lo_max = -1.0;
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            vec2 p = v_coords + vec2(float(x) * 1.5, float(y)) * texel;
            vec3 h = texture2D(light, p).rgb;
            vec4 d = texture2D(dark, p);
            float l = dot(h, LUMA);
            if (l > hi_l) { hi_l = l; hi = h; }
            hi_min = min(hi_min, l);
            l = dot(d.rgb, LUMA);
            if (l < lo_l) { lo_l = l; lo = d.rgb; }
            lo_max = max(lo_max, l);
            mean += d.a / 9.0;
        }
    }
    float contrast = hi_l - lo_l;
    float cover = (mean - lo_l) / max(contrast, 0.001);
    bool light_text = cover < 0.5;
    if (!light_text)
        cover = 1.0 - cover;
    // Some of the background shows in every cell under text.
    float uneven = (light_text ? lo_max - lo_l : hi_l - hi_min) / max(contrast, 0.001);
    float text = smoothstep(0.14, 0.30, contrast)
        * smoothstep(0.015, 0.05, cover) * (1.0 - smoothstep(0.46, 0.5, cover))
        * (1.0 - smoothstep(0.6, 0.95, uneven));
    gl_FragColor = vec4(light_text ? hi : lo, 0.5 + (light_text ? 0.5 : -0.5) * text);
}
