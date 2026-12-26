const NO_STYLE = 255u;

struct Vertex {
    @location(0) position: vec3f,
    @location(1) texel: vec2f,
    @location(2) light: vec2f,
    @location(3) light_step: f32,
    @location(4) alpha: f32,
    @location(5) styles: vec4u,
    // Rows of the matrix that puts the model into the world.
    @location(6) row_x: vec4f,
    @location(7) row_y: vec4f,
    @location(8) row_z: vec4f,
    @location(9) opacity: f32,
}

struct Fragment {
    @builtin(position) clip: vec4f,
    @location(0) position: vec3f,
    @location(1) texel: vec2f,
    // Without centroid sampling, edges would read a neighbor's light.
    @location(2) @interpolate(perspective, centroid) light: vec2f,
    @location(3) @interpolate(flat) light_step: f32,
    @location(4) @interpolate(flat) alpha: f32,
    @location(5) @interpolate(flat) styles: vec4u,
}

@vertex
fn vertex(v: Vertex) -> Fragment {
    let local = vec4f(v.position, 1.0);
    let position = vec3f(dot(v.row_x, local), dot(v.row_y, local), dot(v.row_z, local));
    var out: Fragment;
    out.clip = project(position - frame.position);
    out.position = position;
    out.texel = v.texel;
    out.light = v.light;
    out.light_step = v.light_step;
    out.alpha = v.alpha * v.opacity;
    out.styles = v.styles;
    return out;
}

fn light_at(in: Fragment) -> vec3f {
    if in.styles.x == NO_STYLE {
        return vec3f(in.light_step);
    }
    let size = vec2f(textureDimensions(light_atlas));
    var sum = vec3f(0.0);
    for (var i = 0u; i < 4u; i++) {
        let style = in.styles[i];
        if style == NO_STYLE {
            break;
        }
        let at = in.light + vec2f(f32(i) * in.light_step, 0.0);
        let strength = frame.light_styles[(style / 4u) % 16u][style % 4u];
        sum += strength * textureSampleLevel(light_atlas, light_sampler, at / size, 0.0).rgb;
    }
    // Stored light of one half is normal brightness.
    return sum * 2.0;
}

/// Light from explosions and the like. It falls off evenly and passes through
/// walls, as in the original.
fn moving_light_at(position: vec3f) -> vec3f {
    var sum = vec3f(0.0);
    for (var i = 0u; i < frame.light_count; i++) {
        let light = frame.lights[i];
        let strength = max(light.w - distance(position, light.xyz), 0.0);
        sum += frame.light_colors[i].rgb * strength / 128.0;
    }
    return sum;
}

/// How much of the light from above models take away, see `shadow.rs`.
fn shadow_at(position: vec3f) -> f32 {
    // Models further up leave no shadow.
    const REACH = 100.0;
    // Feet reach a bit into the floor.
    const DEPTH = 6.0;
    const DARKNESS = 0.7;
    const BLUR = 2;
    let area = frame.shadow_area;
    let from_middle = (position - area.xyz) / area.w;
    let edge = max(abs(from_middle.x), abs(from_middle.y));
    if edge > 0.98 || abs(from_middle.z) > 0.9 {
        return 0.0;
    }
    let size = f32(textureDimensions(shadow_heights).x);
    let at = (from_middle.xy * 0.5 + 0.5) * size - 0.5;
    let texel = vec2i(round(at));
    var sum = 0.0;
    var weights = 0.0;
    for (var y = -BLUR; y <= BLUR; y++) {
        for (var x = -BLUR; x <= BLUR; x++) {
            let d = (vec2f(texel + vec2i(x, y)) - at) / (f32(BLUR) + 0.5);
            let near = max(1.0 - dot(d, d), 0.0);
            let weight = near * near;
            let depth = textureLoad(shadow_heights, texel + vec2i(x, y), 0);
            let height = (depth * 2.0 - 1.0) * area.w + area.z - position.z;
            if depth < 1.0 && height > -DEPTH {
                sum += weight * (1.0 - smoothstep(0.0, REACH, height));
            }
            weights += weight;
        }
    }
    return sum / weights * DARKNESS * (1.0 - smoothstep(0.8, 0.98, edge));
}

fn lit_wall(in: Fragment, color: vec3f, glow: f32) -> vec3f {
    var light = light_at(in);
    let normal = normalize(cross(dpdy(in.position), dpdx(in.position)));
    if frame.modern_light != 0u && abs(normal.z) > 0.5 && in.position.z < frame.position.z {
        light *= 1.0 - shadow_at(in.position);
    }
    light = min(light + moving_light_at(in.position), vec3f(2.0));
    return finish(color * mix(light, vec3f(1.0), glow), in.position);
}

@fragment
fn wall(in: Fragment) -> @location(0) vec4f {
    let color = sharp_sample(in.texel);
    return vec4f(lit_wall(in, color.rgb, color.a), in.alpha);
}

/// Here, the alpha of the texture says where the holes are.
@fragment
fn fence(in: Fragment) -> @location(0) vec4f {
    let color = sharp_sample(in.texel);
    let edge = max(fwidth(color.a), 1e-4);
    let solid = clamp((color.a - 0.5) / edge + 0.5, 0.0, 1.0);
    if solid == 0.0 {
        discard;
    }
    return vec4f(lit_wall(in, color.rgb, 0.0), solid * in.alpha);
}

@fragment
fn liquid(in: Fragment) -> @location(0) vec4f {
    let wave = sin(in.texel.yx * 0.125 + frame.time) * 8.0;
    let color = sharp_sample(in.texel + wave).rgb;
    return vec4f(finish(color, in.position), in.alpha);
}

@fragment
fn sky(in: Fragment) -> @location(0) vec4f {
    // A flattened dome that moves with the viewer.
    let d = (in.position - frame.position) * vec3f(1.0, 1.0, 3.0);
    let at = d.xy * (6.0 * 63.0 / length(d));
    let back = textureSampleLevel(base, wall_sampler, (at + frame.time * 8.0) / 128.0, 0.0);
    let front = textureSampleLevel(clouds, wall_sampler, (at + frame.time * 16.0) / 128.0, 0.0);
    let color = mix(back.rgb, front.rgb, front.a);
    return vec4f(brighten(mix(color, frame.fog_color.rgb, frame.sky_fog)), 1.0);
}

/// Six pictures around the viewer, stored as two rows of three with a border.
@fragment
fn sky_box(in: Fragment) -> @location(0) vec4f {
    let d = in.position - frame.position;
    let size = abs(d);
    var side: u32;
    var at: vec2f;
    if size.x >= size.y && size.x >= size.z {
        side = select(1u, 0u, d.x > 0.0);
        at = vec2f(-sign(d.x) * d.y, d.z) / size.x;
    } else if size.y >= size.z {
        side = select(3u, 2u, d.y > 0.0);
        at = vec2f(sign(d.y) * d.x, d.z) / size.y;
    } else {
        side = select(5u, 4u, d.z > 0.0);
        at = vec2f(-d.y, -sign(d.z) * d.x) / size.z;
    }
    let whole = vec2f(textureDimensions(base));
    let cell = whole / vec2f(3.0, 2.0);
    let corner = vec2f(f32(side % 3u), f32(side / 3u)) * cell + 1.0;
    let texel = corner + (vec2f(at.x, -at.y) * 0.5 + 0.5) * (cell - 2.0);
    let color = textureSampleLevel(base, wall_sampler, texel / whole, 0.0).rgb;
    return vec4f(brighten(mix(color, frame.fog_color.rgb, frame.sky_fog)), 1.0);
}
