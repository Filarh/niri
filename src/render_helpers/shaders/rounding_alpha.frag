float niri_edge_hash(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

float niri_edge_noise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(niri_edge_hash(i), niri_edge_hash(i + vec2(1.0, 0.0)), f.x),
               mix(niri_edge_hash(i + vec2(0.0, 1.0)), niri_edge_hash(i + 1.0), f.x), f.y);
}

// One edge, as left by brush strokes along it: `dist` is the distance to it, `along` is the
// position along it, and `corner` is the distance to the nearest corner.
float niri_painted_edge(float dist, float along, float corner, float seed, float radius) {
    if (dist >= radius * 2.0)
        return 1.0;

    float sway = niri_edge_noise(vec2(along / 70.0, seed));
    float bristle = niri_edge_noise(vec2(along / 34.0 + seed * 3.0, dist * 0.8 + seed * 7.0));

    // Strokes begin and end at the corners, so they are the most ragged there.
    float end = clamp(1.0 - corner / (radius * 1.9), 0.0, 1.0);
    end *= end;

    float gap = radius * (0.25 * sway + 0.52 * max(bristle - 0.25, 0.0) + end * (0.25 + 0.75 * bristle));
    return clamp((dist - gap) / 1.6 + 0.5, 0.0, 1.0);
}

float niri_painted_alpha(vec2 coords, vec2 size, float radius) {
    vec2 dist = min(coords, size - coords);
    // Most pixels are not near any edge.
    if (radius <= 0.0 || min(dist.x, dist.y) >= radius * 2.0)
        return 1.0;

    return niri_painted_edge(dist.x, coords.y, dist.y, coords.x < size.x * 0.5 ? 11.0 : 23.0, radius)
        * niri_painted_edge(dist.y, coords.x, dist.x, coords.y < size.y * 0.5 ? 37.0 : 51.0, radius);
}

float niri_rounding_alpha(vec2 coords, vec2 size, vec4 corner_radius) {
    // Negative radii mean painted edges.
    if (corner_radius.x < 0.0)
        return niri_painted_alpha(coords, size, -corner_radius.x);

    vec2 center;
    float radius;

    if (coords.x < corner_radius.x && coords.y < corner_radius.x) {
        radius = corner_radius.x;
        center = vec2(radius, radius);
    } else if (size.x - corner_radius.y < coords.x && coords.y < corner_radius.y) {
        radius = corner_radius.y;
        center = vec2(size.x - radius, radius);
    } else if (size.x - corner_radius.z < coords.x && size.y - corner_radius.z < coords.y) {
        radius = corner_radius.z;
        center = vec2(size.x - radius, size.y - radius);
    } else if (coords.x < corner_radius.w && size.y - corner_radius.w < coords.y) {
        radius = corner_radius.w;
        center = vec2(radius, size.y - radius);
    } else {
        return 1.0;
    }

    float dist = distance(coords, center);

    // Manual smoothstep() between radius - half_px and radius + half_px
    // to avoid a division in clamp().
    float t = clamp((dist - radius) * niri_scale + 0.5, 0.0, 1.0);
    return 1.0 - t * t * (3.0 - 2.0 * t);
}
