#version 100

// Text comes in lines and on a plain background, unlike the outlines and the grain of a picture:
// keeps it only where there is more of it around, with some empty space in between.
//
// Same encoding as the ink.

precision highp float;

varying vec2 v_coords;
uniform sampler2D light;
uniform sampler2D dark;
uniform sampler2D ink;
uniform vec2 texel;

void main() {
    float text = 0.0, sum = 0.0, plain = 0.0;
    vec4 color = vec4(0.0);
    for (int y = -1; y <= 1; y++) {
        for (int x = -3; x <= 3; x++) {
            vec2 p = v_coords + vec2(float(x), float(y)) * 2.0 * texel;
            vec4 i = texture2D(ink, p);
            float a = i.a * 2.0 - 1.0;
            text += abs(a);
            sum += a;
            // The nearest marks give the color.
            color += vec4(i.rgb, 1.0) * (abs(a) + 0.001) / (1.0 + 4.0 * float(x * x + y * y));
            vec3 range = texture2D(light, p).rgb - texture2D(dark, p).rgb;
            plain += step(dot(range, vec3(1.0)), 0.045);
        }
    }
    text = smoothstep(0.08, 0.20, text / 21.0) * smoothstep(0.05, 0.14, plain / 21.0);
    gl_FragColor = vec4(color.rgb / color.a, 0.5 + (sum > 0.0 ? 0.5 : -0.5) * text);
}
