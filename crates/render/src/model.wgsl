struct Vertex {
    @location(0) texel: vec2f,
    @location(1) position: vec4f,
    @location(2) normal: vec4f,
    @location(3) next_position: vec4f,
    @location(4) next_normal: vec4f,
    @location(5) row_x: vec4f,
    @location(6) row_y: vec4f,
    @location(7) row_z: vec4f,
    @location(8) light: vec3f,
    @location(9) blend: f32,
    @location(10) light_direction: vec3f,
    @location(11) in_hand: f32,
    @location(12) opacity: f32,
}

struct Fragment {
    @builtin(position) clip: vec4f,
    @location(0) position: vec3f,
    @location(1) texel: vec2f,
    @location(2) light: vec3f,
    @location(3) normal: vec3f,
    @location(4) @interpolate(flat) light_direction: vec3f,
    @location(5) @interpolate(flat) opacity: f32,
}

@vertex
fn vertex(v: Vertex) -> Fragment {
    let local = vec4f(mix(v.position.xyz, v.next_position.xyz, v.blend), 1.0);
    let normal = normalize(mix(v.normal.xyz, v.next_normal.xyz, v.blend));
    let position = vec3f(dot(v.row_x, local), dot(v.row_y, local), dot(v.row_z, local));

    // Sides in the shade lose little, or dark rooms would hide everything.
    let facing = dot(normal, v.light_direction);
    let shade = 1.0 + facing * select(13.0 / 44.0, 1.0, facing > 0.0);

    var out: Fragment;
    out.clip = project(position - frame.position);
    if v.in_hand > 0.0 {
        // Closer than anything else, so that it does not stick into walls.
        out.clip.z = 0.7 * out.clip.w + 0.3 * out.clip.z;
    }
    out.position = position;
    out.texel = v.texel;
    out.opacity = v.opacity;
    out.light = v.light * select(shade, 1.0, frame.modern_light != 0u);

    // The box around the model stretches the matrix.
    let axis_x = vec3f(v.row_x.x, v.row_y.x, v.row_z.x);
    let axis_y = vec3f(v.row_x.y, v.row_y.y, v.row_z.y);
    let axis_z = vec3f(v.row_x.z, v.row_y.z, v.row_z.z);
    let turn = mat3x3f(
        axis_x / max(length(axis_x), 1e-6),
        axis_y / max(length(axis_y), 1e-6),
        axis_z / max(length(axis_z), 1e-6),
    );
    out.normal = turn * normal;
    out.light_direction = turn * v.light_direction;
    return out;
}

fn luminance(color: vec3f) -> f32 {
    return dot(color, vec3f(0.3, 0.59, 0.11));
}

/// Skins have their relief painted on. Bright places are taken as raised.
fn bumped(normal: vec3f, position: vec3f, texel: vec2f) -> vec3f {
    // Units between black and white.
    const HEIGHT = 1.3;
    let size = vec2f(textureDimensions(base));
    let dx = dpdx(texel) / size;
    let dy = dpdy(texel) / size;
    let at = texel / size;
    let here = luminance(textureSampleGrad(base, wall_sampler, at, dx, dy).rgb);
    let slope = vec2f(
        luminance(textureSampleGrad(base, wall_sampler, at + dx, dx, dy).rgb),
        luminance(textureSampleGrad(base, wall_sampler, at + dy, dx, dy).rgb),
    ) - here;
    let right = dpdx(position);
    let down = dpdy(position);
    let across = cross(down, normal);
    let along = cross(normal, right);
    let area = dot(right, across);
    let gradient = sign(area) * (slope.x * across + slope.y * along);
    let tilted = abs(area) * normal - HEIGHT * gradient;
    if dot(tilted, tilted) < 1e-12 {
        return normal;
    }
    return normalize(tilted);
}

/// Light with a direction for each pixel, and highlights on metal.
fn modern_light(in: Fragment, color: vec3f) -> array<vec3f, 2> {
    const GLOSS = 18.0;
    let normal = bumped(normalize(in.normal), in.position, in.texel);
    let to_viewer = normalize(frame.position - in.position);

    // Gray is metal, other colors are cloth, skin and blood.
    let high = max(color.r, max(color.g, color.b));
    let low = min(color.r, min(color.g, color.b));
    let gray = 1.0 - smoothstep(0.15, 0.45, (high - low) / max(high, 0.05));
    let shine = 0.08 + 1.1 * gray * smoothstep(0.03, 0.35, high);

    let facing = dot(normal, in.light_direction);
    // Floors throw some light back, so nothing gets black from below.
    let diffuse = 0.76 + 0.16 * normal.z + 1.05 * max(facing, 0.0);
    let half_way = normalize(in.light_direction + to_viewer);
    let glint = pow(max(dot(normal, half_way), 0.0), GLOSS) * step(0.0, facing);
    var light = in.light * diffuse;
    var highlight = in.light * glint;
    for (var i = 0u; i < frame.light_count; i++) {
        let source = frame.lights[i];
        let way = source.xyz - in.position;
        let distance = max(length(way), 1.0);
        let strength = max(source.w - distance, 0.0) / 128.0;
        if strength > 0.0 {
            let direction = way / distance;
            let moving = frame.light_colors[i].rgb * strength;
            light += moving * (0.35 + 1.25 * max(dot(normal, direction), 0.0));
            let half_way = normalize(direction + to_viewer);
            highlight += moving * pow(max(dot(normal, half_way), 0.0), GLOSS);
        }
    }
    return array(min(light, vec3f(2.0)), min(highlight, vec3f(1.5)) * shine);
}

@fragment
fn fragment(in: Fragment) -> @location(0) vec4f {
    let color = sharp_sample(in.texel);
    var light = in.light;
    var highlight = vec3f(0.0);
    // Things that glow have no direction.
    if frame.modern_light != 0u && dot(in.light_direction, in.light_direction) > 0.0 {
        let modern = modern_light(in, color.rgb);
        light = modern[0];
        highlight = modern[1] * (1.0 - color.a);
    }
    let lit = color.rgb * mix(light, vec3f(1.0), color.a) + highlight;
    return vec4f(finish(lit, in.position), in.opacity);
}
