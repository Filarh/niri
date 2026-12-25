#version 100

// Lightest (pick = 1) or darkest (pick = -1) of the source pixels under a pixel of the
// downsampled picture. Text is one of them and its background the other.
//
// The alpha of the darkest picture is replaced with the mean luminance, which tells them apart.

precision highp float;

varying vec2 v_coords;
uniform sampler2D tex;
uniform vec2 offset;
uniform float pick;

const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

void main() {
    vec4 a = texture2D(tex, v_coords + vec2(-offset.x, -offset.y));
    vec4 b = texture2D(tex, v_coords + vec2( offset.x, -offset.y));
    vec4 c = texture2D(tex, v_coords + vec2(-offset.x,  offset.y));
    vec4 d = texture2D(tex, v_coords + vec2( offset.x,  offset.y));
    vec4 l = vec4(dot(a.rgb, LUMA), dot(b.rgb, LUMA), dot(c.rgb, LUMA), dot(d.rgb, LUMA));
    vec4 k = l * pick;
    vec4 ab = k.x >= k.y ? a : b;
    vec4 cd = k.z >= k.w ? c : d;
    vec4 e = max(k.x, k.y) >= max(k.z, k.w) ? ab : cd;
    gl_FragColor = pick > 0.0 ? e : vec4(e.rgb, dot(l, vec4(0.25)));
}
