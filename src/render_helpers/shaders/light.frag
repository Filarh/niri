// Light that the pointer casts at a low angle, bringing out the relief of the paint.

// Position in the framebuffer, reach in pixels (0 for no light), and strength.
uniform vec4 niri_light;
uniform vec3 niri_light_color;
// How steep the relief is, and how much a translucent glaze lets through where it's lit.
uniform vec2 niri_light_material;

// Squared roughness of the varnish.
const float NIRI_VARNISH = 0.10;

// Falls off smoothly to 0 at the reach of the light.
float niri_light_falloff() {
    if (niri_light.z <= 0.0)
        return 0.0;
    vec2 d = (niri_light.xy - gl_FragCoord.xy) / niri_light.z;
    float t = max(1.0 - dot(d, d), 0.0);
    return t * t;
}

// GGX distribution, normalized to 1 at the peak.
float niri_varnish(float nh) {
    float d = nh * nh * (NIRI_VARNISH * NIRI_VARNISH - 1.0) + 1.0;
    float v = NIRI_VARNISH * NIRI_VARNISH / d;
    return v * v;
}

// Lights a premultiplied color. `slope` is how much the paint rises per pixel of the framebuffer.
//
// Only what differs from a flat surface is added, so there's no visible disc of light.
vec4 niri_light_paint(vec4 color, vec2 slope, float falloff) {
    float lit = falloff * niri_light.w;

    slope *= niri_light_material.x;
    slope /= 1.0 + length(slope);

    vec3 to_light = normalize(vec3(niri_light.xy - gl_FragCoord.xy, niri_light.z * 0.30));
    vec3 normal = normalize(vec3(-slope, 1.0));
    vec3 middle = normalize(to_light + vec3(0.0, 0.0, 1.0));

    float diffuse = dot(normal, to_light) - to_light.z;
    float gloss = max(niri_varnish(max(dot(normal, middle), 0.0)) - niri_varnish(middle.z), 0.0);

    // Light through the glaze first: what's painted below shows better there.
    // A light glaze lets less through, or the light would look like a shadow on it.
    if (color.a < 0.98) {
        float dark = clamp(color.a - dot(color.rgb, vec3(0.299, 0.587, 0.114)), 0.0, 1.0);
        color *= 1.0 - niri_light_material.y * dark * min(lit, 1.0);
    }

    vec3 rgb = color.rgb * (1.0 + 0.9 * diffuse * lit) + niri_light_color * (0.34 * gloss * lit * color.a);
    return vec4(clamp(rgb, 0.0, color.a), color.a);
}
