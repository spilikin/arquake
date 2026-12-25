struct Frame {
    position: vec3f,
    time: f32,
    forward: vec3f,
    fog_density: f32,
    right: vec3f,
    sky_fog: f32,
    up: vec3f,
    padding: f32,
    fog_color: vec4f,
    light_styles: array<vec4f, 16>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var light_atlas: texture_2d<f32>;
@group(0) @binding(2) var light_sampler: sampler;
@group(0) @binding(3) var wall_sampler: sampler;
@group(1) @binding(0) var base: texture_2d<f32>;
@group(1) @binding(1) var clouds: texture_2d<f32>;

const NEAR = 2.0;
const NO_STYLE = 255u;

struct Vertex {
    @location(0) position: vec3f,
    @location(1) texel: vec2f,
    @location(2) light: vec2f,
    @location(3) light_step: f32,
    @location(4) alpha: f32,
    @location(5) styles: vec4u,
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
    let d = v.position - frame.position;
    var out: Fragment;
    out.clip = vec4f(dot(d, frame.right), dot(d, frame.up), NEAR, dot(d, frame.forward));
    out.position = v.position;
    out.texel = v.texel;
    out.light = v.light;
    out.light_step = v.light_step;
    out.alpha = v.alpha;
    out.styles = v.styles;
    return out;
}

/// Samples with hard texel edges that are smoothed over one screen pixel.
fn sharp_sample(texel: vec2f) -> vec4f {
    let size = vec2f(textureDimensions(base));
    let dx = dpdx(texel);
    let dy = dpdy(texel);
    let footprint = max(abs(dx) + abs(dy), vec2f(1e-5));
    let edge = floor(texel + 0.5);
    let sharp = edge + clamp((texel - edge) / footprint, vec2f(-0.5), vec2f(0.5));
    return textureSampleGrad(base, wall_sampler, sharp / size, dx / size, dy / size);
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

fn with_fog(color: vec3f, position: vec3f) -> vec3f {
    let depth = frame.fog_density * distance(position, frame.position);
    return mix(frame.fog_color.rgb, color, exp(-depth * depth));
}

@fragment
fn wall(in: Fragment) -> @location(0) vec4f {
    let color = sharp_sample(in.texel);
    let lit = color.rgb * mix(light_at(in), vec3f(1.0), color.a);
    return vec4f(with_fog(lit, in.position), 1.0);
}

@fragment
fn liquid(in: Fragment) -> @location(0) vec4f {
    let wave = sin(in.texel.yx * 0.125 + frame.time) * 8.0;
    let color = sharp_sample(in.texel + wave).rgb;
    return vec4f(with_fog(color, in.position), in.alpha);
}

@fragment
fn sky(in: Fragment) -> @location(0) vec4f {
    // A flattened dome that moves with the viewer.
    let d = (in.position - frame.position) * vec3f(1.0, 1.0, 3.0);
    let at = d.xy * (6.0 * 63.0 / length(d));
    let back = textureSampleLevel(base, wall_sampler, (at + frame.time * 8.0) / 128.0, 0.0);
    let front = textureSampleLevel(clouds, wall_sampler, (at + frame.time * 16.0) / 128.0, 0.0);
    let color = mix(back.rgb, front.rgb, front.a);
    return vec4f(mix(color, frame.fog_color.rgb, frame.sky_fog), 1.0);
}
