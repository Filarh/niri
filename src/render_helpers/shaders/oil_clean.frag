#version 100

// The downsampled picture without its text, so that it doesn't smear into strokes.

precision highp float;

varying vec2 v_coords;
uniform sampler2D light;
uniform sampler2D dark;
uniform sampler2D ink;
uniform vec2 texel;

const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

void main() {
    vec4 plain = texture2D(light, v_coords);
    float text = texture2D(ink, v_coords).a;
    if (abs(text - 0.5) < 0.02) {
        gl_FragColor = plain;
        return;
    }
    bool light_text = text > 0.5;
    text = smoothstep(0.0, 0.7, abs(text * 2.0 - 1.0));

    vec3 bg = plain.rgb;
    float best = 9.0;
    for (int y = -1; y <= 1; y++) {
        for (int x = -2; x <= 2; x++) {
            vec2 p = v_coords + vec2(float(x), float(y)) * texel;
            vec3 c = light_text ? texture2D(dark, p).rgb : texture2D(light, p).rgb;
            float l = dot(c, LUMA) * (light_text ? 1.0 : -1.0);
            if (l < best) { best = l; bg = c; }
        }
    }
    gl_FragColor = vec4(mix(plain.rgb, bg, text), plain.a);
}
