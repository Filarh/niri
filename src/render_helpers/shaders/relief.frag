// Light on the relief of paint: the one place that knows how anything painted is lit.
//
// `slope` is how much the paint rises, to the right and downwards.

// Where the light of the canvas comes from: the top left.
const vec2 NIRI_CANVAS_LIGHT = vec2(-0.7, -0.7);

// Makes a premultiplied color lighter or darker, with a bit of gloss.
vec4 niri_shade(vec4 color, float light) {
    vec3 rgb = color.rgb * (1.0 + light) + max(light, 0.0) * 0.06 * color.a;
    return vec4(clamp(rgb, 0.0, color.a), color.a);
}

// Lights a premultiplied color with the light of the canvas, by at most `limit`.
vec4 niri_canvas_light(vec4 color, vec2 slope, float limit) {
    return niri_shade(color, clamp(-dot(slope, NIRI_CANVAS_LIGHT), -limit, limit));
}

// The pointer casts light at a low angle.

// Position in the framebuffer, reach in pixels (0 for no light), and strength.
uniform vec4 niri_light;
uniform vec3 niri_light_color;
// How steep the relief is, and how much a translucent glaze lets through where it's lit.
uniform vec2 niri_light_material;

// Squared roughness of the varnish.
const float NIRI_VARNISH = 0.10;

float niri_noise(vec2 p);
float niri_paint_height(vec3 rgb);
float niri_spread(vec2 around, float seed);

// Falls off smoothly to 0 at the reach of the light at most. It isn't a disc: it spreads like paint
// does, and its shape changes as it wanders over the canvas.
float niri_light_falloff() {
    if (niri_light.z <= 0.0)
        return 0.0;
    vec2 d = (niri_light.xy - gl_FragCoord.xy) / niri_light.z;
    float r = length(d);
    if (r >= 1.0)
        return 0.0;
    float reach = 0.6 + 0.4 * smoothstep(0.15, 0.85, niri_spread(d / max(r, 0.001), dot(niri_light.xy, vec2(0.0031, 0.0023))));
    // Wisps at its edge, that stay where they are on the canvas.
    r /= reach * (1.0 - 0.2 * niri_noise(gl_FragCoord.xy / 38.0));
    float t = max(1.0 - r * r, 0.0);
    return t * t;
}

// GGX distribution, normalized to 1 at the peak.
float niri_varnish(float nh) {
    float d = nh * nh * (NIRI_VARNISH * NIRI_VARNISH - 1.0) + 1.0;
    float v = NIRI_VARNISH * NIRI_VARNISH / d;
    return v * v;
}

// What the light does to paint: the gloss to add, and by how much to multiply its color. `slope` is
// how much the paint rises per pixel of the framebuffer.
//
// Only what differs from a flat surface is added, so there's no visible disc of light.
vec4 niri_light_on(vec2 slope, float falloff) {
    float lit = falloff * niri_light.w;

    slope *= niri_light_material.x;
    slope /= 1.0 + length(slope);

    vec3 to_light = normalize(vec3(niri_light.xy - gl_FragCoord.xy, niri_light.z * 0.23));
    vec3 normal = normalize(vec3(-slope, 1.0));
    vec3 middle = normalize(to_light + vec3(0.0, 0.0, 1.0));

    float diffuse = dot(normal, to_light) - to_light.z;
    float gloss = max(niri_varnish(max(dot(normal, middle), 0.0)) - niri_varnish(middle.z), 0.0);

    return vec4(niri_light_color * (0.34 * gloss * lit), 1.0 + 0.9 * diffuse * lit);
}

// Lights a premultiplied color; see `niri_light_on()`.
vec4 niri_light_paint(vec4 color, vec2 slope, float falloff) {
    // Light through the glaze first: what's painted below shows better there.
    // A light glaze lets less through, or the light would look like a shadow on it.
    if (color.a < 0.98) {
        float dark = clamp(color.a - niri_paint_height(color.rgb), 0.0, 1.0);
        color *= 1.0 - niri_light_material.y * dark * min(falloff * niri_light.w, 1.0);
    }

    vec4 on = niri_light_on(slope, falloff);
    vec3 rgb = color.rgb * on.a + on.rgb * color.a;
    return vec4(clamp(rgb, 0.0, color.a), color.a);
}
