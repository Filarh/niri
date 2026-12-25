#version 100

// What's around the paint of a background effect: the picture behind it, lit by the pointer, and
// getting sharper where the paint ends.
//
// Drawn over the very picture that `tex` is a copy of. The copy can be a bit older, so it's only
// shown where it's painted.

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
uniform mat3 input_to_geo;
uniform sampler2D niri_mask;
uniform mat3 geo_to_mask;
// How much of the paint is there, 0 for only light.
uniform float painted;
// Direction of the strokes, and the size of `tex` in pixels.
uniform sampler2D niri_flow;
uniform vec2 tex_size;

float niri_noise(vec2 p);
float niri_paint_height(vec3 rgb);
float niri_light_falloff();
vec4 niri_light_on(vec2 slope, float falloff);

float paint_at(vec2 coords) {
    vec2 geo = clamp((input_to_geo * vec3(coords, 1.0)).xy, 0.0, 1.0);
    return texture2D(niri_mask, (geo_to_mask * vec3(geo, 1.0)).xy).a * painted;
}

#if defined(NIRI_COVERED)
// Half a texel of the mask if nothing shows below where the mask is full, 0 otherwise.
uniform vec2 covered;

// Whether paint hides this pixel and those next to it.
bool is_covered() {
    if (covered.x <= 0.0)
        return false;
    // Together these are blended from every texel that the pixels next to this one are.
    vec2 geo = clamp((input_to_geo * vec3(v_coords, 1.0)).xy, 0.0, 1.0);
    vec2 mask = (geo_to_mask * vec3(geo, 1.0)).xy;
    vec2 other = vec2(covered.x, -covered.y);
    float least = min(min(texture2D(niri_mask, mask - covered).a, texture2D(niri_mask, mask + covered).a),
                      min(texture2D(niri_mask, mask - other).a, texture2D(niri_mask, mask + other).a));
    return least > 0.999;
}
#endif

float height(vec4 color) {
    return niri_paint_height(color.rgb);
}

// The picture smeared by `reach` pixels along the strokes that it would be painted with.
vec4 smear(float reach) {
    vec2 pixel = 1.0 / tex_size;
    vec2 along = normalize(texture2D(niri_flow, v_coords).xy * 2.0 - 1.0 + 1e-4) * pixel;
    vec2 across = vec2(-along.y * tex_size.y, along.x * tex_size.x) * pixel;

    // Bristles start and end at different places.
    vec2 from = v_coords + along * reach * (niri_noise(gl_FragCoord.xy / (3.0 * niri_scale)) - 0.5);
    vec4 sum = vec4(0.0);
    float weights = 0.0;
    for (int i = -4; i <= 4; i++) {
        for (int j = -1; j <= 1; j++) {
            vec2 d = vec2(float(i) / 4.0, float(j));
            float weight = exp(-2.0 * d.x * d.x - 0.7 * d.y * d.y);
            // Thin lines vanish into the paint next to them before anything else does.
            sum += texture2D(tex, from + along * d.x * reach + across * d.y * reach * 0.13) * weight;
            weights += weight;
        }
    }
    return vec4(sum.rgb / weights, 1.0);
}

void main() {
    // One pixel of the framebuffer, in texture coordinates.
    vec2 right = dFdx(v_coords);
    vec2 down = dFdy(v_coords);

#if defined(NIRI_COVERED)
    if (is_covered()) {
        gl_FragColor = vec4(0.0);
        return;
    }
#endif

    // From sharp to strokes about as long as those of the painting, which take over from there.
    float paint = paint_at(v_coords);
    vec4 color = vec4(0.0);
    vec2 slope = vec2(0.0);
    if (paint > 0.0) {
        float wet = smoothstep(0.0, 0.6, paint);
        color = smear(wet * 12.0 * niri_scale);
        // It's lit like paint once it is paint.
        slope = vec2(dFdx(height(color)), dFdy(height(color))) * 1.5 * wet;
        color *= smoothstep(0.0, 0.08, paint) * alpha;
    }

    float light = niri_light_falloff();
    if (light > 0.0) {
        float left = 1.0 - color.a;
        slope += vec2(height(texture2D(tex, v_coords + right)) - height(texture2D(tex, v_coords - right)),
                      height(texture2D(tex, v_coords + down)) - height(texture2D(tex, v_coords - down)))
            * 0.5 * left;
        vec4 on = niri_light_on(slope, light);
        // Blending can only make what's there darker, so what gets lighter is added from the copy.
        vec3 rest = texture2D(tex, v_coords).rgb * left * max(on.a - 1.0, 0.0);
        color = vec4(color.rgb * on.a + rest + on.rgb, 1.0 - left * min(on.a, 1.0));
    }

#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
