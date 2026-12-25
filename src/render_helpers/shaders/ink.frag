#extension GL_OES_standard_derivatives : enable

precision highp float;

#if defined(DEBUG_FLAGS)
uniform float niri_tint;
#endif

uniform float niri_alpha;
uniform float niri_scale;
uniform vec2 niri_size;
varying vec2 niri_v_coords;

// The paint: color times thickness, and thickness.
uniform sampler2D ink;
uniform vec2 canvas_size;
// One texel of it, relative to its size.
uniform vec2 texel;
// Thickness below which it doesn't cover the canvas.
uniform float thin;
// How far paint creeps along the grain of the canvas at most.
uniform float creep;

float niri_noise(vec2 p);
vec4 niri_canvas_light(vec4 color, vec2 slope, float limit);
float niri_light_falloff();
vec4 niri_light_paint(vec4 color, vec2 slope, float falloff);

void main() {
    vec2 p = niri_v_coords * canvas_size;

    // One pixel of the framebuffer on the canvas; the two can be turned differently.
    mat2 pixel = mat2(dFdx(p), dFdy(p));

    gl_FragColor = vec4(0.0);

    // The canvas isn't smooth: paint creeps along its grain.
    vec2 broad = vec2(niri_noise(p / 34.0), niri_noise(p / 34.0 + 71.0)) - 0.5;
    vec2 grain = vec2(niri_noise(p / 9.0 + 13.0), niri_noise(p / 9.0 + 37.0)) - 0.5;
    // The factors add up to the 2 that turn half a unit of noise into all of `creep`.
    vec2 uv = (p + (broad * 1.64 + grain * 0.36) * creep) / canvas_size;

    vec4 paint = texture2D(ink, uv);
    float h = paint.a;
    // Most of the canvas has no paint.
    if (h <= 0.0)
        return;
    float right = texture2D(ink, uv + vec2(texel.x, 0.0)).a;
    float below = texture2D(ink, uv + vec2(0.0, texel.y)).a;
    vec2 slope = vec2(right - h, below - h);

    // Sharp edges at any thickness: how far it is to the edge in pixels, from how steep it is there.
    float steep = max(length(slope) * 0.5 / niri_scale, 0.004);
    float cover = clamp((h - thin) / steep + 0.5, 0.0, 1.0);
    if (cover <= 0.0)
        return;

    // Pigment is carried to the edge of a puddle, and what's left in the middle lets the canvas
    // through as it thins out.
    float body = smoothstep(thin, 1.1, h);
    float rim = 1.0 - smoothstep(0.0, 0.16, h - thin);
    float bristle = niri_noise(vec2(p.x * 0.8 + p.y * 0.35, p.y * 0.12 - p.x * 0.05));
    float alpha = clamp(mix(0.42, 0.96, body) + rim * 0.32 - bristle * 0.12 * (1.0 - body), 0.0, 1.0);
    vec3 rgb = paint.rgb / max(h, 0.001);
    rgb *= 1.0 - 0.30 * rim - 0.12 * (bristle - 0.5);
    vec4 color = vec4(min(rgb, 1.0) * alpha, alpha);

    // Wet paint levels out where it's thick and bulges at the edge. It's lit like all other paint.
    vec2 bulge = slope * (1.0 / ((1.0 + h) * (1.0 + h)) + 1.2 * rim);
    color = niri_canvas_light(color, bulge * 4.0, 0.30);
    float light = niri_light_falloff();
    if (light > 0.0)
        color = niri_light_paint(color, bulge * pixel, light);

    color *= cover * niri_alpha;

#if defined(DEBUG_FLAGS)
    if (niri_tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
