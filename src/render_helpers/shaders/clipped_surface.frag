#version 100

//_DEFINES_

#extension GL_OES_standard_derivatives : enable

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

float niri_noise(vec2 p);
float niri_paint_height(vec3 rgb);

#if defined(NIRI_MASK)
// Mask by the alpha of another texture, e.g. the surface that a background effect is under.
uniform sampler2D niri_mask;
uniform mat3 geo_to_mask;
uniform float mask_threshold;
uniform float mask_softness;
#endif

#if defined(NIRI_HEADER)
// The surface right below this one, which this one turns into towards its bottom.
uniform sampler2D niri_content;
uniform mat3 geo_to_content;
uniform float header_height;

vec4 blend_header(vec4 color, vec2 coords_geo) {
    vec2 pos = coords_geo * geo_size;

    // The title and the buttons stay: they are what differs from the header's start in this row.
    vec4 plain = texture2D(tex, v_coords + vec2((16.0 / geo_size.x - coords_geo.x) / input_to_geo[0][0], 0.0));
    vec2 below = vec2(coords_geo.x, (header_height + 1.5) / geo_size.y);
    vec4 content = texture2D(niri_content, (geo_to_content * vec3(below, 1.0)).xy);

    // A title is only readable on its own background. When the two are far apart, e.g. a light
    // header above dark contents, blend below the title only, and with softer strokes.
    float apart = smoothstep(0.25, 0.8, distance(plain.rgb, content.rgb));

    // Strokes of the two reach into each other.
    float bristle = niri_noise(vec2(pos.x / 46.0, pos.y * 0.7));
    float sway = niri_noise(vec2(pos.x / 90.0, 5.0));
    float t = pos.y / header_height + (bristle - 0.5) * mix(0.20, 0.07, apart) + (sway - 0.5) * 0.16;
    // Only the content is left where they meet.
    float ratio = max(smoothstep(mix(0.12, 0.74, apart), mix(0.92, 1.0, apart), t),
                      smoothstep(header_height - 4.0, header_height - 1.0, pos.y));
    ratio *= 1.0 - smoothstep(0.03, 0.20, distance(color.rgb, plain.rgb));

    // Keeps the content's translucency, so that the same background shows through both.
    return mix(color, content, ratio * step(0.01, content.a));
}
#endif

#if defined(NIRI_REVEAL)
// How much of the effect is painted: 0 is nothing, 1 is everything. In between, pixels get
// painted along brush strokes rather than uniformly fading in.
uniform float niri_reveal;

// When each stroke is painted, from 0 to 1.
float niri_stroke_order() {
    // Slanted, elongated strokes in screen space.
    vec2 p = gl_FragCoord.xy;
    vec2 q = vec2(p.x * 0.866 + p.y * 0.5, p.y * 0.866 - p.x * 0.5);
    return niri_noise(vec2(q.x / 40.0, q.y / 6.0)) * 0.7
        + niri_noise(q / 9.0) * 0.3;
}

// `soft` is how gradually each stroke gets there.
float niri_stroke_reveal(float reveal, float soft, float order) {
    return clamp((reveal * (1.0 + soft) - order) / soft, 0.0, 1.0);
}
#endif

float niri_rounding_alpha(vec2 coords, vec2 size, vec4 corner_radius);
float niri_light_falloff();
vec4 niri_light_paint(vec4 color, vec2 slope, float falloff);
vec4 postprocess(vec4 color);

float niri_height(vec2 coords) {
    return niri_paint_height(texture2D(tex, coords).rgb);
}
#if defined(NIRI_OIL_TEXT)
vec4 oil_paint_text(vec2 coords);
#endif

void main() {
    vec3 coords_geo = input_to_geo * vec3(v_coords, 1.0);
    // One pixel of the framebuffer, in texture coordinates.
    vec2 right = dFdx(v_coords);
    vec2 down = dFdy(v_coords);

    // Sample the texture.
#if defined(NIRI_OIL_TEXT) && !defined(NO_ALPHA)
    vec4 color = oil_paint_text(v_coords);
#else
    vec4 color = texture2D(tex, v_coords);
#endif
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif

    color = postprocess(color);

#if defined(NIRI_HEADER)
    color = blend_header(color, coords_geo.xy);
#endif

    // Clip outside geometry, and apply corner rounding inside it.
    float inside = 0.0;
    if (0.0 <= coords_geo.x && coords_geo.x <= 1.0 && 0.0 <= coords_geo.y && coords_geo.y <= 1.0)
        inside = niri_rounding_alpha(coords_geo.xy * geo_size, geo_size, corner_radius);
    vec2 edge = vec2(dFdx(inside), dFdy(inside));

#if defined(NIRI_MASK)
    vec3 coords_mask = geo_to_mask * coords_geo;
    // A header above the surface gets what the surface has at its edge, so clamp.
    coords_mask.xy = clamp(coords_mask.xy, 0.0, 1.0);
    float mask = texture2D(niri_mask, coords_mask.xy).a;
    float mask_reveal = clamp((mask - mask_threshold) / mask_softness, 0.0, 1.0);
    // Where paint runs out, it's lit about as much as what's next to it.
    float light = 0.0;
    if (mask_reveal > 0.0)
        light = niri_light_falloff() * mix(0.3, 1.0, mask_reveal);
#else
    float light = niri_light_falloff();
#endif
    if (light > 0.0) {
        // Lighter paint is thicker, and all of it gets thinner towards the edges.
        vec2 slope = vec2(niri_height(v_coords + right) - niri_height(v_coords - right),
                          niri_height(v_coords + down) - niri_height(v_coords - down));
        color = niri_light_paint(color, slope * 0.5 + edge * 0.5, light);
    }

    color = color * inside;

#if defined(NIRI_MASK)
    // Apply where the mask is above the threshold, which keeps faint client-side shadows
    // around a surface unaffected. Between the threshold and a bit above it, the effect is
    // painted in along brush strokes, so that it dissolves stroke by stroke as the surface
    // fades in or out.
    // The more gradually a mask ends, the more gradually strokes do.
    // Most of it is either there already or nowhere.
    if (mask_reveal <= 0.0) {
        color = vec4(0.0);
    } else if (min(niri_reveal, mask_reveal) < 1.0) {
        float order = niri_stroke_order();
        color = color * niri_stroke_reveal(niri_reveal, 0.25, order)
            * niri_stroke_reveal(mask_reveal, max(0.25, mask_softness * 1.6), order);
    }
#elif defined(NIRI_REVEAL)
    if (niri_reveal < 1.0)
        color = color * niri_stroke_reveal(niri_reveal, 0.25, niri_stroke_order());
#endif

    // Apply final alpha and tint.
    color = color * alpha;

#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
