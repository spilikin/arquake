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
    out.alpha = v.alpha;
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

@fragment
fn wall(in: Fragment) -> @location(0) vec4f {
    let color = sharp_sample(in.texel);
    let lit = color.rgb * mix(min(light_at(in) + moving_light_at(in.position), vec3f(2.0)), vec3f(1.0), color.a);
    return vec4f(finish(lit, in.position), 1.0);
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
