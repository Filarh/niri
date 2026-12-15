#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

precision highp float;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

uniform float niri_scale;

uniform vec2 geo_size;
uniform vec4 corner_radius;
uniform mat3 input_to_geo;

#if defined(NIRI_MASK)
// Mask by the alpha of another texture, e.g. the surface that a background effect is under.
uniform sampler2D niri_mask;
uniform mat3 geo_to_mask;
uniform float mask_threshold;
#endif

float niri_rounding_alpha(vec2 coords, vec2 size, vec4 corner_radius);
vec4 postprocess(vec4 color);

void main() {
    vec3 coords_geo = input_to_geo * vec3(v_coords, 1.0);

    // Sample the texture.
    vec4 color = texture2D(tex, v_coords);
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif

    color = postprocess(color);

    if (coords_geo.x < 0.0 || 1.0 < coords_geo.x || coords_geo.y < 0.0 || 1.0 < coords_geo.y) {
        // Clip outside geometry.
        color = vec4(0.0);
    } else {
        // Apply corner rounding inside geometry.
        color = color * niri_rounding_alpha(coords_geo.xy * geo_size, geo_size, corner_radius);
    }

#if defined(NIRI_MASK)
    vec3 coords_mask = geo_to_mask * coords_geo;
    if (coords_mask.x < 0.0 || 1.0 < coords_mask.x || coords_mask.y < 0.0 || 1.0 < coords_mask.y) {
        color = vec4(0.0);
    } else {
        // Apply where the mask is above the threshold, which keeps faint client-side shadows
        // around a surface unaffected. The short ramp keeps antialiased edges smooth.
        float mask = texture2D(niri_mask, coords_mask.xy).a;
        color = color * smoothstep(mask_threshold, mask_threshold + 0.12, mask);
    }
#endif

    // Apply final alpha and tint.
    color = color * alpha;

#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
