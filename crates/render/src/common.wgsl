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

/// Position relative to the viewer to clip space.
fn project(d: vec3f) -> vec4f {
    return vec4f(dot(d, frame.right), dot(d, frame.up), NEAR, dot(d, frame.forward));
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

fn with_fog(color: vec3f, position: vec3f) -> vec3f {
    let depth = frame.fog_density * distance(position, frame.position);
    return mix(frame.fog_color.rgb, color, exp(-depth * depth));
}
